//! What `desktop` draws of its own (docs/05 sections 3.1, 3.3 and 3.4): the
//! ground, the top bar, the shelf and the launcher, and for a request the
//! trusted band, the sheet and the result strip; for an assistant the list
//! sheet, the access sheet and the note of the top bar. Each call draws in
//! its rectangle of the layout and nowhere else, and never where the clip
//! does not let it.

use core::fmt::Write;

use sk_ui::buf::Buf;
use sk_ui::font::Size;
use sk_ui::tokens::{Theme, Token};
use sk_ui::widgets::{self, PADDING};
use sk_ui::{Canvas, Rect, icons};
use stillkey_abi::action;
use stillkey_abi::launcher::row as registry_row;

use crate::control::Mark;
use crate::desk::Bar;
use crate::launcher::{Focus, Front, Launcher, RowView, State, Tile};
use crate::layout::{
    LAUNCHER_ROWS, LINE, LIST_NOTE_LINES, LIST_ROWS, Launcher as Panel, Layout, SHEET_PATH_LINES, SHEET_TEXT_LINES,
};
use crate::prompt::{Focus as Button, Kind, Row, Target};

/// The width of a cell of body text.
pub(crate) const CELL: u32 = 8;
/// The space between two things of a bar: three cells.
pub(crate) const GAP: u32 = 3 * CELL;
/// The cells of a row of the launcher at which what the app is, its state's
/// glyph and its state's word begin.
const ABOUT_CELL: u32 = 12;
const GLYPH_CELL: u32 = 45;
const STATE_CELL: u32 = 47;
/// The cells of a line of the sheet's facts at which its value begins, and
/// what is said beside the app's name.
const VALUE_CELL: u32 = 10;
const NOTE_CELL: u32 = 27;
/// The glyphs that say a program runs and that it crashed.
pub(crate) const RUNS: &str = "\u{25cf}";
pub(crate) const CRASHED: &str = "\u{d7}";

/// Draws with the clip narrowed to `rect`; nothing when the clip leaves no
/// pixel of it.
pub(crate) fn within(canvas: &mut Canvas, rect: Rect, draw: impl FnOnce(&mut Canvas)) {
    let outer = canvas.clip();
    if let Some(inner) = rect.intersect(outer) {
        canvas.set_clip(inner);
        draw(canvas);
        canvas.set_clip(outer);
    }
}

/// Body text at `x`, `y` that ends where `rect` does.
fn label(canvas: &mut Canvas, rect: Rect, x: u32, y: u32, rgb: u32, text: &str) {
    within(canvas, rect, |canvas| {
        canvas.text(x, y, Size::Body, rgb, text);
    });
}

/// Body text at `x`, in the middle of `rect`, that ends where `rect` does.
fn label_in(canvas: &mut Canvas, rect: Rect, x: u32, rgb: u32, text: &str) {
    label(canvas, rect, x, widgets::middle(rect, Size::Body), rgb, text);
}

/// How long the system has been up: `up MM:SS`, and `up H:MM:SS` from an
/// hour on.
pub fn uptime(secs: u64) -> Buf<24> {
    let mut text = Buf::new();
    let (hours, minutes, seconds) = (secs / 3600, secs / 60 % 60, secs % 60);
    let _ = match hours {
        0 => write!(text, "up {minutes:02}:{seconds:02}"),
        _ => write!(text, "up {hours}:{minutes:02}:{seconds:02}"),
    };
    text
}

/// A number with its word, which has another form for one.
pub(crate) fn counted(count: u32, one: &str, many: &str) -> Buf<24> {
    let mut text = Buf::new();
    let _ = write!(text, "{count} {}", if count == 1 { one } else { many });
    text
}

/// The `items` of a bar that are shown, from `end` to the left with a gap
/// between two of them, in the row `y`; nothing is drawn left of `left`.
/// The first is left out when there is no room for all of them.
pub(crate) fn from_right(
    canvas: &mut Canvas,
    theme: Theme,
    items: &[(Buf<24>, Token, bool)],
    left: u32,
    end: u32,
    y: u32,
) {
    let shown = |from: usize| items.iter().skip(from).filter(|item| item.2);
    let all = shown(0).map(|item| Size::Body.of(item.0.as_str()).saturating_add(GAP)).sum::<u32>();
    let from = usize::from(end.saturating_sub(all.saturating_sub(GAP)) < left);
    within(canvas, Rect::new(left, y, end.saturating_sub(left), Size::Body.height()), |canvas| {
        let mut end = end;
        for (text, token, _) in shown(from) {
            let start = canvas.text_end(end, y, Size::Body, theme.rgb(*token), text.as_str());
            end = start.saturating_sub(GAP);
        }
    });
}

/// The ground of the desktop, where nothing else is.
pub fn ground(canvas: &mut Canvas, theme: Theme, rect: Rect) {
    canvas.fill(rect, theme.rgb(Token::Void));
}

/// Hides items of a bar until those that are shown fit between `left` and
/// `end`: the first, as [`from_right`] does, and then the last ones, which
/// stand leftmost.
fn give_way(items: &mut [(Buf<24>, Token, bool)], left: u32, end: u32) {
    let room = end.saturating_sub(left);
    let fits = |items: &[(Buf<24>, Token, bool)]| {
        let shown = items.iter().filter(|item| item.2);
        shown.map(|item| Size::Body.of(item.0.as_str()).saturating_add(GAP)).sum::<u32>().saturating_sub(GAP) <= room
    };
    for at in core::iter::once(0).chain((1..items.len()).rev()) {
        if fits(items) {
            return;
        }
        items[at].2 = false;
    }
}

/// The top bar while no sheet is open: the system's name and what is in
/// front on the left, and on the right what runs, what is granted, what
/// crashed, the `asking` requests that wait for an answer, the time and the
/// Workbench's key. Its text is in the rows 8 to 23; the rows above and
/// below stay `base` from edge to edge.
pub fn top_bar(canvas: &mut Canvas, theme: Theme, layout: &Layout, launcher: &Launcher, bar: &Bar, asking: u32) {
    top_bar_with(canvas, theme, layout, launcher, bar, asking, "");
}

/// The top bar with a note in `amber` (docs/05 section 3.4): which apps the
/// assistant can act on, or what hands off ended. The note stands where the
/// debug marker does, and three cells after the marker in debug mode. It is
/// never shortened for what the bar counts: those items give way to it
/// whole, the leftmost first. Without a note it is [`top_bar`].
pub fn top_bar_with(
    canvas: &mut Canvas,
    theme: Theme,
    layout: &Layout,
    launcher: &Launcher,
    bar: &Bar,
    asking: u32,
    note: &str,
) {
    let rect = layout.top_bar;
    within(canvas, rect, |canvas| {
        canvas.fill(rect, theme.rgb(Token::Base));
        let y = rect.y.saturating_add(CELL);
        let line = Rect::new(rect.x, y, rect.w, Size::Body.height());
        let marker = layout.marker();

        let x = canvas.text(rect.x.saturating_add(PADDING), y, Size::Body, theme.rgb(Token::Text), "Stillkey");
        let front = match launcher.front() {
            Front::Launcher => "Home",
            Front::App(pid) => {
                launcher.tile_of(pid).and_then(|tile| launcher.registry(tile.id)).map_or("App", |row| row.name)
            }
            Front::Workbench => "Workbench",
        };
        let x = x.saturating_add(GAP);
        let name = Rect::new(x, y, marker.x.saturating_sub(GAP).saturating_sub(x), line.h);
        label(canvas, name, x, y, theme.rgb(Token::Text2), front);
        if bar.debug {
            label(canvas, marker, marker.x, marker.y, theme.rgb(Token::Amber), "Debug: registers");
        }
        let end = rect.right().saturating_sub(PADDING);
        let mut taken = marker.right();
        if !note.is_empty() {
            let x = if bar.debug { marker.right().saturating_add(GAP) } else { marker.x };
            let place = Rect::new(x, marker.y, end.saturating_sub(x), marker.h);
            label(canvas, place, x, marker.y, theme.rgb(Token::Amber), note);
            taken = x.saturating_add(Size::Body.of(note));
        }
        let left = taken.saturating_add(GAP);

        // From the right edge to the left. The hint is left out when there
        // is no room for all of it.
        let crashes = if bar.crashes > 0 { Token::Red } else { Token::Text2 };
        let mut hint = Buf::<24>::new();
        hint.push_str("F12 Workbench");
        let mut items = [
            (hint, Token::Muted, true),
            (uptime(bar.up_s), Token::Text2, true),
            (counted(asking, "asking", "asking"), Token::Amber, asking > 0),
            (counted(bar.crashes, "crash", "crashes"), crashes, true),
            (counted(bar.grants, "grant active", "grants active"), Token::Text, true),
            (counted(launcher.running(), "running", "running"), Token::Text, true),
        ];
        if !note.is_empty() {
            give_way(&mut items, left, end);
        }
        from_right(canvas, theme, &items, left, end, y);
    });
}

/// One tile of the shelf.
fn tile(canvas: &mut Canvas, theme: Theme, launcher: &Launcher, at: Rect, tile: &Tile, selected: bool) {
    let name = launcher.registry(tile.id).map_or("App", |row| row.name);
    let front = match launcher.front() {
        Front::App(pid) => pid == tile.pid && !tile.crashed,
        Front::Workbench => launcher.workbench() == Some(tile.pid),
        Front::Launcher => false,
    };
    within(canvas, at, |canvas| {
        let y = widgets::middle(at, Size::Body);
        let (glyph, name_at) = (at.x.saturating_add(CELL), at.x.saturating_add(3 * CELL));
        // A state is never said by a colour alone: it has a glyph and a word.
        let word = if tile.crashed {
            canvas.fill(at, theme.rgb(Token::DangerBg));
            canvas.text(glyph, y, Size::Body, theme.rgb(Token::Red), CRASHED);
            Some(("Crashed", Token::Red))
        } else if tile.asking > 0 {
            canvas.fill(at, theme.rgb(Token::WarnBg));
            canvas.bits(glyph, y, &icons::WARNING, icons::WIDTH, theme.rgb(Token::Amber));
            Some(("Asks", Token::Amber))
        } else {
            canvas.text(glyph, y, Size::Body, theme.rgb(Token::Text), RUNS);
            None
        };
        let x = canvas.text(name_at, y, Size::Body, theme.rgb(Token::Text), name);
        if let Some((word, token)) = word {
            canvas.text(x.saturating_add(CELL), y, Size::Body, theme.rgb(token), word);
        }
        if front {
            canvas.fill(Rect::new(at.x, at.bottom().saturating_sub(2), at.w, 2), theme.rgb(Token::Cyan));
        }
    });
    if selected {
        widgets::focus(canvas, theme, at);
    }
}

/// The shelf: a tile for each program with a window, the Workbench's first,
/// and the two keys that change what is in front. When there are more tiles
/// than places, the places show the tiles around the one that is selected
/// or in front, and the others are not drawn.
pub fn shelf(canvas: &mut Canvas, theme: Theme, layout: &Layout, launcher: &Launcher) {
    let rect = layout.shelf;
    within(canvas, rect, |canvas| {
        canvas.fill(rect, theme.rgb(Token::Base));
        let y = widgets::middle(rect, Size::Body);
        canvas.text(rect.x.saturating_add(PADDING), y, Size::Body, theme.rgb(Token::Text2), "Running");
        let hints = "F9 next app   F11 launcher";
        canvas.text_end(rect.right().saturating_sub(PADDING), y, Size::Body, theme.rgb(Token::Muted), hints);

        let places = layout.tile_count() as usize;
        let tiles = launcher.tiles();
        let on_shelf = launcher.front() == Front::Launcher && launcher.focus() == Focus::Shelf;
        let current = match launcher.front() {
            _ if on_shelf => launcher.shelf_selected(),
            Front::App(pid) => tiles.iter().position(|tile| tile.pid == pid).unwrap_or(0),
            _ => 0,
        };
        let first = (current + 1).saturating_sub(places);
        for (place, (index, one)) in tiles.iter().enumerate().skip(first).take(places).enumerate() {
            let Some(at) = layout.tile(place as u32) else {
                break;
            };
            tile(canvas, theme, launcher, at, one, on_shelf && index == launcher.shelf_selected());
        }
    });
}

/// One row of the launcher's list: the app's name, what it is, whether it
/// runs, and what it reaches now.
fn row(canvas: &mut Canvas, theme: Theme, at: Rect, view: &RowView, selected: Option<Focus>) {
    match selected {
        Some(Focus::List) => widgets::selection(canvas, theme, at),
        // The list will have the focus again: its row keeps a quiet mark.
        Some(Focus::Shelf) => widgets::remembered(canvas, theme, at.inset(1)),
        None => {}
    }
    within(canvas, at, |canvas| {
        let (x, y) = (at.x.saturating_add(PADDING), widgets::middle(at, Size::Body));
        let cell = |cells: u32| x.saturating_add(cells * CELL);
        let (text, text2) = (theme.rgb(Token::Text), theme.rgb(Token::Text2));
        let name = Rect::new(x, at.y, (ABOUT_CELL - 1) * CELL, at.h);
        label(canvas, name, x, y, text, view.row.name);
        let about = Rect::new(cell(ABOUT_CELL), at.y, (GLYPH_CELL - 1 - ABOUT_CELL) * CELL, at.h);
        label(canvas, about, about.x, y, text2, view.row.about);
        match view.state {
            State::Stopped => {}
            State::Starting => {
                canvas.text(cell(STATE_CELL), y, Size::Body, text2, "Starting");
            }
            State::Running => {
                canvas.text(cell(GLYPH_CELL), y, Size::Body, text, RUNS);
                canvas.text(cell(STATE_CELL), y, Size::Body, text, "Running");
            }
            State::Asks => {
                let amber = theme.rgb(Token::Amber);
                canvas.bits(cell(GLYPH_CELL), y, &icons::WARNING, icons::WIDTH, amber);
                canvas.text(cell(STATE_CELL), y, Size::Body, amber, "Asks");
            }
            State::Crashed => {
                let red = theme.rgb(Token::Red);
                canvas.text(cell(GLYPH_CELL), y, Size::Body, red, CRASHED);
                canvas.text(cell(STATE_CELL), y, Size::Body, red, "Crashed");
            }
        }
        // Of an Outside program every grant counts, whatever it is over,
        // and the word that says what it is stands last, whole.
        let (one, many) = if view.row.outside { ("grant", "grants") } else { ("file", "files") };
        let mut access = Buf::<24>::new();
        let ink = match (view.row.system, view.files) {
            (true, _) => {
                access.push_str("System");
                text2
            }
            (false, 0) => {
                access.push_str("No access");
                text2
            }
            (false, count) => {
                let _ = write!(access, "{count} {}", if count == 1 { one } else { many });
                text
            }
        };
        let mut end = at.right().saturating_sub(PADDING);
        if view.row.outside {
            end = canvas.text_end(end, y, Size::Body, theme.rgb(Token::Amber), "Outside");
            access.push_str(" \u{b7} ");
        }
        canvas.text_end(end, y, Size::Body, ink, access.as_str());
    });
}

/// The three lines of details of the selected row.
fn details(canvas: &mut Canvas, theme: Theme, panel: &Panel, view: &RowView) {
    let mut lines = [Buf::<96>::new(); 3];
    let row = view.row;
    let _ = write!(lines[0], "{}  \u{b7}  process {}  \u{b7}  {}", row.name, row.process, row.image);
    lines[1].push_str(row.requests);
    if !row.system {
        lines[1].push_str("  \u{b7}  declaring grants nothing");
    }
    let _ = match view.crash {
        None => write!(lines[2], "Last crash: none"),
        Some(crash) => {
            let secs = crash.time_ms / 1000;
            let (minutes, seconds) = (secs / 60, secs % 60);
            write!(lines[2], "Last crash: +{minutes:02}:{seconds:02}  vector {} at {:#x}", crash.vector, crash.addr)
        }
    };
    for (index, line) in lines.iter().enumerate() {
        let Some(at) = panel.detail(index as u32) else {
            break;
        };
        let ink = theme.rgb(if index == 0 { Token::Text } else { Token::Text2 });
        label(canvas, at, at.x, widgets::middle(at, Size::Body), ink, line.as_str());
    }
}

/// The launcher: its title, the field that filters with the caret while the
/// list has the focus, the rows the filter leaves, the details of the
/// selected row when they are asked for, and the keys.
pub fn launcher(canvas: &mut Canvas, theme: Theme, layout: &Layout, launcher: &Launcher) {
    let panel = layout.launcher();
    within(canvas, panel.panel, |canvas| {
        widgets::panel(canvas, theme, panel.panel);
        let (text, text2) = (theme.rgb(Token::Text), theme.rgb(Token::Text2));
        canvas.text(panel.title.x, widgets::middle(panel.title, Size::Heading), Size::Heading, text, "Launcher");

        let on_list = launcher.focus() == Focus::List;
        let field = panel.field;
        within(canvas, field, |canvas| {
            let y = widgets::middle(field, Size::Body);
            let x = canvas.text(field.x, y, Size::Body, text2, "Find an app:");
            let x = canvas.text(x.saturating_add(CELL), y, Size::Body, text, launcher.filter());
            if on_list {
                canvas.fill(Rect::new(x, y, 2, Size::Body.height()), theme.rgb(Token::Cyan));
            }
        });
        for above in [panel.field, panel.list, panel.details] {
            widgets::rule(canvas, theme, field.x, above.bottom().saturating_add(8), field.w);
        }

        if launcher.rows() == 0
            && let Some(at) = panel.row(0)
        {
            label(canvas, at, at.x.saturating_add(PADDING), widgets::middle(at, Size::Body), text2, "No app matches");
        }
        for index in 0..LAUNCHER_ROWS {
            let (Some(at), Some(view)) = (panel.row(index), launcher.row(index as usize)) else {
                break;
            };
            let selected = index as usize == launcher.selected();
            row(canvas, theme, at, &view, selected.then_some(launcher.focus()));
        }
        if launcher.details()
            && let Some(view) = launcher.row(launcher.selected())
        {
            details(canvas, theme, &panel, &view);
        }

        let keys = if on_list {
            "Up/Down select   Enter launch   Right details   Tab shelf   Esc clear"
        } else {
            "Left/Right select   Enter show   Del dismiss   Tab list"
        };
        let hint = panel.hint;
        label(canvas, hint, hint.x, widgets::middle(hint, Size::Body), theme.rgb(Token::Muted), keys);
    });
}

/// The top bar while a sheet is open (docs/05 section 3.3): the trusted band
/// on all of its rows, with the key, who asks, and on the right how many
/// requests wait and the Workbench's key. Its text is in the rows 8 to 23.
/// What does not fit beside the name is left out. In debug mode the band
/// carries "Debug: registers" as the top bar does (docs/12 section 9.3), in
/// `amber` on a ground of `base`, since `amber` on the band is not read: at
/// the top bar's place, or one cell after a name that reaches it.
pub fn trusted_bar(canvas: &mut Canvas, theme: Theme, layout: &Layout, name: &str, asking: u32, debug: bool) {
    trusted_bar_with(canvas, theme, layout, name, asking, debug, "");
}

/// The trusted band with the note of the top bar (docs/05 section 3.4),
/// which is in `amber` on a ground of `base` as the debug marker is, and
/// stands after it. Without a note it is [`trusted_bar`].
pub fn trusted_bar_with(
    canvas: &mut Canvas,
    theme: Theme,
    layout: &Layout,
    name: &str,
    asking: u32,
    debug: bool,
    note: &str,
) {
    let rect = layout.top_bar;
    within(canvas, rect, |canvas| {
        let mut text = Buf::<64>::new();
        let _ = write!(text, "Stillkey asks \u{b7} {name}");
        let mut after = widgets::band(canvas, theme, rect, Size::Body, text.as_str());
        let y = widgets::middle(rect, Size::Body);
        let marker = layout.marker();
        let shown = [(debug, "Debug: registers"), (!note.is_empty(), note)];
        for (_, words) in shown.into_iter().filter(|(shown, _)| *shown) {
            let (x, width) = (marker.x.max(after.saturating_add(CELL)), Size::Body.of(words));
            let ground = Rect::new(x.saturating_sub(CELL / 2), marker.y, width.saturating_add(CELL), marker.h);
            canvas.fill(ground, theme.rgb(Token::Base));
            let place = Rect::new(x, marker.y, width, marker.h);
            label(canvas, place, x, marker.y, theme.rgb(Token::Amber), words);
            after = ground.right();
        }
        let waiting = counted(asking, "asking", "asking");
        let mut end = rect.right().saturating_sub(PADDING);
        for item in ["F12 Workbench", waiting.as_str()] {
            let start = end.saturating_sub(Size::Body.of(item));
            if start < after.saturating_add(GAP) {
                continue;
            }
            canvas.text_end(end, y, Size::Body, theme.rgb(Token::Void), item);
            end = start.saturating_sub(GAP);
        }
    });
}

/// What a screen says on which the desktop is not drawn (docs/12 section 4).
pub const TOO_SMALL: &str = "This screen is too small for the desktop";

/// A screen on which the desktop is not drawn: `void`, and one line in its
/// middle.
pub fn too_small(canvas: &mut Canvas, theme: Theme) {
    let screen = canvas.bounds();
    canvas.fill(screen, theme.rgb(Token::Void));
    let x = screen.w.saturating_sub(Size::Body.of(TOO_SMALL)) / 2;
    let y = screen.h.saturating_sub(Size::Body.height()) / 2;
    canvas.text(x, y, Size::Body, theme.rgb(Token::Text), TOO_SMALL);
}

/// What a sheet asks.
#[derive(Clone, Copy, Debug)]
pub struct Asked<'a> {
    /// The name the registry has for the app that asks.
    pub name: &'a str,
    pub pid: u64,
    pub path: &'a str,
    pub action: u32,
    /// The button that has the focus.
    pub focus: Button,
}

/// The verb of an action, as a sentence has it and as a label has it.
fn verb(code: u32) -> (&'static str, &'static str) {
    match code {
        action::READ => ("read", "Read"),
        _ => ("use", "Use"),
    }
}

/// Calls `line` with the lines of `text`, broken at spaces into lines of at
/// most `cells` characters; no more than `lines` of them. A word longer than
/// a line is broken at the line's end.
pub(crate) fn wrapped(text: &str, cells: usize, lines: u32, mut line: impl FnMut(u32, &str)) {
    let mut rest = text;
    for index in 0..lines {
        rest = rest.trim_start_matches(' ');
        if rest.is_empty() {
            break;
        }
        let limit = rest.char_indices().nth(cells).map_or(rest.len(), |(at, _)| at);
        let end = match rest[..limit].rfind(' ') {
            _ if limit == rest.len() || rest[limit..].starts_with(' ') => limit,
            Some(space) => space,
            None => limit,
        };
        line(index, &rest[..end]);
        rest = &rest[end..];
    }
}

/// One line of the sheet's facts: what it is, and its value.
fn fact(canvas: &mut Canvas, theme: Theme, at: Option<Rect>, label: &str, value: &str, ink: Token) {
    let Some(at) = at else {
        return;
    };
    within(canvas, at, |canvas| {
        let y = widgets::middle(at, Size::Body);
        canvas.text(at.x, y, Size::Body, theme.rgb(Token::Text2), label);
        canvas.text(at.x.saturating_add(VALUE_CELL * CELL), y, Size::Body, theme.rgb(ink), value);
    });
}

/// What every sheet begins with: its panel with an outline, and its band
/// with the key, the words and the Workbench's key.
fn ground_of_sheet(canvas: &mut Canvas, theme: Theme, rect: Rect, band: Rect) {
    widgets::panel(canvas, theme, rect);
    canvas.frame(rect, 1, theme.rgb(Token::BorderStrong));
    widgets::band(canvas, theme, band, Size::Heading, "Stillkey asks");
    let end = band.right().saturating_sub(PADDING);
    let y = widgets::middle(band, Size::Body);
    canvas.text_end(end, y, Size::Body, theme.rgb(Token::Void), "F12 Workbench");
}

/// Who asks, as every sheet says it: the app's name, its PID and that it is
/// not trusted. Gives the column after the last of it.
fn who_asks(canvas: &mut Canvas, theme: Theme, at: Rect, name: &str, pid: u64) -> u32 {
    fact(canvas, theme, Some(at), "App", name, Token::Text);
    let mut note = Buf::<48>::new();
    let _ = write!(note, "PID {pid} \u{b7} untrusted app");
    let cell = NOTE_CELL.max(VALUE_CELL + name.chars().count() as u32 + 2);
    let x = at.x.saturating_add(cell.saturating_mul(CELL));
    label_in(canvas, at, x, theme.rgb(Token::Text2), note.as_str());
    x.saturating_add(Size::Body.of(note.as_str()))
}

/// The request sheet (docs/05 section 3.3): its band, who asks for what, the
/// three facts in their order, what allowing means, the two buttons with the
/// focus mark on one, and the keys. A path that is longer than a line goes
/// on in the next and is never cut in the middle.
pub fn sheet(canvas: &mut Canvas, theme: Theme, layout: &Layout, asked: &Asked) {
    let sheet = layout.sheet();
    let (name, (does, act)) = (asked.name, verb(asked.action));
    within(canvas, sheet.rect, |canvas| {
        ground_of_sheet(canvas, theme, sheet.rect, sheet.band);

        let mut title = Buf::<64>::new();
        let _ = write!(title, "{name} wants to {does} one file");
        within(canvas, sheet.title, |canvas| {
            let y = widgets::middle(sheet.title, Size::Heading);
            canvas.text(sheet.title.x, y, Size::Heading, theme.rgb(Token::Text), title.as_str());
        });

        // App, then the lines of the path and the volume under them, then
        // Action.
        if let Some(at) = sheet.fact(0) {
            who_asks(canvas, theme, at, name, asked.pid);
        }
        let per_line = (sheet.facts.w / CELL).saturating_sub(VALUE_CELL) as usize;
        let (mut row, mut rest) = (1, asked.path);
        while row <= SHEET_PATH_LINES && !rest.is_empty() {
            let cut = rest.char_indices().nth(per_line).map_or(rest.len(), |(at, _)| at);
            fact(canvas, theme, sheet.fact(row), if row == 1 { "File" } else { "" }, &rest[..cut], Token::Text);
            rest = &rest[cut..];
            row += 1;
        }
        fact(canvas, theme, sheet.fact(row), "", "read-only test volume", Token::Text2);
        fact(canvas, theme, sheet.fact(row + 1), "Action", act, Token::Text);

        let mut means = Buf::<320>::new();
        let _ = write!(
            means,
            "If you allow this, {name} can {does} this file until you revoke it in the Workbench or {name} closes. \
             It cannot change the file or see other files. Revoking stops further reading; it cannot take back \
             what {name} has already read."
        );
        within(canvas, sheet.text, |canvas| {
            let x = sheet.text.x;
            wrapped(means.as_str(), (sheet.text.w / CELL) as usize, SHEET_TEXT_LINES, |index, line| {
                let y = sheet.text.y.saturating_add(index * LINE).saturating_add((LINE - Size::Body.height()) / 2);
                canvas.text(x, y, Size::Body, theme.rgb(Token::Text), line);
            });
        });

        let mut allow = Buf::<24>::new();
        let _ = write!(allow, "Allow {does}");
        widgets::button(canvas, theme, sheet.deny, "Deny", asked.focus == Button::Deny);
        widgets::button(canvas, theme, sheet.allow, allow.as_str(), asked.focus == Button::Allow);

        let keys = "Left/Right or Tab choose   Enter or Space confirm   Esc deny";
        label_in(canvas, sheet.hint, sheet.hint.x, theme.rgb(Token::Muted), keys);
    });
}

/// What a list sheet or the access sheet shows.
#[derive(Clone, Copy, Debug)]
pub struct Listed<'a> {
    /// The name the registry has for the app.
    pub name: &'a str,
    pub pid: u64,
    /// The app talks to a model outside the machine.
    pub outside: bool,
    /// It is the access sheet, which the person opened.
    pub access: bool,
    /// Every row, with its tick as it is now.
    pub rows: &'a [Row],
    /// The first row that is on the screen.
    pub first: usize,
    pub focus: Button,
}

/// What a row of a list would allow, in words.
pub fn line_text(row: &Row) -> Buf<96> {
    let does = match row.action {
        action::START => "Start",
        action::SEE => "See",
        action::TYPE => "Type in",
        action::END => "End",
        action::READ => "Read",
        _ => "Use",
    };
    let what = match &row.target {
        Target::App(app) => registry_row(*app).map_or("App", |row| row.name),
        Target::File(path) => path.as_str(),
    };
    let mut text = Buf::new();
    let _ = write!(text, "{does} {what}");
    text
}

/// What the top bar says while an app can be acted on (docs/05 section
/// 3.4): at most two names, then how many more. Nothing without an app.
pub fn mark_text(mark: &Mark) -> Buf<64> {
    let mut text = Buf::new();
    for (at, app) in mark.rows.iter().take(mark.shown).enumerate() {
        let name = registry_row(*app).map_or("App", |row| row.name);
        let _ = write!(text, "{}{name}", if at == 0 { "Assistant controls " } else { ", " });
    }
    if mark.shown > 0 && mark.more > 0 {
        let _ = write!(text, " +{}", mark.more);
    }
    text
}

/// What the top bar says after hands off.
pub fn notice_text(grants: u32) -> Buf<40> {
    let mut text = Buf::new();
    let _ = write!(text, "Hands off: {grants} {} ended", if grants == 1 { "grant" } else { "grants" });
    text
}

/// The list sheet and the access sheet (docs/05 section 3.4): the band of
/// every sheet, what is asked, who asks, the rows that are on the screen
/// with their ticks, what may leave the machine, the two buttons, and the
/// keys. The focus is on one button or on one row.
pub fn list_sheet(canvas: &mut Canvas, theme: Theme, layout: &Layout, listed: &Listed) {
    let total = listed.rows.len();
    let shown = total.min(LIST_ROWS as usize);
    let first = listed.first.min(total - shown);
    let sheet = layout.list_sheet(shown as u32);
    let name = listed.name;
    let (text, text2, amber) = (theme.rgb(Token::Text), theme.rgb(Token::Text2), theme.rgb(Token::Amber));
    within(canvas, sheet.rect, |canvas| {
        ground_of_sheet(canvas, theme, sheet.rect, sheet.band);

        let mut title = Buf::<64>::new();
        let _ = match listed.access {
            true => write!(title, "What {name} may do"),
            false => write!(title, "{name} asks for {total} {}", if total == 1 { "thing" } else { "things" }),
        };
        within(canvas, sheet.title, |canvas| {
            let y = widgets::middle(sheet.title, Size::Heading);
            canvas.text(sheet.title.x, y, Size::Heading, text, title.as_str());
            // Which rows of how many, when not all of them are on the screen.
            if total > shown {
                let mut range = Buf::<48>::new();
                let _ = write!(range, "{}-{} of {total}", first + 1, first + shown);
                let y = widgets::middle(sheet.title, Size::Body);
                canvas.text_end(sheet.title.right(), y, Size::Body, text2, range.as_str());
            }
        });

        let after = who_asks(canvas, theme, sheet.who, name, listed.pid);
        if listed.outside {
            label_in(canvas, sheet.who, after.saturating_add(2 * CELL), amber, "Outside");
        }

        for (place, (at, row)) in listed.rows.iter().enumerate().skip(first).take(shown).enumerate() {
            let (Some(rect), Some(tick)) = (sheet.row(place as u32), sheet.tick(place as u32)) else {
                break;
            };
            if listed.focus == Button::List(at) {
                widgets::selection(canvas, theme, rect);
            }
            // The tick is a box, and a mark in it: never a colour alone.
            canvas.frame(tick, 1, text);
            if row.tick {
                canvas.fill(tick.inset(3), text);
            }
            let x = rect.x.saturating_add(4 * CELL);
            let words = Rect::new(x, rect.y, rect.right().saturating_sub(PADDING).saturating_sub(x), rect.h);
            label_in(canvas, words, x, text, line_text(row).as_str());
        }

        if listed.outside {
            let mut note = Buf::<160>::new();
            let _ = write!(note, "What {name} can read or see it may send to the model outside this machine.");
            within(canvas, sheet.note, |canvas| {
                wrapped(note.as_str(), (sheet.note.w / CELL) as usize, LIST_NOTE_LINES, |index, line| {
                    let y = sheet.note.y.saturating_add(index * LINE).saturating_add((LINE - Size::Body.height()) / 2);
                    canvas.text(sheet.note.x, y, Size::Body, amber, line);
                });
            });
        }

        // On the access sheet the person decides for themself: nobody asks.
        let (deny, allow, esc) =
            if listed.access { ("Cancel", "Apply", "cancel") } else { ("Deny", "Allow ticked", "deny") };
        widgets::button(canvas, theme, sheet.deny, deny, listed.focus == Button::Deny);
        widgets::button(canvas, theme, sheet.allow, allow, listed.focus == Button::Allow);

        let mut keys = Buf::<96>::new();
        let _ = write!(keys, "Tab list/buttons   Up/Down row   Space tick   Enter confirm   Esc {esc}");
        label_in(canvas, sheet.hint, sheet.hint.x, theme.rgb(Token::Muted), keys.as_str());
    });
}

/// What the result strip says (docs/05 section 3.3). `name` is the name the
/// registry has for the app; `path` is empty when the strip is about no
/// path: a list, a window or a start.
pub fn strip_text(kind: Kind, name: &str, path: &str) -> Buf<160> {
    let mut text = Buf::new();
    let _ = match (kind, path.is_empty()) {
        (Kind::Allowed, false) => write!(text, "{name} can now read {path} \u{b7} F12 to manage"),
        (Kind::Allowed, true) => write!(text, "{name} was given what you allowed \u{b7} F12 to manage"),
        (Kind::Denied, false) => write!(text, "{name} was not given {path}"),
        (Kind::Denied, true) => write!(text, "{name} was given nothing"),
        (Kind::NoFile, false) => write!(text, "{path} does not exist; nothing was shared"),
        (Kind::NoFile, true) => write!(text, "What {name} asked for does not exist; nothing was shared"),
        (Kind::Failed, false) => write!(text, "{name} could not be given {path}"),
        (Kind::Failed, true) => write!(text, "{name} could not get a window"),
        (Kind::NotAll, _) => write!(text, "{name} was not given all that you allowed \u{b7} F12 to see"),
        (Kind::StartFailed, _) => write!(text, "{name} could not be started"),
    };
    text
}

/// The result strip: the last row of the app area, with a boundary above it.
pub fn strip(canvas: &mut Canvas, theme: Theme, layout: &Layout, kind: Kind, name: &str, path: &str) {
    let rect = layout.strip();
    within(canvas, rect, |canvas| {
        canvas.fill(rect, theme.rgb(Token::Raised));
        canvas.fill(Rect::new(rect.x, rect.y, rect.w, 1), theme.rgb(Token::BorderStrong));
        let text = strip_text(kind, name, path);
        label_in(canvas, rect, rect.x.saturating_add(PADDING), theme.rgb(Token::Text), text.as_str());
    });
}
