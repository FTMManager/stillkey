//! What `desktop` draws of its own (docs/05 section 3.1): the ground, the
//! top bar, the shelf and the launcher. Each call draws in its rectangle of
//! the layout and nowhere else, and never where the clip does not let it.

use core::fmt::Write;

use sk_ui::buf::Buf;
use sk_ui::font::Size;
use sk_ui::tokens::{Theme, Token};
use sk_ui::widgets::{self, PADDING};
use sk_ui::{Canvas, Rect, icons};

use crate::desk::Bar;
use crate::launcher::{Focus, Front, Launcher, RowView, State, Tile};
use crate::layout::{LAUNCHER_ROWS, Launcher as Panel, Layout};

/// The width of a cell of body text.
const CELL: u32 = 8;
/// The space between two things of a bar: three cells.
const GAP: u32 = 3 * CELL;
/// The cells of a row of the launcher at which what the app is, its state's
/// glyph and its state's word begin.
const ABOUT_CELL: u32 = 12;
const GLYPH_CELL: u32 = 45;
const STATE_CELL: u32 = 47;
/// The glyphs that say a program runs and that it crashed.
const RUNS: &str = "\u{25cf}";
const CRASHED: &str = "\u{d7}";

/// Draws with the clip narrowed to `rect`; nothing when the clip leaves no
/// pixel of it.
fn within(canvas: &mut Canvas, rect: Rect, draw: impl FnOnce(&mut Canvas)) {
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
fn counted(count: u32, one: &str, many: &str) -> Buf<24> {
    let mut text = Buf::new();
    let _ = write!(text, "{count} {}", if count == 1 { one } else { many });
    text
}

/// The ground of the desktop, where nothing else is.
pub fn ground(canvas: &mut Canvas, theme: Theme, rect: Rect) {
    canvas.fill(rect, theme.rgb(Token::Void));
}

/// The top bar while no sheet is open: the system's name and what is in
/// front on the left, and on the right what runs, what is granted, what
/// crashed, what waits for an answer, the time and the Workbench's key.
/// Its text is in the rows 8 to 23; the rows above and below stay `base`
/// from edge to edge.
pub fn top_bar(canvas: &mut Canvas, theme: Theme, layout: &Layout, launcher: &Launcher, bar: &Bar) {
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

        // From the right edge to the left. The hint is left out when there
        // is no room for all of it.
        let asking = launcher.asking();
        let crashes = if bar.crashes > 0 { Token::Red } else { Token::Text2 };
        let mut hint = Buf::<24>::new();
        hint.push_str("F12 Workbench");
        let items = [
            (hint, Token::Muted, true),
            (uptime(bar.up_s), Token::Text2, true),
            (counted(asking, "asking", "asking"), Token::Amber, asking > 0),
            (counted(bar.crashes, "crash", "crashes"), crashes, true),
            (counted(bar.grants, "grant active", "grants active"), Token::Text, true),
            (counted(launcher.running(), "running", "running"), Token::Text, true),
        ];
        let end = rect.right().saturating_sub(PADDING);
        let left = marker.right().saturating_add(GAP);
        let width = |from: usize| -> u32 {
            let shown = items[from..].iter().filter(|item| item.2);
            shown.map(|item| Size::Body.of(item.0.as_str()).saturating_add(GAP)).sum::<u32>().saturating_sub(GAP)
        };
        let from = usize::from(end.saturating_sub(width(0)) < left);
        within(canvas, Rect::new(left, y, end.saturating_sub(left), line.h), |canvas| {
            let mut end = end;
            for (text, token, _) in items[from..].iter().filter(|item| item.2) {
                let start = canvas.text_end(end, y, Size::Body, theme.rgb(*token), text.as_str());
                end = start.saturating_sub(GAP);
            }
        });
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
            (false, files) => {
                let _ = write!(access, "{files} {}", if files == 1 { "file" } else { "files" });
                text
            }
        };
        canvas.text_end(at.right().saturating_sub(PADDING), y, Size::Body, ink, access.as_str());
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
