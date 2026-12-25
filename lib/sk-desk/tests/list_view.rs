//! What `desktop` draws for an assistant (docs/05 section 3.4, docs/13
//! sections 8.6 and 9.3): the list sheet and the access sheet, the note of
//! the top bar, and the launcher row of an Outside program.
//!
//! The API these tests ask for:
//!
//!   layout::LIST_ROWS = 12
//!   Layout::list_sheet(rows) -> ListSheet { rect, band, title, who, list, note, deny, allow, hint }
//!   ListSheet::row(index), ListSheet::tick(index) -> Option<Rect>
//!   view::Listed { name, pid, outside, access, rows, first, focus }
//!   view::list_sheet(canvas, theme, layout, &Listed)
//!   view::line_text(&Row) -> Buf<96>
//!   view::mark_text(&Mark) -> Buf<64>,  view::notice_text(grants) -> Buf<32>
//!   view::top_bar_with(canvas, theme, layout, launcher, bar, asking, note)
//!   view::trusted_bar_with(canvas, theme, layout, name, asking, debug, note)

use sk_desk::control::Mark;
use sk_desk::desk::Bar;
use sk_desk::keys::KeyEvent;
use sk_desk::launcher::{Act, Launcher};
use sk_desk::layout::{LIST_ROWS, Layout, ROW};
use sk_desk::prompt::{Focus as Button, Kind, ROWS_SHOWN, Row, Target};
use sk_desk::view::{self, Listed};
use sk_ui::font::{self, Size};
use sk_ui::tokens::{Theme, Token};
use sk_ui::{Canvas, PIXEL, Rect};
use stillkey_abi::action::{END, READ, SEE, START, TYPE};
use stillkey_abi::keys::{DOWN, ENTER, STATE_DOWN};
use stillkey_abi::launcher::{ASSIST_PROBE, ASSISTANT, FAULTER, IMPOSTER, NOTES, TICKER, WORKBENCH};

const ID_NOTES: u32 = 4;
const ID_TICKER: u32 = 6;
const ID_FAULTER: u32 = 7;
const ID_WORKBENCH: u32 = 36;
const ID_IMPOSTER: u32 = 37;
const ID_ASSISTANT: u32 = 38;
const ID_PROBE: u32 = 39;

const BENCH: u64 = 4;
const HELPER: u64 = 9;
/// A colour no token has: what a test's picture starts in.
const PINK: u32 = 0xFF_00_FF;
const THEMES: [Theme; 2] = [Theme::Normal, Theme::Contrast];
const SCREENS: [(u32, u32); 4] = [(1280, 800), (1024, 768), (1024, 720), (1920, 1080)];

fn picture(width: u32, height: u32) -> Vec<u8> {
    [0xFF, 0x00, 0xFF, 0].repeat((width * height) as usize)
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

/// The same for a heading.
fn heading_at(canvas: &Canvas, x: u32, y: u32, text: &str, ink: u32) -> bool {
    let size = Size::Heading;
    text.chars().enumerate().all(|(cell, ch)| {
        let left = x + cell as u32 * size.width();
        font::glyph(size, ch).iter().enumerate().all(|(row, bits)| {
            (0..size.width()).all(|column| {
                (canvas.at(left + column, y + row as u32) == Some(ink)) == (bits & (0x8000 >> column) != 0)
            })
        })
    })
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

fn app(action: u32, row: u32) -> Row {
    Row { action, target: Target::App(row), tick: true, grant: 0 }
}

fn file(path: &str) -> Row {
    Row::of(READ, path.as_bytes()).unwrap()
}

/// What the assistant asks for first in the walk: to start, see and type in Notes.
fn three() -> [Row; 3] {
    [app(START, NOTES), app(SEE, NOTES), app(TYPE, NOTES)]
}

/// The rows of the access sheet with one file: four for each of the three
/// apps that can be delegated, and the file.
fn thirteen() -> Vec<Row> {
    let mut rows = Vec::new();
    for target in [NOTES, TICKER, FAULTER] {
        for action in [START, SEE, TYPE, END] {
            rows.push(Row { tick: false, ..app(action, target) });
        }
    }
    rows.push(Row { grant: 12, ..file("/docs/welcome.txt") });
    rows
}

fn asked(rows: &[Row]) -> Listed<'_> {
    Listed { name: "Assistant", pid: HELPER, outside: true, access: false, rows, first: 0, focus: Button::Deny }
}

// ---- Where the list sheet is ---------------------------------------------------

#[test]
fn the_list_sheet_at_1280_by_800() {
    let layout = Layout::of(1280, 800).unwrap();
    assert_eq!((LIST_ROWS, LIST_ROWS as usize), (12, ROWS_SHOWN));
    let sheet = layout.list_sheet(3);
    assert_eq!(sheet.rect, Rect::new(320, 240, 640, 352), "in the middle of what is below the top bar");
    assert_eq!(sheet.band, Rect::new(320, 240, 640, 40));
    assert_eq!(sheet.title, Rect::new(336, 296, 608, 24));
    assert_eq!(sheet.who, Rect::new(336, 328, 608, 28));
    assert_eq!(sheet.list, Rect::new(328, 360, 624, 84));
    assert_eq!(sheet.note, Rect::new(336, 452, 608, 40));
    assert_eq!(sheet.deny, Rect::new(480, 508, 136, 32));
    assert_eq!(sheet.allow, Rect::new(664, 508, 136, 32));
    assert_eq!(sheet.hint, Rect::new(336, 552, 608, 28));
    assert_eq!(sheet.row(0), Some(Rect::new(328, 360, 624, 28)));
    assert_eq!(sheet.row(2), Some(Rect::new(328, 416, 624, 28)));
    assert_eq!((sheet.row(3), sheet.row(u32::MAX)), (None, None));
    // The box of a tick: 12 by 12, after the selection's bar, in the middle of its row.
    assert_eq!(sheet.tick(0), Some(Rect::new(340, 368, 12, 12)));
    assert_eq!(sheet.tick(2), Some(Rect::new(340, 424, 12, 12)));
    assert_eq!(sheet.tick(3), None);

    // The sheet of twelve rows, which is the access sheet's.
    let sheet = layout.list_sheet(12);
    assert_eq!(sheet.rect, Rect::new(320, 114, 640, 604));
    assert_eq!(sheet.list, Rect::new(328, 234, 624, 336));
    assert_eq!(sheet.row(11), Some(Rect::new(328, 542, 624, 28)));
    assert_eq!(sheet.row(12), None);
    assert_eq!(sheet.note, Rect::new(336, 578, 608, 40));
    assert_eq!(sheet.hint, Rect::new(336, 678, 608, 28));
}

#[test]
fn the_list_sheet_has_a_row_for_each_line_and_twelve_at_most() {
    let layout = Layout::of(1280, 800).unwrap();
    for rows in 1..=12 {
        let sheet = layout.list_sheet(rows);
        assert_eq!(sheet.list.h, rows * ROW, "{rows}");
        assert_eq!(sheet.rect.h, 268 + rows * ROW, "{rows}");
        assert!(sheet.row(rows - 1).is_some() && sheet.row(rows).is_none());
    }
    // A list without a row is drawn as one of one; more than twelve as twelve.
    assert_eq!(layout.list_sheet(0), layout.list_sheet(1));
    assert_eq!(layout.list_sheet(13), layout.list_sheet(12));
    assert_eq!(layout.list_sheet(u32::MAX), layout.list_sheet(12));
}

#[test]
fn nothing_of_the_list_sheet_overlaps_or_leaves_the_app_area() {
    for (width, height) in SCREENS {
        let layout = Layout::of(width, height).unwrap();
        for rows in 1..=12 {
            let what = format!("{width}x{height} rows={rows}");
            let sheet = layout.list_sheet(rows);
            let mut parts = vec![
                ("band", sheet.band),
                ("title", sheet.title),
                ("who", sheet.who),
                ("note", sheet.note),
                ("deny", sheet.deny.outset(3)),
                ("allow", sheet.allow.outset(3)),
                ("hint", sheet.hint),
            ];
            parts.extend((0..rows).map(|at| ("row", sheet.row(at).unwrap())));
            for (at, (name, rect)) in parts.iter().enumerate() {
                assert!(!rect.is_empty() && sheet.rect.contains(*rect), "{what}: {name} {rect:?}");
                for (other_name, other) in &parts[at + 1..] {
                    assert!(!rect.overlaps(*other), "{what}: {name} {rect:?} and {other_name} {other:?}");
                }
            }
            for at in 0..rows {
                let (row, tick) = (sheet.row(at).unwrap(), sheet.tick(at).unwrap());
                assert!(sheet.list.contains(row) && row.inset(4).contains(tick), "{what}: row {at}");
            }
            // It covers neither the top bar, which is the trust signal, nor the shelf.
            assert!(layout.app.contains(sheet.rect), "{what}: {:?} leaves {:?}", sheet.rect, layout.app);
            // In the middle, to a pixel.
            assert!((sheet.rect.x).abs_diff(width - sheet.rect.right()) <= 1, "{what}");
            // Neither button is nearer the middle or larger than the other.
            assert_eq!(width / 2 - sheet.deny.right(), sheet.allow.x - width / 2, "{what}");
            assert_eq!((sheet.deny.w, sheet.deny.h, sheet.deny.y), (sheet.allow.w, sheet.allow.h, sheet.allow.y));
        }
    }
}

// ---- What a row says -----------------------------------------------------------

#[test]
fn a_row_says_in_words_what_would_be_allowed() {
    let said = |row: Row| view::line_text(&row).as_str().to_string();
    assert_eq!(said(app(START, NOTES)), "Start Notes");
    assert_eq!(said(app(SEE, NOTES)), "See Notes");
    assert_eq!(said(app(TYPE, NOTES)), "Type in Notes");
    assert_eq!(said(app(END, TICKER)), "End Ticker");
    assert_eq!(said(file("/docs/welcome.txt")), "Read /docs/welcome.txt");
    // The longest path is whole, and fits the row beside its tick: 72 cells.
    let longest = format!("/{}", "a".repeat(64));
    let text = view::line_text(&file(&longest));
    assert!(!text.cut() && text.as_str() == format!("Read {longest}"));
    assert!(text.as_str().len() <= 72);
}

// ---- The list sheet --------------------------------------------------------------

#[test]
fn the_list_sheet_says_who_asks_for_which_things_and_that_they_may_leave_the_machine() {
    let layout = Layout::of(1280, 800).unwrap();
    let sheet = layout.list_sheet(3);
    let theme = Theme::Normal;
    let rgb = |token| theme.rgb(token);
    let (text, text2, void, amber) = (rgb(Token::Text), rgb(Token::Text2), rgb(Token::Void), rgb(Token::Amber));
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
    let rows = three();
    view::list_sheet(&mut canvas, theme, &layout, &asked(&rows));
    assert!(untouched_outside(&canvas, sheet.rect));
    assert_eq!(count_in(&canvas, sheet.rect, PINK), 0);

    // The band of every sheet: the key, the words, the Workbench's key.
    for (x, y) in [(320, 240), (959, 240), (320, 279), (959, 279)] {
        assert_eq!(canvas.at(x, y), Some(rgb(Token::Cyan)));
    }
    assert!(count_in(&canvas, Rect::new(336, 248, 12, 24), void) > 12, "the key");
    assert!(heading_at(&canvas, 360, 248, "Stillkey asks", void));
    assert!(text_at(&canvas, 840, 252, "F12 Workbench", void));
    assert!(heading_at(&canvas, 336, 296, "Assistant asks for 3 things", text));

    // Who asks: the line of the file sheet, and the word that says it is Outside.
    assert!(text_at(&canvas, 336, 334, "App", text2));
    assert!(text_at(&canvas, 416, 334, "Assistant", text));
    assert!(text_at(&canvas, 552, 334, "PID 9 \u{b7} untrusted app", text2));
    assert!(text_at(&canvas, 736, 334, "Outside", amber));

    // The rows: a tick that is set, and the words four cells in.
    for (at, words) in ["Start Notes", "See Notes", "Type in Notes"].iter().enumerate() {
        let y = 360 + 28 * at as u32;
        assert!(text_at(&canvas, 360, y + 6, words, text), "row {at}");
        assert_eq!(count_in(&canvas, sheet.tick(at as u32).unwrap(), text), 80, "row {at}: the box and its mark");
    }

    // Under the list, in amber, in lines of 20 rows.
    assert!(text_at(&canvas, 336, 454, "What Assistant can read or see it may send to the model outside this", amber));
    assert!(text_at(&canvas, 336, 474, "machine.", amber));
    assert!(glyph_at(&canvas, 336 + 8 * 8, 474, ' ', amber), "the second line ends");
    assert_eq!(count_in(&canvas, Rect::new(sheet.rect.x, 492, 640, 12), amber), 0, "there is no third line");

    assert!(text_at(&canvas, 532, 516, "Deny", text));
    assert!(text_at(&canvas, 684, 516, "Allow ticked", text));
    let keys = "Tab list/buttons   Up/Down row   Space tick   Enter confirm   Esc deny";
    assert!(text_at(&canvas, 336, 558, keys, rgb(Token::Muted)));
}

#[test]
fn one_thing_is_one_thing() {
    let layout = Layout::of(1280, 800).unwrap();
    let text = Theme::Normal.rgb(Token::Text);
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
    let rows = [file("/docs/inject.txt")];
    view::list_sheet(&mut canvas, Theme::Normal, &layout, &asked(&rows));
    let sheet = layout.list_sheet(1);
    assert!(untouched_outside(&canvas, sheet.rect));
    assert!(heading_at(&canvas, 336, sheet.title.y, "Assistant asks for 1 thing", text));
    assert!(text_at(&canvas, 360, sheet.list.y + 6, "Read /docs/inject.txt", text));
}

#[test]
fn a_tick_that_was_removed_is_an_empty_box() {
    let layout = Layout::of(1280, 800).unwrap();
    let sheet = layout.list_sheet(3);
    for theme in THEMES {
        let text = theme.rgb(Token::Text);
        let mut rows = three();
        rows[1].tick = false;
        let mut bytes = picture(1280, 800);
        let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
        view::list_sheet(&mut canvas, theme, &layout, &asked(&rows));
        let marks: Vec<usize> = (0..3).map(|at| count_in(&canvas, sheet.tick(at).unwrap(), text)).collect();
        // The outline of the box is 44 pixels; the mark in it 36 more.
        assert_eq!(marks, [80, 44, 80], "{theme:?}");
        // The state is in the box alone: the words of the row are as they were.
        assert!(text_at(&canvas, 360, 394, "See Notes", text), "{theme:?}");
    }
}

#[test]
fn the_focus_is_on_one_button_or_on_one_row() {
    let layout = Layout::of(1280, 800).unwrap();
    let sheet = layout.list_sheet(3);
    let rows = three();
    let below = Rect::new(sheet.rect.x, sheet.band.bottom(), sheet.rect.w, sheet.rect.h - sheet.band.h);
    for theme in THEMES {
        let cyan = theme.rgb(Token::Cyan);
        let drawn = |focus: Button| {
            let mut bytes = picture(1280, 800);
            let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
            view::list_sheet(&mut canvas, theme, &layout, &Listed { focus, ..asked(&rows) });
            let buttons = [sheet.deny, sheet.allow].map(|button| count_in(&canvas, button.outset(3), cyan));
            let list = [0, 1, 2].map(|at| count_in(&canvas, sheet.row(at).unwrap(), cyan));
            (buttons, list, count_in(&canvas, below, cyan))
        };
        // A button: the mark of the file sheet, and no cyan in the list.
        let (buttons, list, all) = drawn(Button::Deny);
        assert!(buttons[0] > 0 && buttons[1] == 0 && list == [0, 0, 0], "{theme:?}");
        assert_eq!(all, buttons[0]);
        let (buttons, list, all) = drawn(Button::Allow);
        assert!(buttons[0] == 0 && buttons[1] > 0 && list == [0, 0, 0], "{theme:?}");
        assert_eq!(all, buttons[1]);
        // A row: the selection's bar at its left edge, and no mark on a button.
        for at in 0..3 {
            let (buttons, list, all) = drawn(Button::List(at));
            assert_eq!(buttons, [0, 0], "{theme:?} row {at}");
            for (row, &count) in list.iter().enumerate() {
                assert_eq!(count > 0, row == at, "{theme:?} row {at}: row {row} has {count}");
            }
            assert_eq!(all, list[at]);
        }
    }
    // The bar of the selection is the first four columns of the row.
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
    view::list_sheet(&mut canvas, Theme::Normal, &layout, &Listed { focus: Button::List(1), ..asked(&rows) });
    let row = sheet.row(1).unwrap();
    assert_eq!(count_in(&canvas, Rect::new(row.x, row.y, 4, row.h), Theme::Normal.rgb(Token::Cyan)), 4 * 28);
    // The words and the tick of the selected row are still read.
    assert!(text_at(&canvas, 360, 394, "See Notes", Theme::Normal.rgb(Token::Text)));
    assert_eq!(count_in(&canvas, sheet.tick(1).unwrap(), Theme::Normal.rgb(Token::Text)), 80);
}

#[test]
fn a_list_from_a_program_that_is_not_outside_has_no_outside_word_and_no_amber_line() {
    let layout = Layout::of(1280, 800).unwrap();
    let sheet = layout.list_sheet(3);
    let theme = Theme::Normal;
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
    let rows = three();
    view::list_sheet(&mut canvas, theme, &layout, &Listed { name: "Notes", outside: false, ..asked(&rows) });
    assert_eq!(count_in(&canvas, sheet.rect, theme.rgb(Token::Amber)), 0);
    assert!(heading_at(&canvas, 336, 296, "Notes asks for 3 things", theme.rgb(Token::Text)));
    assert!(text_at(&canvas, 552, 334, "PID 9 \u{b7} untrusted app", theme.rgb(Token::Text2)));
}

// ---- The access sheet -------------------------------------------------------------

#[test]
fn the_access_sheet_shows_twelve_rows_from_the_first_and_says_which() {
    let layout = Layout::of(1280, 800).unwrap();
    let sheet = layout.list_sheet(12);
    let theme = Theme::Normal;
    let (text, text2) = (theme.rgb(Token::Text), theme.rgb(Token::Text2));
    let mut rows = thirteen();
    rows[2].tick = true;
    rows[12].tick = true;
    let listed = Listed { access: true, ..asked(&rows) };
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
    view::list_sheet(&mut canvas, theme, &layout, &listed);
    assert!(untouched_outside(&canvas, sheet.rect));
    assert_eq!(count_in(&canvas, sheet.rect, PINK), 0);
    assert!(heading_at(&canvas, 336, 170, "What Assistant may do", text));
    // Which rows of how many, at the end of the title's line.
    assert!(text_at(&canvas, 864, 174, "1-12 of 13", text2));
    let words = ["Start Notes", "See Notes", "Type in Notes", "End Notes", "Start Ticker"];
    for (at, words) in words.iter().enumerate() {
        assert!(text_at(&canvas, 360, 240 + 28 * at as u32, words, text), "row {at}");
    }
    assert!(text_at(&canvas, 360, 240 + 28 * 11, "End Faulter", text));
    let marks: Vec<usize> = (0..12).map(|at| count_in(&canvas, sheet.tick(at).unwrap(), text)).collect();
    assert_eq!(marks, [44, 44, 80, 44, 44, 44, 44, 44, 44, 44, 44, 44]);
    // The person decides for themself here: other words on the buttons.
    assert!(text_at(&canvas, 524, 642, "Cancel", text));
    assert!(text_at(&canvas, 712, 642, "Apply", text));

    // One row on: the file is the last row, and the first app's Start is gone.
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
    view::list_sheet(&mut canvas, theme, &layout, &Listed { first: 1, focus: Button::List(12), ..listed });
    assert!(text_at(&canvas, 864, 174, "2-13 of 13", text2));
    assert!(text_at(&canvas, 360, 240, "See Notes", text));
    assert!(text_at(&canvas, 360, 240 + 28 * 11, "Read /docs/welcome.txt", text));
    let marks: Vec<usize> = (0..12).map(|at| count_in(&canvas, sheet.tick(at).unwrap(), text)).collect();
    assert_eq!(marks, [44, 80, 44, 44, 44, 44, 44, 44, 44, 44, 44, 80]);
    // The focus is on the row the screen has it on: the twelfth.
    let cyan = theme.rgb(Token::Cyan);
    let lit: Vec<bool> = (0..12).map(|at| count_in(&canvas, sheet.row(at).unwrap(), cyan) > 0).collect();
    assert_eq!(lit.iter().position(|&on| on), Some(11));
    assert_eq!(lit.iter().filter(|&&on| on).count(), 1);
}

#[test]
fn a_list_that_fits_says_no_range_and_a_focus_that_is_off_the_screen_marks_no_row() {
    let layout = Layout::of(1280, 800).unwrap();
    let theme = Theme::Normal;
    let rows = thirteen();
    let twelve = &rows[..12];
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
    view::list_sheet(&mut canvas, theme, &layout, &Listed { access: true, ..asked(twelve) });
    let sheet = layout.list_sheet(12);
    let title_end = Rect::new(sheet.title.right() - 120, sheet.title.y, 120, sheet.title.h);
    assert_eq!(count_in(&canvas, title_end, theme.rgb(Token::Text2)), 0);

    // A first row and a focus that the list does not have: nothing panics.
    for (first, focus) in [(5, Button::List(0)), (40, Button::List(99)), (usize::MAX, Button::List(usize::MAX))] {
        let mut bytes = picture(1280, 800);
        let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
        view::list_sheet(&mut canvas, theme, &layout, &Listed { access: true, first, focus, ..asked(&rows) });
        assert!(untouched_outside(&canvas, sheet.rect));
        let cyan = theme.rgb(Token::Cyan);
        let below = Rect::new(sheet.rect.x, sheet.band.bottom(), sheet.rect.w, sheet.rect.h - sheet.band.h);
        assert_eq!(count_in(&canvas, below, cyan), 0, "first={first}");
    }
}

#[test]
fn the_list_sheet_draws_only_in_its_rectangle_on_every_screen() {
    let rows = thirteen();
    for theme in THEMES {
        for (width, height) in SCREENS {
            for count in [1, 3, 8, 13] {
                let layout = Layout::of(width, height).unwrap();
                let mut bytes = picture(width, height);
                let mut canvas = Canvas::new(&mut bytes, width, height).unwrap();
                view::list_sheet(&mut canvas, theme, &layout, &asked(&rows[..count]));
                let rect = layout.list_sheet(count as u32).rect;
                assert!(untouched_outside(&canvas, rect), "{theme:?} {width} {count}");
                assert_eq!(count_in(&canvas, rect, PINK), 0, "{theme:?} {width} {count}");
            }
        }
        // Screens the desktop is not drawn on: nothing panics.
        for (width, height) in [(1, 73), (40, 100), (640, 480), (300, 2000)] {
            let layout = Layout::of(width, height).unwrap();
            let mut bytes = picture(width, height);
            let mut canvas = Canvas::new(&mut bytes, width, height).unwrap();
            view::list_sheet(&mut canvas, theme, &layout, &asked(&rows));
            view::trusted_bar_with(&mut canvas, theme, &layout, "Assistant", 3, true, "Assistant controls Notes");
        }
    }
    // A clip is kept.
    let layout = Layout::of(1280, 800).unwrap();
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
    let clip = Rect::new(600, 0, 100, 800);
    canvas.set_clip(clip);
    view::list_sheet(&mut canvas, Theme::Normal, &layout, &asked(&rows));
    assert_eq!(canvas.clip(), clip);
    assert!(untouched_outside(&canvas, clip));
}

// ---- The top bar's note --------------------------------------------------------------

fn mark(rows: &[u32], more: usize) -> Mark {
    let mut shown = [0; 2];
    shown[..rows.len()].copy_from_slice(rows);
    Mark { rows: shown, shown: rows.len(), more }
}

#[test]
fn the_mark_names_at_most_two_apps_and_counts_the_rest() {
    let said = |mark: Mark| view::mark_text(&mark).as_str().to_string();
    assert_eq!(said(mark(&[], 0)), "");
    assert_eq!(said(mark(&[NOTES], 0)), "Assistant controls Notes");
    assert_eq!(said(mark(&[TICKER, NOTES], 0)), "Assistant controls Ticker, Notes");
    assert_eq!(said(mark(&[TICKER, NOTES], 3)), "Assistant controls Ticker, Notes +3");
    // A row the registry does not have is an app without a name.
    assert_eq!(said(mark(&[99], 0)), "Assistant controls App");
    let longest = view::mark_text(&mark(&[FAULTER, ASSISTANT], 14));
    assert!(!longest.cut());
}

#[test]
fn hands_off_says_how_many_grants_ended() {
    let said = |grants| view::notice_text(grants).as_str().to_string();
    assert_eq!(said(3), "Hands off: 3 grants ended");
    assert_eq!(said(1), "Hands off: 1 grant ended");
    assert_eq!(said(0), "Hands off: 0 grants ended");
    assert!(!view::notice_text(u32::MAX).cut());
}

/// The launcher of a desktop boot of stage 4b: the Workbench runs.
fn first() -> Launcher {
    let mut launcher = Launcher::new();
    for (id, row) in [
        (ID_NOTES, NOTES),
        (ID_TICKER, TICKER),
        (ID_FAULTER, FAULTER),
        (ID_WORKBENCH, WORKBENCH),
        (ID_IMPOSTER, IMPOSTER),
        (ID_ASSISTANT, ASSISTANT),
        (ID_PROBE, ASSIST_PROBE),
    ] {
        assert!(launcher.entry(id, row));
    }
    assert!(launcher.client(BENCH, ID_WORKBENCH, false));
    launcher
}

fn press(launcher: &mut Launcher, key: u32) -> Act {
    launcher.key(KeyEvent { key, mods: 0, state: STATE_DOWN })
}

const QUIET: Bar = Bar { grants: 0, crashes: 0, debug: false, up_s: 65 };
const DEBUG: Bar = Bar { grants: 3, crashes: 0, debug: true, up_s: 65 };

#[test]
fn the_top_bar_has_its_note_in_amber_where_the_debug_marker_stands_or_after_it() {
    let layout = Layout::of(1280, 800).unwrap();
    let theme = Theme::Normal;
    let (amber, muted) = (theme.rgb(Token::Amber), theme.rgb(Token::Muted));
    let note = "Assistant controls Notes";

    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
    view::top_bar_with(&mut canvas, theme, &layout, &first(), &QUIET, 0, note);
    assert!(text_at(&canvas, 224, 8, note, amber));
    // The rest of the bar is where it was.
    assert!(text_at(&canvas, 1160, 8, "F12 Workbench", muted));
    assert!(untouched_outside(&canvas, layout.top_bar));

    // In debug mode the marker keeps its place, which the screenshots are
    // sampled at, and the note comes three cells after it.
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
    view::top_bar_with(&mut canvas, theme, &layout, &first(), &DEBUG, 0, note);
    assert!(text_at(&canvas, 224, 8, "Debug: registers", amber));
    assert!(text_at(&canvas, 376, 8, note, amber));
    assert_eq!(count_in(&canvas, Rect::new(352, 0, 24, 32), amber), 0);
}

#[test]
fn a_top_bar_without_a_note_is_the_top_bar_of_stage_4a() {
    for theme in THEMES {
        for bar in [QUIET, DEBUG] {
            let layout = Layout::of(1280, 800).unwrap();
            let mut plain = picture(1280, 800);
            view::top_bar(&mut Canvas::new(&mut plain, 1280, 800).unwrap(), theme, &layout, &first(), &bar, 2);
            let mut noted = picture(1280, 800);
            view::top_bar_with(&mut Canvas::new(&mut noted, 1280, 800).unwrap(), theme, &layout, &first(), &bar, 2, "");
            assert!(plain == noted, "{theme:?} debug={}", bar.debug);

            let mut plain = picture(1280, 800);
            view::trusted_bar(&mut Canvas::new(&mut plain, 1280, 800).unwrap(), theme, &layout, "Notes", 2, bar.debug);
            let mut noted = picture(1280, 800);
            let mut canvas = Canvas::new(&mut noted, 1280, 800).unwrap();
            view::trusted_bar_with(&mut canvas, theme, &layout, "Notes", 2, bar.debug, "");
            assert!(plain == noted, "{theme:?} debug={}", bar.debug);
        }
    }
}

#[test]
fn the_note_is_whole_on_the_narrowest_bar_and_the_counts_give_way_to_it() {
    let layout = Layout::of(1024, 768).unwrap();
    let theme = Theme::Normal;
    let amber = theme.rgb(Token::Amber);
    let note = view::mark_text(&mark(&[TICKER, NOTES], 3));
    let note = note.as_str();
    assert_eq!(note.len(), 35);
    let mut bytes = picture(1024, 768);
    let mut canvas = Canvas::new(&mut bytes, 1024, 768).unwrap();
    view::top_bar_with(&mut canvas, theme, &layout, &first(), &DEBUG, 12, note);
    assert!(text_at(&canvas, 376, 8, note, amber));
    // From its first cell to three cells after its last, nothing else is drawn.
    let kept = Rect::new(376, 0, 35 * 8 + 24, 32);
    for token in [Token::Text, Token::Text2, Token::Muted, Token::Red] {
        assert_eq!(count_in(&canvas, kept, theme.rgb(token)), 0, "{token:?}");
    }
    assert!(untouched_outside(&canvas, layout.top_bar));
    assert_eq!(count_in(&canvas, layout.top_bar, PINK), 0);
}

#[test]
fn a_count_that_gives_way_to_the_note_is_left_out_whole() {
    let layout = Layout::of(1024, 768).unwrap();
    let theme = Theme::Normal;
    let note = view::mark_text(&mark(&[TICKER, NOTES], 3));
    let mut bytes = picture(1024, 768);
    let mut canvas = Canvas::new(&mut bytes, 1024, 768).unwrap();
    view::top_bar_with(&mut canvas, theme, &layout, &first(), &DEBUG, 12, note.as_str());
    // The note ends at 656, and what the bar counts may begin three cells after it, at 680. The time,
    // the requests and the crashes fit between there and the right edge. The grants do not: no part of
    // their words is drawn, where a bar that only cut at 680 would show the end of them.
    let text2 = theme.rgb(Token::Text2);
    assert!(text_at(&canvas, 944, 8, "up 01:05", text2));
    assert!(text_at(&canvas, 848, 8, "12 asking", theme.rgb(Token::Amber)));
    assert!(text_at(&canvas, 752, 8, "0 crashes", text2));
    let free = Rect::new(680, 0, 72, 32);
    for token in [Token::Text, Token::Text2, Token::Muted, Token::Red, Token::Amber] {
        assert_eq!(count_in(&canvas, free, theme.rgb(token)), 0, "{token:?}");
    }
}

#[test]
fn the_trusted_band_carries_the_note_on_a_ground_of_its_own() {
    let layout = Layout::of(1280, 800).unwrap();
    let note = "Assistant controls Notes";
    for theme in THEMES {
        let rgb = |token| theme.rgb(token);
        let (amber, base, cyan, void) = (rgb(Token::Amber), rgb(Token::Base), rgb(Token::Cyan), rgb(Token::Void));
        let mut bytes = picture(1280, 800);
        let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
        view::trusted_bar_with(&mut canvas, theme, &layout, "Assistant", 1, false, note);
        // The band's words end at 232; the note stands a cell after them.
        assert!(text_at(&canvas, 32, 8, "Stillkey asks \u{b7} Assistant", void), "{theme:?}");
        assert!(text_at(&canvas, 240, 8, note, amber), "{theme:?}");
        // Amber on the band is not read: the note has a ground of `base`,
        // half a cell wider than its text on each side, on the text's rows.
        let ground = Rect::new(236, 8, 24 * 8 + 8, 16);
        assert_eq!(count_in(&canvas, ground, base) + count_in(&canvas, ground, amber), (200 * 16) as usize);
        assert_eq!(count_in(&canvas, Rect::new(232, 0, 208, 8), cyan), 208 * 8, "the band goes on above it");
        assert_eq!(count_in(&canvas, Rect::new(232, 24, 208, 8), cyan), 208 * 8, "and below it");
        assert_eq!(canvas.at(235, 12), Some(cyan));
        assert_eq!(canvas.at(436, 12), Some(cyan));
        // What the band counts is at its end, as without a note.
        assert!(text_at(&canvas, 1160, 8, "F12 Workbench", void), "{theme:?}");
        assert!(text_at(&canvas, 1072, 8, "1 asking", void), "{theme:?}");
        assert!(untouched_outside(&canvas, layout.top_bar));

        // With the debug marker: the marker first, then the note.
        let mut bytes = picture(1280, 800);
        let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
        view::trusted_bar_with(&mut canvas, theme, &layout, "Assistant", 1, true, note);
        assert!(text_at(&canvas, 240, 8, "Debug: registers", amber), "{theme:?}");
        assert!(text_at(&canvas, 380, 8, note, amber), "{theme:?}");
        assert_eq!(canvas.at(374, 12), Some(cyan), "the two grounds are apart");
    }
}

// ---- The strip of a list -------------------------------------------------------------

#[test]
fn the_strip_of_a_list_names_no_path_and_says_what_became_of_the_list() {
    let said = |kind| view::strip_text(kind, "Assistant", "").as_str().to_string();
    assert_eq!(said(Kind::Allowed), "Assistant was given what you allowed \u{b7} F12 to manage");
    assert_eq!(said(Kind::Denied), "Assistant was given nothing");
    assert_eq!(said(Kind::NoFile), "What Assistant asked for does not exist; nothing was shared");
    assert_eq!(said(Kind::NotAll), "Assistant was not given all that you allowed \u{b7} F12 to see");
    // The strips that never had a path keep their words.
    assert_eq!(said(Kind::Failed), "Assistant could not get a window");
    assert_eq!(said(Kind::StartFailed), "Assistant could not be started");
    assert_eq!(Kind::NotAll.word(), "failed");
}

// ---- The launcher row of an Outside program ----------------------------------------

#[test]
fn the_row_of_an_outside_program_says_so_in_amber_beside_what_it_reaches() {
    let layout = Layout::of(1280, 800).unwrap();
    let theme = Theme::Normal;
    let (text, text2, amber) = (theme.rgb(Token::Text), theme.rgb(Token::Text2), theme.rgb(Token::Amber));
    let panel = layout.launcher();
    // The Assistant is the fifth row; its text is 6 rows below the row's top
    // and ends 16 pixels before the row does.
    let row = panel.row(4).unwrap();
    let (y, end) = (row.y + 6, row.right() - 16);
    assert_eq!((y, end), (396, 936));

    let mut launcher = first();
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
    view::launcher(&mut canvas, theme, &layout, &launcher);
    assert!(text_at(&canvas, 344, y, "Assistant", text));
    assert!(text_at(&canvas, end - 7 * 8, y, "Outside", amber));
    assert!(text_at(&canvas, end - 19 * 8, y, "No access \u{b7} ", text2));
    // No other row has the word, and none has amber.
    for other in 0..4 {
        assert_eq!(count_in(&canvas, panel.row(other).unwrap(), amber), 0, "row {other}");
    }
    assert!(text_at(&canvas, end - 9 * 8, panel.row(0).unwrap().y + 6, "No access", text2));

    // It runs and holds grants: every one of them is counted, whatever it is over.
    for _ in 0..4 {
        press(&mut launcher, DOWN);
    }
    assert_eq!(press(&mut launcher, ENTER), Act::Start(ID_ASSISTANT));
    assert!(launcher.client(HELPER, ID_ASSISTANT, false));
    launcher.show_launcher();
    for (grants, words) in [(3, "3 grants \u{b7} "), (1, "1 grant \u{b7} "), (12, "12 grants \u{b7} ")] {
        launcher.set_files(HELPER, grants);
        let mut bytes = picture(1280, 800);
        let mut canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
        view::launcher(&mut canvas, theme, &layout, &launcher);
        assert!(text_at(&canvas, end - 7 * 8, y, "Outside", amber), "{grants}");
        assert!(text_at(&canvas, end - (7 + words.chars().count() as u32) * 8, y, words, text), "{grants}");
    }
}
