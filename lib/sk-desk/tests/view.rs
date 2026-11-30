//! What `desktop` draws of its own: the top bar, the shelf and the launcher
//! (docs/05 section 3.1).

use sk_desk::desk::Bar;
use sk_desk::keys::KeyEvent;
use sk_desk::launcher::{Act, Crash, Launcher};
use sk_desk::layout::Layout;
use sk_desk::view;
use sk_ui::font::{self, Size};
use sk_ui::tokens::{Theme, Token};
use sk_ui::{Canvas, PIXEL, Rect};
use stillkey_abi::keys::{DOWN, ENTER, RIGHT, STATE_DOWN, TAB};
use stillkey_abi::launcher::{FAULTER, IMPOSTER, NOTES, TICKER, WORKBENCH};

const ID_NOTES: u32 = 4;
const ID_TICKER: u32 = 6;
const ID_FAULTER: u32 = 7;
const ID_WORKBENCH: u32 = 36;
const ID_IMPOSTER: u32 = 37;

const BENCH: u64 = 4;
/// A colour no token has: what a test's picture starts in.
const PINK: u32 = 0xFF_00_FF;
const THEMES: [Theme; 2] = [Theme::Normal, Theme::Contrast];
const SCREENS: [(u32, u32); 3] = [(1280, 800), (1024, 768), (1920, 1080)];

fn picture(width: u32, height: u32) -> Vec<u8> {
    [0xFF, 0x00, 0xFF, 0].repeat((width * height) as usize)
}

fn press(launcher: &mut Launcher, key: u32) -> Act {
    launcher.key(KeyEvent { key, mods: 0, state: STATE_DOWN })
}

/// The launcher of the first frame: the Workbench runs, nothing else does.
fn first() -> Launcher {
    let mut launcher = Launcher::new();
    for (id, row) in [
        (ID_NOTES, NOTES),
        (ID_TICKER, TICKER),
        (ID_FAULTER, FAULTER),
        (ID_WORKBENCH, WORKBENCH),
        (ID_IMPOSTER, IMPOSTER),
    ] {
        assert!(launcher.entry(id, row));
    }
    assert!(launcher.client(BENCH, ID_WORKBENCH, false));
    launcher
}

/// The same with Notes started, as PID 5, and in front.
fn with_notes() -> Launcher {
    let mut launcher = first();
    assert_eq!(press(&mut launcher, ENTER), Act::Start(ID_NOTES));
    assert!(launcher.client(5, ID_NOTES, false));
    launcher
}

/// Whether the cell at `x`, `y` holds the glyph of `ch` in the colour `ink`
/// and no other pixel of that colour.
fn glyph_at(canvas: &Canvas, x: u32, y: u32, ch: char, ink: u32) -> bool {
    font::glyph(Size::Body, ch).iter().enumerate().all(|(row, bits)| {
        (0..8).all(|column| (canvas.at(x + column, y + row as u32) == Some(ink)) == (bits & (0x8000 >> column) != 0))
    })
}

/// Whether `text` stands at `x`, `y` in the colour `ink`.
fn text_at(canvas: &Canvas, x: u32, y: u32, text: &str, ink: u32) -> bool {
    text.chars().enumerate().all(|(cell, ch)| glyph_at(canvas, x + cell as u32 * 8, y, ch, ink))
}

/// How many pixels of `rect` have the colour `rgb`.
fn count_in(canvas: &Canvas, rect: Rect, rgb: u32) -> usize {
    let pixels = (rect.y..rect.bottom()).flat_map(|y| (rect.x..rect.right()).map(move |x| (x, y)));
    pixels.filter(|&(x, y)| canvas.at(x, y) == Some(rgb)).count()
}

/// Whether every pixel outside `rect` still has the colour of [`picture`].
fn untouched_outside(canvas: &Canvas, rect: Rect) -> bool {
    let pink = [0xFF, 0x00, 0xFF, 0];
    canvas.bytes().chunks_exact(PIXEL).enumerate().all(|(at, pixel)| {
        let (x, y) = (at as u32 % canvas.width(), at as u32 / canvas.width());
        let inside = x >= rect.x && x < rect.right() && y >= rect.y && y < rect.bottom();
        inside || pixel == pink
    })
}

const BUSY: Bar = Bar { grants: 1, crashes: 2, debug: true, up_s: 3_725 };

#[test]
fn the_top_bar_is_base_above_and_below_its_text_and_draws_nowhere_else() {
    let mut launcher = with_notes();
    launcher.set_asking(5, 1);
    for theme in THEMES {
        for (width, height) in SCREENS {
            let layout = Layout::of(width, height).unwrap();
            let mut bytes = picture(width, height);
            let mut canvas = Canvas::new(&mut bytes, width, height).unwrap();
            view::top_bar(&mut canvas, theme, &layout, &launcher, &BUSY);
            let base = theme.rgb(Token::Base);
            for y in (0..8).chain(24..32) {
                assert!((0..width).all(|x| canvas.at(x, y) == Some(base)), "{theme:?} {width}: row {y}");
            }
            assert!(untouched_outside(&canvas, layout.top_bar), "{theme:?} {width}");
            assert_eq!(count_in(&canvas, layout.top_bar, PINK), 0);
        }
    }
}

#[test]
fn the_top_bar_names_the_system_and_what_is_in_front() {
    let layout = Layout::of(1280, 800).unwrap();
    let (text, text2) = (Theme::Normal.rgb(Token::Text), Theme::Normal.rgb(Token::Text2));
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();

    view::top_bar(&mut canvas, Theme::Normal, &layout, &first(), &Bar::default());
    assert!(text_at(&canvas, 16, 8, "Stillkey", text));
    assert!(text_at(&canvas, 104, 8, "Home", text2));

    view::top_bar(&mut canvas, Theme::Normal, &layout, &with_notes(), &Bar::default());
    assert!(text_at(&canvas, 104, 8, "Notes", text2));
    // What was there before is gone.
    assert!(glyph_at(&canvas, 104 + 5 * 8, 8, ' ', text2));
}

#[test]
fn the_top_bar_counts_from_the_right_edge() {
    let layout = Layout::of(1280, 800).unwrap();
    let theme = Theme::Normal;
    let rgb = |token| theme.rgb(token);
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();

    view::top_bar(&mut canvas, theme, &layout, &first(), &Bar { up_s: 7, ..Bar::default() });
    // Each thing ends three cells before the next begins; the last ends 16
    // pixels before the edge.
    assert!(text_at(&canvas, 1160, 8, "F12 Workbench", rgb(Token::Muted)));
    assert!(text_at(&canvas, 1072, 8, "up 00:07", rgb(Token::Text2)));
    assert!(text_at(&canvas, 976, 8, "0 crashes", rgb(Token::Text2)));
    assert!(text_at(&canvas, 832, 8, "0 grants active", rgb(Token::Text)));
    assert!(text_at(&canvas, 736, 8, "1 running", rgb(Token::Text)));
    assert_eq!(count_in(&canvas, layout.top_bar, rgb(Token::Red)), 0);
    assert_eq!(count_in(&canvas, layout.top_bar, rgb(Token::Amber)), 0);

    // One of a thing has the word for one; a crash is red, and says so in
    // words as well.
    let mut launcher = with_notes();
    launcher.set_asking(5, 1);
    view::top_bar(&mut canvas, theme, &layout, &launcher, &Bar { grants: 1, crashes: 1, debug: false, up_s: 3_725 });
    assert!(text_at(&canvas, 1056, 8, "up 1:02:05", rgb(Token::Text2)));
    assert!(text_at(&canvas, 968, 8, "1 asking", rgb(Token::Amber)));
    assert!(text_at(&canvas, 888, 8, "1 crash", rgb(Token::Red)));
    assert!(text_at(&canvas, 752, 8, "1 grant active", rgb(Token::Text)));
    assert!(text_at(&canvas, 656, 8, "2 running", rgb(Token::Text)));
}

#[test]
fn the_debug_marker_is_there_only_with_debug() {
    let layout = Layout::of(1280, 800).unwrap();
    let amber = Theme::Normal.rgb(Token::Amber);
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
    view::top_bar(&mut canvas, Theme::Normal, &layout, &first(), &Bar { debug: true, ..Bar::default() });
    assert_eq!(layout.marker(), Rect::new(224, 8, 128, 16));
    assert!(text_at(&canvas, 224, 8, "Debug: registers", amber));
    view::top_bar(&mut canvas, Theme::Normal, &layout, &first(), &Bar::default());
    assert_eq!(count_in(&canvas, layout.top_bar, amber), 0);
}

#[test]
fn a_bar_without_room_leaves_the_hint_out_and_keeps_off_the_marker() {
    let layout = Layout::of(900, 800).unwrap();
    let theme = Theme::Normal;
    let mut launcher = with_notes();
    launcher.set_asking(5, 1);
    let mut bytes = picture(900, 800);
    let mut canvas = Canvas::new(&mut bytes, 900, 800).unwrap();
    view::top_bar(&mut canvas, theme, &layout, &launcher, &Bar { grants: 1, crashes: 2, debug: true, up_s: 7 });
    assert_eq!(count_in(&canvas, layout.top_bar, theme.rgb(Token::Muted)), 0);
    assert!(text_at(&canvas, 820, 8, "up 00:07", theme.rgb(Token::Text2)));
    assert!(text_at(&canvas, 404, 8, "2 running", theme.rgb(Token::Text)));
    // On a bar narrower still, what does not fit is cut before the marker.
    let layout = Layout::of(600, 800).unwrap();
    let mut bytes = picture(600, 800);
    let mut canvas = Canvas::new(&mut bytes, 600, 800).unwrap();
    view::top_bar(&mut canvas, theme, &layout, &launcher, &Bar { grants: 1, crashes: 2, debug: true, up_s: 7 });
    let marker = layout.marker();
    assert!(text_at(&canvas, marker.x, marker.y, "Debug: registers", theme.rgb(Token::Amber)));
    let gap = Rect::new(marker.right(), 0, 24, 32);
    assert_eq!(count_in(&canvas, gap, theme.rgb(Token::Base)), 24 * 32);
}

#[test]
fn the_time_the_system_is_up() {
    assert_eq!(view::uptime(0).as_str(), "up 00:00");
    assert_eq!(view::uptime(59).as_str(), "up 00:59");
    assert_eq!(view::uptime(60).as_str(), "up 01:00");
    assert_eq!(view::uptime(3_599).as_str(), "up 59:59");
    assert_eq!(view::uptime(3_600).as_str(), "up 1:00:00");
    assert_eq!(view::uptime(86_399).as_str(), "up 23:59:59");
    assert_eq!(view::uptime(360_000).as_str(), "up 100:00:00");
    assert!(view::uptime(u64::MAX).as_str().starts_with("up 5124095576030431:"));
}

#[test]
fn the_launcher_draws_only_in_its_panel() {
    let mut launcher = with_notes();
    launcher.set_files(5, 2);
    launcher.set_crash(b"notes", Crash { time_ms: 75_000, vector: 14, addr: 0xFFFF_8000_0000_1000 });
    launcher.show_launcher();
    press(&mut launcher, RIGHT);
    for theme in THEMES {
        for (width, height) in SCREENS {
            let layout = Layout::of(width, height).unwrap();
            let mut bytes = picture(width, height);
            let mut canvas = Canvas::new(&mut bytes, width, height).unwrap();
            view::launcher(&mut canvas, theme, &layout, &launcher);
            let panel = layout.launcher().panel;
            assert!(untouched_outside(&canvas, panel), "{theme:?} {width}");
            assert_eq!(count_in(&canvas, panel, PINK), 0, "{theme:?} {width}");
        }
    }
}

#[test]
fn the_selected_row_has_the_bar_and_the_ground_of_the_selection() {
    let layout = Layout::of(1280, 800).unwrap();
    let panel = layout.launcher();
    let theme = Theme::Normal;
    let (cyan, select) = (theme.rgb(Token::Cyan), theme.rgb(Token::Select));
    let mut launcher = first();
    for selected in 0..3u32 {
        let mut bytes = picture(1280, 800);
        let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
        view::launcher(&mut canvas, theme, &layout, &launcher);
        for index in 0..4 {
            let row = panel.row(index).unwrap();
            let bar = Rect::new(row.x, row.y, 4, row.h);
            let marked = count_in(&canvas, bar, cyan) == 4 * 28;
            assert_eq!(marked, index == selected, "row {index} with {selected} selected");
            let ground = canvas.at(row.x + 8, row.y + 2) == Some(select);
            assert_eq!(ground, index == selected);
        }
        press(&mut launcher, DOWN);
    }
}

#[test]
fn a_row_says_the_name_what_the_app_is_its_state_and_what_it_reaches() {
    let layout = Layout::of(1280, 800).unwrap();
    let theme = Theme::Normal;
    let rgb = |token| theme.rgb(token);
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();

    view::launcher(&mut canvas, theme, &layout, &first());
    // Row 0 is at 278; its text 6 rows below, from 16 pixels in.
    assert!(text_at(&canvas, 344, 284, "Notes", rgb(Token::Text)));
    assert!(text_at(&canvas, 440, 284, "Shows one text file", rgb(Token::Text2)));
    assert!(text_at(&canvas, 864, 284, "No access", rgb(Token::Text2)));
    assert!(glyph_at(&canvas, 704, 284, ' ', rgb(Token::Text)), "a stopped app has no glyph");
    // The Workbench runs: a glyph and the word, not a colour alone.
    assert!(text_at(&canvas, 344, 368, "Workbench", rgb(Token::Text)));
    assert!(glyph_at(&canvas, 704, 368, '\u{25cf}', rgb(Token::Text)));
    assert!(text_at(&canvas, 720, 368, "Running", rgb(Token::Text)));
    assert!(text_at(&canvas, 888, 368, "System", rgb(Token::Text2)));

    // Notes is asked for, runs with a file, asks, and crashes.
    let mut launcher = first();
    press(&mut launcher, ENTER);
    view::launcher(&mut canvas, theme, &layout, &launcher);
    assert!(text_at(&canvas, 720, 284, "Starting", rgb(Token::Text2)));
    assert!(launcher.client(5, ID_NOTES, false));
    launcher.set_files(5, 1);
    view::launcher(&mut canvas, theme, &layout, &launcher);
    assert!(text_at(&canvas, 720, 284, "Running", rgb(Token::Text)));
    assert!(text_at(&canvas, 888, 284, "1 file", rgb(Token::Text)));
    launcher.set_files(5, 2);
    launcher.set_asking(5, 1);
    view::launcher(&mut canvas, theme, &layout, &launcher);
    assert!(text_at(&canvas, 720, 284, "Asks", rgb(Token::Amber)));
    assert!(text_at(&canvas, 880, 284, "2 files", rgb(Token::Text)));
    assert!(count_in(&canvas, Rect::new(704, 284, 8, 16), rgb(Token::Amber)) > 8, "the warning triangle");
    launcher.gone(5, true);
    view::launcher(&mut canvas, theme, &layout, &launcher);
    assert!(glyph_at(&canvas, 704, 284, '\u{d7}', rgb(Token::Red)));
    assert!(text_at(&canvas, 720, 284, "Crashed", rgb(Token::Red)));
    assert!(text_at(&canvas, 864, 284, "No access", rgb(Token::Text2)));
}

#[test]
fn the_field_shows_what_is_typed_and_the_caret_of_the_list() {
    let layout = Layout::of(1280, 800).unwrap();
    let theme = Theme::Normal;
    let (text, text2, cyan) = (theme.rgb(Token::Text), theme.rgb(Token::Text2), theme.rgb(Token::Cyan));
    let mut launcher = with_notes();
    launcher.show_launcher();
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();

    // The field is at 234; its text 6 rows below.
    view::launcher(&mut canvas, theme, &layout, &launcher);
    assert!(text_at(&canvas, 336, 240, "Find an app:", text2));
    let caret = |cells: u32| Rect::new(336 + 13 * 8 + cells * 8, 240, 2, 16);
    assert_eq!(count_in(&canvas, caret(0), cyan), 32);

    press(&mut launcher, u32::from(b't'));
    press(&mut launcher, u32::from(b'i'));
    view::launcher(&mut canvas, theme, &layout, &launcher);
    assert!(text_at(&canvas, 336 + 13 * 8, 240, "ti", text));
    assert_eq!(count_in(&canvas, caret(2), cyan), 32);
    // Only Ticker is left, in the first row.
    assert!(text_at(&canvas, 344, 284, "Ticker", text));
    assert!(glyph_at(&canvas, 344, 284 + 28, ' ', text));

    // A filter nothing matches.
    press(&mut launcher, u32::from(b'z'));
    view::launcher(&mut canvas, theme, &layout, &launcher);
    assert!(text_at(&canvas, 344, 284, "No app matches", text2));
    let row = layout.launcher().row(0).unwrap();
    assert_eq!(count_in(&canvas, row, cyan), 0, "no row is selected");
}

#[test]
fn the_details_are_three_lines_when_they_are_asked_for() {
    let layout = Layout::of(1280, 800).unwrap();
    let theme = Theme::Normal;
    let (text, text2) = (theme.rgb(Token::Text), theme.rgb(Token::Text2));
    let area = layout.launcher().details;
    let mut launcher = first();
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();

    view::launcher(&mut canvas, theme, &layout, &launcher);
    assert_eq!(count_in(&canvas, area, text) + count_in(&canvas, area, text2), 0);

    press(&mut launcher, RIGHT);
    view::launcher(&mut canvas, theme, &layout, &launcher);
    // The details are at 462; a line is 28 rows, its text 6 rows below.
    assert!(text_at(&canvas, 336, 468, "Notes  \u{b7}  process notes  \u{b7}  bin/notes", text));
    assert!(text_at(&canvas, 336, 496, "Asks to read /docs/welcome.txt  \u{b7}  declaring grants nothing", text2));
    assert!(text_at(&canvas, 336, 524, "Last crash: none", text2));

    launcher.set_crash(b"notes", Crash { time_ms: 75_400, vector: 14, addr: 0x40_1000 });
    view::launcher(&mut canvas, theme, &layout, &launcher);
    assert!(text_at(&canvas, 336, 524, "Last crash: +01:15  vector 14 at 0x401000", text2));

    // The Workbench declares nothing: it is part of the system.
    for _ in 0..3 {
        press(&mut launcher, DOWN);
    }
    view::launcher(&mut canvas, theme, &layout, &launcher);
    assert!(text_at(&canvas, 336, 468, "Workbench  \u{b7}  process workbench  \u{b7}  bin/workbench", text));
    assert!(text_at(&canvas, 336, 496, "Part of the system", text2));
    assert!(glyph_at(&canvas, 336 + 18 * 8, 496, ' ', text2));
}

#[test]
fn contrast_plus_has_a_black_panel_with_an_outline() {
    let layout = Layout::of(1280, 800).unwrap();
    let panel = layout.launcher().panel;
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
    view::launcher(&mut canvas, Theme::Contrast, &layout, &first());
    let outline = Theme::Contrast.rgb(Token::BorderStrong);
    assert_eq!(canvas.at(panel.x, panel.y), Some(outline));
    assert_eq!(canvas.at(panel.right() - 1, panel.bottom() - 1), Some(outline));
    assert_eq!(canvas.at(panel.x + 4, panel.y + 4), Some(0));
    assert!(text_at(&canvas, 344, 284, "Notes", 0xFF_FF_FF));
    // The selected row has an outline as well as its bar.
    let row = layout.launcher().row(0).unwrap();
    assert_eq!(canvas.at(row.right() - 1, row.y + 10), Some(outline));
}

#[test]
fn the_shelf_has_a_tile_for_each_program_and_marks_the_one_in_front() {
    let layout = Layout::of(1280, 800).unwrap();
    let theme = Theme::Normal;
    let rgb = |token| theme.rgb(token);
    let mut launcher = with_notes();
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
    view::shelf(&mut canvas, theme, &layout, &launcher);
    assert!(untouched_outside(&canvas, layout.shelf));
    assert_eq!(count_in(&canvas, layout.shelf, PINK), 0);
    // The shelf is at 760; its text 12 rows below.
    assert!(text_at(&canvas, 16, 772, "Running", rgb(Token::Text2)));
    assert!(text_at(&canvas, 1056, 772, "F9 next app   F11 launcher", rgb(Token::Muted)));

    // The Workbench's tile first, then Notes'.
    let (bench, notes) = (layout.tile(0).unwrap(), layout.tile(1).unwrap());
    assert_eq!((bench, notes), (Rect::new(96, 764, 152, 32), Rect::new(256, 764, 152, 32)));
    assert!(glyph_at(&canvas, 104, 772, '\u{25cf}', rgb(Token::Text)));
    assert!(text_at(&canvas, 120, 772, "Workbench", rgb(Token::Text)));
    assert!(text_at(&canvas, 280, 772, "Notes", rgb(Token::Text)));
    // Notes is in front: two rows of cyan under its tile and under no other.
    let under = |tile: Rect| Rect::new(tile.x, tile.bottom() - 2, tile.w, 2);
    assert_eq!(count_in(&canvas, under(notes), rgb(Token::Cyan)), 152 * 2);
    assert_eq!(count_in(&canvas, under(bench), rgb(Token::Cyan)), 0);
    // There is no third tile.
    let third = layout.tile(2).unwrap();
    assert_eq!(count_in(&canvas, third.outset(3), rgb(Token::Base)), 158 * 38);

    // With the launcher in front no tile is marked.
    launcher.show_launcher();
    view::shelf(&mut canvas, theme, &layout, &launcher);
    assert_eq!(count_in(&canvas, layout.shelf, rgb(Token::Cyan)), 0);
}

#[test]
fn a_tile_says_in_a_glyph_and_a_word_that_its_program_asks_or_crashed() {
    let layout = Layout::of(1280, 800).unwrap();
    let theme = Theme::Normal;
    let rgb = |token| theme.rgb(token);
    let mut launcher = with_notes();
    launcher.set_asking(5, 1);
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
    view::shelf(&mut canvas, theme, &layout, &launcher);
    let notes = layout.tile(1).unwrap();
    assert_eq!(canvas.at(notes.x + 2, notes.y + 2), Some(rgb(Token::WarnBg)));
    assert!(count_in(&canvas, Rect::new(264, 772, 8, 16), rgb(Token::Amber)) > 8, "the warning triangle");
    assert!(text_at(&canvas, 280, 772, "Notes", rgb(Token::Text)));
    assert!(text_at(&canvas, 328, 772, "Asks", rgb(Token::Amber)));

    launcher.gone(5, true);
    view::shelf(&mut canvas, theme, &layout, &launcher);
    assert_eq!(canvas.at(notes.x + 2, notes.y + 2), Some(rgb(Token::DangerBg)));
    assert!(glyph_at(&canvas, 264, 772, '\u{d7}', rgb(Token::Red)));
    assert!(text_at(&canvas, 328, 772, "Crashed", rgb(Token::Red)));
    // It is not in front any more.
    assert_eq!(count_in(&canvas, layout.shelf, rgb(Token::Cyan)), 0);
}

#[test]
fn the_focus_on_the_shelf_marks_a_tile_and_leaves_the_row_a_quiet_mark() {
    let layout = Layout::of(1280, 800).unwrap();
    let theme = Theme::Normal;
    let (cyan, strong) = (theme.rgb(Token::Cyan), theme.rgb(Token::BorderStrong));
    let mut launcher = with_notes();
    launcher.show_launcher();
    press(&mut launcher, TAB);
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
    view::shelf(&mut canvas, theme, &layout, &launcher);
    view::launcher(&mut canvas, theme, &layout, &launcher);

    // The first tile has the focus mark: two pixels of cyan three outside.
    let tile = layout.tile(0).unwrap();
    assert_eq!(canvas.at(tile.x - 3, tile.y - 3), Some(cyan));
    assert_eq!(canvas.at(tile.right() + 2, tile.bottom() + 2), Some(cyan));
    assert_eq!(count_in(&canvas, layout.tile(1).unwrap().outset(3), cyan), 0);
    // The row keeps an outline and loses its bar; the field has no caret.
    let panel = layout.launcher();
    let row = panel.row(0).unwrap();
    assert_eq!(canvas.at(row.x, row.y + 10), Some(strong));
    assert_eq!(count_in(&canvas, panel.panel, cyan), 0);
    assert!(text_at(&canvas, 336, 568, "Left/Right select", theme.rgb(Token::Muted)));

    press(&mut launcher, RIGHT);
    view::shelf(&mut canvas, theme, &layout, &launcher);
    let next = layout.tile(1).unwrap();
    assert_eq!(canvas.at(next.x - 3, next.y - 3), Some(cyan));
    assert_eq!(count_in(&canvas, tile.outset(3), cyan), 0);
}

#[test]
fn more_tiles_than_places_show_the_ones_around_the_app_in_front() {
    let layout = Layout::of(1024, 768).unwrap();
    assert_eq!(layout.tile_count(), 4);
    let theme = Theme::Normal;
    let (text, cyan) = (theme.rgb(Token::Text), theme.rgb(Token::Cyan));
    let mut launcher = first();
    for (pid, id) in [(5, ID_NOTES), (6, ID_TICKER), (7, ID_IMPOSTER), (8, ID_FAULTER)] {
        assert!(launcher.client(pid, id, false));
    }
    let mut bytes = picture(1024, 768);
    let mut canvas = Canvas::new(&mut bytes, 1024, 768).unwrap();
    let name_at = |place: u32| layout.tile(place).unwrap().x + 24;
    let y = layout.shelf.y + 12;

    // The launcher is in front: the first four.
    view::shelf(&mut canvas, theme, &layout, &launcher);
    assert!(text_at(&canvas, name_at(0), y, "Workbench", text));
    assert!(text_at(&canvas, name_at(3), y, "Imposter", text));
    assert!(untouched_outside(&canvas, layout.shelf));

    // The fifth comes to the front: it has the last place, and the others
    // moved one to the left.
    for _ in 0..4 {
        launcher.next_app();
    }
    view::shelf(&mut canvas, theme, &layout, &launcher);
    assert!(text_at(&canvas, name_at(0), y, "Notes", text));
    assert!(text_at(&canvas, name_at(3), y, "Faulter", text));
    let last = layout.tile(3).unwrap();
    assert_eq!(count_in(&canvas, Rect::new(last.x, last.bottom() - 2, last.w, 2), cyan), 152 * 2);
}

#[test]
fn a_screen_of_any_size_is_drawn_without_a_panic() {
    let mut launcher = with_notes();
    launcher.set_asking(5, 3);
    launcher.show_launcher();
    for theme in THEMES {
        for (width, height) in [(1, 73), (40, 100), (640, 480), (300, 2000)] {
            let layout = Layout::of(width, height).unwrap();
            let mut bytes = picture(width, height);
            let mut canvas = Canvas::new(&mut bytes, width, height).unwrap();
            view::ground(&mut canvas, theme, layout.app);
            view::top_bar(&mut canvas, theme, &layout, &launcher, &BUSY);
            view::shelf(&mut canvas, theme, &layout, &launcher);
            view::launcher(&mut canvas, theme, &layout, &launcher);
            assert_eq!(count_in(&canvas, layout.screen, PINK), 0, "{width}x{height}");
        }
    }
    // A clip is kept: nothing is drawn outside it.
    let layout = Layout::of(1280, 800).unwrap();
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
    let clip = Rect::new(600, 0, 100, 800);
    canvas.set_clip(clip);
    view::ground(&mut canvas, Theme::Normal, layout.screen);
    view::top_bar(&mut canvas, Theme::Normal, &layout, &launcher, &BUSY);
    view::shelf(&mut canvas, Theme::Normal, &layout, &launcher);
    view::launcher(&mut canvas, Theme::Normal, &layout, &launcher);
    assert_eq!(canvas.clip(), clip);
    assert!(untouched_outside(&canvas, clip));
}
