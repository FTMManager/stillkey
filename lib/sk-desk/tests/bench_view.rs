//! What the Workbench draws (docs/05 section 3.2).

use sk_desk::bench::Bench;
use sk_desk::bench_view::{self, lasted, since, size};
use sk_desk::keys::KeyEvent;
use sk_desk::layout::{BUTTON_ROWS, BUTTON_WIDTH, Layout, ROW};
use sk_ui::font::{self, Size};
use sk_ui::tokens::{Theme, Token};
use sk_ui::{Canvas, Rect};
use stillkey_abi::diag::{
    AUDIT_DENIED, AUDIT_GRANTED, AuditRecord, CLASS_APP, CLASS_SYSTEM, CRASH_HAS_REGISTERS, CrashRecord, GRANT_ACTIVE,
    GRANT_RELEASED, GRANT_REVOKED, GrantRecord, ProcessRecord, REGISTERS_SIZE, STATE_ALIVE, STATE_CRASHED, Totals,
    WAIT_INPUT,
};
use stillkey_abi::keys::{DOWN, RIGHT, STATE_DOWN, TAB};

const INIT: u64 = 1;
const PERMD: u64 = 2;
const NOTES: u64 = 5;
const FAULTER: u64 = 6;

const THEMES: [Theme; 2] = [Theme::Normal, Theme::Contrast];
const SCREENS: [(u32, u32); 3] = [(1280, 800), (1024, 768), (1920, 1080)];
/// A colour no token has: what a test's picture starts in.
const PINK: u32 = 0xFF_00_FF;

fn picture(width: u32, height: u32) -> Vec<u8> {
    [0xFF, 0x00, 0xFF, 0].repeat((width * height) as usize)
}

fn field<const N: usize>(text: &str) -> [u8; N] {
    let mut bytes = [0u8; N];
    bytes[..text.len()].copy_from_slice(text.as_bytes());
    bytes
}

fn process(pid: u64, name: &str, class: u32, state: u32) -> ProcessRecord {
    ProcessRecord {
        pid,
        parent: 1,
        class,
        state,
        threads: 1,
        start_ms: 6000,
        image_pages: 24,
        heap_pages: 63,
        stack_pages: 16,
        table_pages: 5,
        shared_pages: 916,
        wait_reason: WAIT_INPUT,
        name: field(name),
        ..ProcessRecord::default()
    }
}

fn grant(id: u64, pid: u64, state: u32, revoked_ms: u64, path: &str) -> GrantRecord {
    GrantRecord {
        id,
        grantee_pid: pid,
        creator_pid: PERMD,
        created_ms: 131_000,
        ended_ms: if state == GRANT_ACTIVE { 0 } else { 240_000 },
        revoked_ms,
        state,
        rights: 1,
        actor: stillkey_abi::actor::PROMPT,
        handles: 1,
        uses: 0,
        action: 1,
        target: 0,
        label: field(&format!("read {path}")),
    }
}

/// What the Workbench is told in one look.
#[derive(Clone, Default)]
struct World {
    processes: Vec<ProcessRecord>,
    grants: Vec<GrantRecord>,
    held: Vec<u64>,
    waiting: Vec<(u64, u64, &'static str)>,
    crashes: Vec<CrashRecord>,
}

impl World {
    /// Two services, Notes with a grant, and Faulter, which crashed.
    fn walk() -> World {
        World {
            processes: vec![
                process(INIT, "init", CLASS_SYSTEM, STATE_ALIVE),
                process(PERMD, "permd", CLASS_SYSTEM, STATE_ALIVE),
                process(NOTES, "notes", CLASS_APP, STATE_ALIVE),
                process(FAULTER, "faulter", CLASS_APP, STATE_CRASHED),
            ],
            grants: vec![grant(1, NOTES, GRANT_ACTIVE, 0, "/docs/welcome.txt")],
            held: vec![1],
            waiting: vec![],
            crashes: vec![CrashRecord {
                seq: 1,
                time_ms: 182_000,
                pid: FAULTER,
                rip: 0x40_1234,
                addr: 0,
                image_offset: 0x1234,
                error: 6,
                vector: 14,
                flags: CRASH_HAS_REGISTERS,
                name: field("faulter"),
                ..CrashRecord::default()
            }],
        }
    }

    fn show(&self, bench: &mut Bench) {
        bench.begin(194_000);
        self.processes.iter().for_each(|record| bench.process(record));
        bench.listed();
        self.grants.iter().for_each(|record| bench.grant(record));
        self.held.iter().for_each(|&id| bench.held(id));
        self.waiting.iter().for_each(|&(id, pid, path)| bench.waiting(id, pid, path.as_bytes()));
        self.crashes.iter().for_each(|record| bench.crash(record));
        let alive = self.processes.iter().filter(|record| record.state == STATE_ALIVE).count() as u32;
        bench.totals(&Totals {
            uptime_ms: 194_000,
            total_pages: 65_536,
            free_pages: 60_570,
            processes: alive,
            crashes: self.crashes.len() as u32,
            ..Totals::default()
        });
        bench.end();
    }

    fn opened(&self, pid: u64, debug: bool) -> Bench {
        let mut bench = Bench::new(debug);
        bench.front(pid);
        self.show(&mut bench);
        bench
    }
}

fn press(bench: &mut Bench, key: u32) {
    bench.key(KeyEvent { key, mods: 0, state: STATE_DOWN });
}

/// The picture of the Workbench on a screen of 1280 by 800 in `theme`.
fn drawn(bench: &Bench, theme: Theme, registers: Option<&[u8; REGISTERS_SIZE]>) -> (Vec<u8>, Layout) {
    let layout = Layout::of(1280, 800).expect("a layout");
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).expect("a canvas");
    bench_view::draw(&mut canvas, theme, &layout, bench, registers);
    (bytes, layout)
}

/// Whether the cell at `x`, `y` holds the glyph of `ch` in the colour `ink`
/// and no other pixel of that colour.
fn glyph_at(canvas: &Canvas, x: u32, y: u32, ch: char, ink: u32) -> bool {
    font::glyph(Size::Body, ch).iter().enumerate().all(|(row, bits)| {
        (0..8).all(|column| (canvas.at(x + column, y + row as u32) == Some(ink)) == (bits & (0x8000 >> column) != 0))
    })
}

fn text_at(canvas: &Canvas, x: u32, y: u32, text: &str, ink: u32) -> bool {
    text.chars().enumerate().all(|(cell, ch)| glyph_at(canvas, x + cell as u32 * 8, y, ch, ink))
}

/// Where in `rect` `text` stands in the colour `ink`, if it does.
fn find(canvas: &Canvas, rect: Rect, text: &str, ink: u32) -> Option<(u32, u32)> {
    let width = text.chars().count() as u32 * 8;
    let places = (rect.y..rect.bottom().saturating_sub(15))
        .flat_map(|y| (rect.x..rect.right().saturating_sub(width - 1)).map(move |x| (x, y)));
    places.into_iter().find(|&(x, y)| text_at(canvas, x, y, text, ink))
}

fn count_in(canvas: &Canvas, rect: Rect, rgb: u32) -> usize {
    let pixels = (rect.y..rect.bottom()).flat_map(|y| (rect.x..rect.right()).map(move |x| (x, y)));
    pixels.filter(|&(x, y)| canvas.at(x, y) == Some(rgb)).count()
}

fn has(bytes: &mut [u8], rect: Rect, text: &str, ink: u32) -> bool {
    let canvas = Canvas::new(bytes, 1280, 800).expect("a canvas");
    find(&canvas, rect, text, ink).is_some()
}

#[test]
fn sizes_and_times_are_said_as_the_design_says_them() {
    assert_eq!(size(0).as_str(), "0 KiB");
    assert_eq!(size(96).as_str(), "96 KiB");
    assert_eq!(size(1023).as_str(), "1023 KiB");
    assert_eq!(size(1024).as_str(), "1.0 MiB");
    assert_eq!(size(15_974).as_str(), "15.5 MiB");
    assert_eq!(size(262_144).as_str(), "256 MiB");
    assert_eq!(size(4 * 1024 * 1024).as_str(), "4.0 GiB");
    assert_eq!(since(0).as_str(), "+00:00");
    assert_eq!(since(131_999).as_str(), "+02:11");
    assert_eq!(since(3_734_000).as_str(), "+1:02:14");
    assert_eq!(lasted(14_999).as_str(), "14 s");
    assert_eq!(lasted(134_000).as_str(), "2 min 14 s");
    assert_eq!(lasted(3_734_000).as_str(), "1 h 2 min");
}

#[test]
fn a_process_that_runs_says_for_how_long_and_one_that_is_gone_when_it_started() {
    let theme = Theme::Normal;
    let world = World::walk();
    let text = theme.rgb(Token::Text);
    let (mut bytes, layout) = drawn(&world.opened(NOTES, false), theme, None);
    let detail = layout.bench().detail;
    assert!(has(&mut bytes, detail, "Waiting for a key", text));
    assert!(has(&mut bytes, detail, "3 min 8 s \u{b7} 1 thread", text));
    assert!(has(&mut bytes, detail, "4.0 MiB", text));
    let (mut bytes, _) = drawn(&world.opened(FAULTER, false), theme, None);
    assert!(has(&mut bytes, detail, "+00:06", text));
    assert!(!has(&mut bytes, detail, "thread", text));
    assert!(!has(&mut bytes, detail, "MiB", text));
}

#[test]
fn every_part_fills_its_rectangle_on_every_screen() {
    let world = World::walk();
    let mut sheet = world.opened(FAULTER, true);
    press(&mut sheet, 'c' as u32);
    let mut question = world.opened(NOTES, false);
    press(&mut question, 'r' as u32);
    let registers = [0x5A; REGISTERS_SIZE];
    let benches = [Bench::new(false), world.opened(NOTES, false), sheet, question];
    for (width, height) in SCREENS {
        let layout = Layout::of(width, height).expect("a layout");
        for theme in THEMES {
            for bench in &benches {
                let mut bytes = picture(width, height);
                let mut canvas = Canvas::new(&mut bytes, width, height).expect("a canvas");
                bench_view::draw(&mut canvas, theme, &layout, bench, Some(&registers));
                assert_eq!(count_in(&canvas, layout.screen, PINK), 0, "{width}x{height} {theme:?}");
            }
        }
    }
}

#[test]
fn nothing_is_drawn_outside_the_clip() {
    let bench = World::walk().opened(NOTES, false);
    let layout = Layout::of(1280, 800).expect("a layout");
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).expect("a canvas");
    let clip = Rect::new(600, 100, 300, 200);
    canvas.set_clip(clip);
    bench_view::draw(&mut canvas, Theme::Normal, &layout, &bench, None);
    canvas.reset_clip();
    assert_eq!(count_in(&canvas, clip, PINK), 0);
    assert_eq!(count_in(&canvas, layout.screen, PINK), (1280 * 800 - 300 * 200) as usize);
}

#[test]
fn the_selected_row_has_the_bar_and_no_other_row_has() {
    let world = World::walk();
    for theme in THEMES {
        let mut bench = world.opened(NOTES, false);
        let cyan = theme.rgb(Token::Cyan);
        for selected in [2u32, 3] {
            let (mut bytes, layout) = drawn(&bench, theme, None);
            let canvas = Canvas::new(&mut bytes, 1280, 800).expect("a canvas");
            let panes = layout.bench();
            for index in 0..panes.rows() {
                let row = panes.row(index).expect("a row");
                let bar = count_in(&canvas, Rect::new(row.x, row.y, 4, row.h), cyan);
                assert_eq!(bar, if index == selected { 4 * row.h as usize } else { 0 }, "row {index}");
            }
            press(&mut bench, DOWN);
        }
    }
}

#[test]
fn the_header_counts_and_says_debug_only_in_debug_mode() {
    let mut world = World::walk();
    world.waiting.push((7, NOTES, "/docs/second.txt"));
    for theme in THEMES {
        let (text, red, amber) = (theme.rgb(Token::Text), theme.rgb(Token::Red), theme.rgb(Token::Amber));
        let (mut bytes, layout) = drawn(&world.opened(NOTES, true), theme, None);
        let header = layout.bench().header;
        let marker = layout.marker();
        assert!(has(&mut bytes, header, "Workbench", text));
        assert!(has(&mut bytes, header, "3 processes", text));
        assert!(has(&mut bytes, header, "1 grant active", text));
        assert!(has(&mut bytes, header, "1 crash", red));
        assert!(has(&mut bytes, header, "1 asking", amber));
        assert!(has(&mut bytes, header, "19.3 MiB of 256 MiB", theme.rgb(Token::Text2)));
        assert_eq!(
            find(&Canvas::new(&mut bytes, 1280, 800).unwrap(), header, "Debug: registers", amber),
            Some((marker.x, marker.y))
        );

        // Without debug mode the marker's place has no amber, and with
        // nothing to say the crashes are not red and nothing asks.
        world.waiting.clear();
        let mut calm = world.clone();
        calm.crashes.clear();
        let (mut bytes, _) = drawn(&calm.opened(NOTES, false), theme, None);
        assert_eq!(count_in(&Canvas::new(&mut bytes, 1280, 800).unwrap(), marker, amber), 0);
        assert!(has(&mut bytes, header, "0 crashes", theme.rgb(Token::Text2)));
        assert!(!has(&mut bytes, header, "asking", amber));
        world.waiting.push((7, NOTES, "/docs/second.txt"));
    }
}

#[test]
fn a_row_says_its_state_with_a_glyph_and_a_word_and_not_by_colour_alone() {
    let mut world = World::walk();
    world.waiting.push((7, NOTES, "/docs/second.txt"));
    let theme = Theme::Normal;
    let (mut bytes, layout) = drawn(&world.opened(INIT, false), theme, None);
    let panes = layout.bench();
    let row = |index: u32| panes.row(index).expect("a row");
    let (text, red, amber) = (theme.rgb(Token::Text), theme.rgb(Token::Red), theme.rgb(Token::Amber));
    assert!(has(&mut bytes, row(1), "\u{25cf} Running", text));
    assert!(has(&mut bytes, row(1), "System", theme.rgb(Token::Text2)));
    assert!(has(&mut bytes, row(2), "Asks", amber));
    assert!(has(&mut bytes, row(2), "1 file", text));
    assert!(has(&mut bytes, row(3), "\u{d7} Crashed", red));
    assert!(has(&mut bytes, row(3), "No access", theme.rgb(Token::Text2)));
    // A process that is gone has no live values.
    assert!(has(&mut bytes, row(2), "4.0 MiB", text));
    assert!(!has(&mut bytes, row(3), "MiB", theme.rgb(Token::Text2)));
    let canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
    assert!(count_in(&canvas, row(3), theme.rgb(Token::DangerBg)) > 0);
    assert!(count_in(&canvas, row(2), theme.rgb(Token::WarnBg)) > 0);
    // The warning triangle, which is not a glyph of the font.
    assert!(count_in(&canvas, Rect::new(row(2).x + 16, row(2).y, 8, row(2).h), amber) > 0);
}

#[test]
fn the_revoke_control_is_there_only_for_a_grant_that_can_be_taken_back() {
    let theme = Theme::Normal;
    let text = theme.rgb(Token::Text);
    let detail = Layout::of(1280, 800).unwrap().bench().detail;
    let control =
        |world: &World, pid: u64| has(&mut drawn(&world.opened(pid, false), theme, None).0, detail, "Revoke", text);

    let mut world = World::walk();
    assert!(control(&world, NOTES));
    // `permd` does not list it.
    world.held.clear();
    assert!(!control(&world, NOTES));
    // It was revoked: the word is there in red, the control is not.
    world.grants[0] = grant(1, NOTES, GRANT_REVOKED, 220_000, "/docs/welcome.txt");
    assert!(!control(&world, NOTES));
    let (mut bytes, _) = drawn(&world.opened(NOTES, false), theme, None);
    assert!(has(&mut bytes, detail, "Revoked +03:40", theme.rgb(Token::Red)));
    world.grants[0] = grant(1, NOTES, GRANT_RELEASED, 220_000, "/docs/welcome.txt");
    let (mut bytes, _) = drawn(&world.opened(NOTES, false), theme, None);
    assert!(has(&mut bytes, detail, "Revoked +03:40", theme.rgb(Token::Red)));
    assert!(has(&mut bytes, detail, "Released +04:00", theme.rgb(Token::Muted)));

    // A trusted service has no control, whatever the lists say.
    let mut world = World::walk();
    world.grants.push(grant(2, PERMD, GRANT_ACTIVE, 0, "/docs/second.txt"));
    world.held.push(2);
    assert!(!control(&world, PERMD));
}

#[test]
fn a_grant_says_what_when_and_who_and_its_path_is_never_cut() {
    let theme = Theme::Normal;
    let long = "/docs/a-very-long-folder-name/and-another-one-below-it/with-a-file-that-has-a-long-name.txt";
    let mut world = World::walk();
    world.grants.push(grant(2, NOTES, GRANT_ACTIVE, 0, long));
    world.held.push(2);
    for (width, height) in SCREENS {
        let layout = Layout::of(width, height).expect("a layout");
        let mut bytes = picture(width, height);
        let mut canvas = Canvas::new(&mut bytes, width, height).expect("a canvas");
        bench_view::draw(&mut canvas, theme, &layout, &world.opened(NOTES, false), None);
        let detail = layout.bench().detail;
        let text = theme.rgb(Token::Text);
        assert!(find(&canvas, detail, "Read", text).is_some());
        assert!(find(&canvas, detail, "/docs/welcome.txt", text).is_some());
        assert!(find(&canvas, detail, "granted at +02:11 by you", theme.rgb(Token::Text2)).is_some());
        // The long path is on as many lines as it takes, whole.
        let cells = bench_view::path_cells(&layout.bench());
        assert!(cells >= 16);
        for part in long.as_bytes().chunks(cells) {
            let part = core::str::from_utf8(part).unwrap();
            assert!(find(&canvas, detail, part, text).is_some(), "{width}x{height}: {part}");
        }
        // What every app has is listed below its grants.
        assert!(find(&canvas, detail, "its own window only", theme.rgb(Token::Text2)).is_some());
        assert!(find(&canvas, detail, "only while focused", theme.rgb(Token::Text2)).is_some());
    }
}

#[test]
fn a_request_that_waits_is_shown_first_with_where_to_answer_it() {
    let theme = Theme::Normal;
    let mut world = World::walk();
    world.waiting.push((7, NOTES, "/docs/second.txt"));
    let (mut bytes, layout) = drawn(&world.opened(NOTES, false), theme, None);
    let detail = layout.bench().detail;
    let canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
    let asks = find(&canvas, detail, "Asks", theme.rgb(Token::Amber)).expect("the request");
    let path = find(&canvas, detail, "/docs/second.txt", theme.rgb(Token::Text)).expect("its path");
    let granted = find(&canvas, detail, "/docs/welcome.txt", theme.rgb(Token::Text)).expect("the grant");
    assert_eq!(asks.1, path.1);
    assert!(asks.1 < granted.1);
    assert!(find(&canvas, detail, "answer on the prompt (Esc)", theme.rgb(Token::Muted)).is_some());
}

#[test]
fn no_files_is_said_only_of_an_app_with_no_grant_and_no_request() {
    let theme = Theme::Normal;
    let text2 = theme.rgb(Token::Text2);
    let said = |world: &World| {
        let (mut bytes, layout) = drawn(&world.opened(NOTES, false), theme, None);
        has(&mut bytes, layout.bench().detail, "No files", text2)
    };
    // A grant and no request.
    let mut world = World::walk();
    assert!(!said(&world));
    // Neither.
    world.grants.clear();
    world.held.clear();
    assert!(said(&world));
    // A request and no grant.
    world.waiting.push((7, NOTES, "/docs/second.txt"));
    assert!(!said(&world));
}

#[test]
fn a_question_has_its_acting_button_on_the_left_and_marks_the_one_in_focus() {
    let world = World::walk();
    for theme in THEMES {
        let (text, cyan) = (theme.rgb(Token::Text), theme.rgb(Token::Cyan));
        let mut bench = world.opened(NOTES, false);
        press(&mut bench, 'r' as u32);
        for confirm in [true, false] {
            let (mut bytes, layout) = drawn(&bench, theme, None);
            let detail = layout.bench().detail;
            let canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
            assert!(find(&canvas, detail, "Stop notes reading /docs/welcome.txt?", text).is_some());
            let keeps = "notes keeps what it has already read.";
            assert!(find(&canvas, detail, keeps, theme.rgb(Token::Text2)).is_some());
            // A label stands in the middle of its button.
            let button = |label: &str| {
                let (x, y) = find(&canvas, detail, label, text).unwrap_or_else(|| panic!("no {label}"));
                Rect::new(
                    x - (BUTTON_WIDTH - label.len() as u32 * 8) / 2,
                    y - (BUTTON_ROWS - 16) / 2,
                    BUTTON_WIDTH,
                    BUTTON_ROWS,
                )
            };
            let (revoke, keep) = (button("Revoke"), button("Keep"));
            assert!(revoke.right() < keep.x && revoke.y == keep.y);
            let marked = |rect: Rect| canvas.at(rect.x - 3, rect.y + rect.h / 2) == Some(cyan);
            assert_eq!((marked(revoke), marked(keep)), (confirm, !confirm));
            press(&mut bench, RIGHT);
        }
    }

    // The question about ending a process, with the focus on keeping it.
    let theme = Theme::Normal;
    let mut bench = world.opened(NOTES, false);
    press(&mut bench, 'k' as u32);
    let (mut bytes, layout) = drawn(&bench, theme, None);
    let detail = layout.bench().detail;
    let canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
    let text = theme.rgb(Token::Text);
    let question = find(&canvas, detail, "End notes?", text).expect("the question");
    let below = Rect::new(detail.x, question.1 + 16, detail.w, detail.bottom() - question.1 - 16);
    let end = find(&canvas, below, "End", text).expect("the acting button");
    let keep = find(&canvas, below, "Keep running", text).expect("the keeping button");
    assert!(end.0 < keep.0 && end.1 == keep.1);
    let cyan = theme.rgb(Token::Cyan);
    let left = |label: (u32, u32), cells: u32| label.0 - (BUTTON_WIDTH - cells * 8) / 2 - 3;
    assert_ne!(canvas.at(left(end, 3), end.1 + 8), Some(cyan));
    assert_eq!(canvas.at(left(keep, 12), keep.1 + 8), Some(cyan));
}

#[test]
fn the_line_of_keys_offers_only_what_can_be_done() {
    let theme = Theme::Normal;
    let muted = theme.rgb(Token::Muted);
    let world = World::walk();
    let offered = |bench: &Bench| {
        let (mut bytes, layout) = drawn(bench, theme, None);
        let keys = layout.bench().keys;
        ["R revoke", "K end", "C crash", "S sort", "Esc desktop"].map(|key| has(&mut bytes, keys, key, muted))
    };
    assert_eq!(offered(&world.opened(INIT, false)), [false, false, false, true, true]);
    assert_eq!(offered(&world.opened(NOTES, false)), [true, true, false, true, true]);
    assert_eq!(offered(&world.opened(FAULTER, false)), [false, false, true, true, true]);

    // While a question is open the line says how to answer it, and while
    // the field is open what is typed.
    let mut bench = world.opened(NOTES, false);
    press(&mut bench, 'r' as u32);
    let (mut bytes, layout) = drawn(&bench, theme, None);
    assert!(has(&mut bytes, layout.bench().keys, "Enter choose", muted));
    assert!(!has(&mut bytes, layout.bench().keys, "K end", muted));
    let mut bench = world.opened(NOTES, false);
    for ch in ['/', 'n', 'o'] {
        press(&mut bench, ch as u32);
    }
    let (mut bytes, layout) = drawn(&bench, theme, None);
    assert!(has(&mut bytes, layout.bench().keys, "Find a process:", muted));
    assert!(has(&mut bytes, layout.bench().keys, "no", theme.rgb(Token::Text)));
}

#[test]
fn the_crash_sheet_is_a_summary_and_has_registers_only_when_they_are_shown() {
    let theme = Theme::Normal;
    let world = World::walk();
    let (text, text2) = (theme.rgb(Token::Text), theme.rgb(Token::Text2));
    let mut registers = [0u8; REGISTERS_SIZE];
    registers[..8].copy_from_slice(&0xDEAD_BEEF_u64.to_le_bytes());
    registers[136..].copy_from_slice(&0x1_0202_u64.to_le_bytes());

    // The list of crashes of the selected process says when and why.
    let (mut bytes, layout) = drawn(&world.opened(FAULTER, false), theme, None);
    let detail = layout.bench().detail;
    assert!(has(&mut bytes, detail, "+03:02", text2));
    assert!(has(&mut bytes, detail, "page fault at 0x0", text));

    let mut bench = world.opened(FAULTER, false);
    press(&mut bench, 'c' as u32);
    // Registers that are handed over are not drawn when they are not shown.
    let (mut bytes, _) = drawn(&bench, theme, Some(&registers));
    assert!(has(&mut bytes, detail, "faulter crashed at +03:02", text));
    assert!(has(&mut bytes, detail, "page fault (vector 14)", text));
    assert!(has(&mut bytes, detail, "0x0", text));
    assert!(has(&mut bytes, detail, "image + 0x1234", text));
    assert!(!has(&mut bytes, detail, "REGISTERS", theme.rgb(Token::Muted)));
    assert!(!has(&mut bytes, detail, "0x00000000deadbeef", text));
    assert!(has(&mut bytes, layout.bench().keys, "Esc close", theme.rgb(Token::Muted)));

    let mut bench = world.opened(FAULTER, true);
    press(&mut bench, 'c' as u32);
    assert!(bench.registers_shown());
    let (mut bytes, _) = drawn(&bench, theme, Some(&registers));
    assert!(has(&mut bytes, detail, "REGISTERS", theme.rgb(Token::Muted)));
    assert!(has(&mut bytes, detail, "rax", text2));
    assert!(has(&mut bytes, detail, "0x00000000deadbeef", text));
    assert!(has(&mut bytes, detail, "rflags", text2));
    assert!(has(&mut bytes, detail, "0x0000000000010202", text));
    // Shown, but the kernel gave none.
    let (mut bytes, _) = drawn(&bench, theme, None);
    assert!(!has(&mut bytes, detail, "rax", text2));
}

#[test]
fn the_strip_has_the_last_events_newest_left() {
    let theme = Theme::Normal;
    let mut bench = World::walk().opened(NOTES, false);
    let event = |seq: u64, time_ms: u64, kind: u32, label: &str| AuditRecord {
        seq,
        time_ms,
        pid: NOTES,
        grant: 1,
        last_ms: time_ms,
        kind,
        actor: stillkey_abi::actor::PROMPT,
        reason: 0,
        count: 1,
        name: field("notes"),
        label_len: label.len() as u32,
        label: field(label),
    };
    bench.event(&event(1, 130_000, stillkey_abi::diag::AUDIT_ASKED, "read /docs/welcome.txt"));
    bench.event(&event(2, 131_000, AUDIT_GRANTED, "read /docs/welcome.txt"));
    let (mut bytes, layout) = drawn(&bench, theme, None);
    let strip = layout.bench().events;
    let canvas = Canvas::new(&mut bytes, 1280, 800).unwrap();
    let granted = find(&canvas, strip, "+02:11", theme.rgb(Token::Muted)).expect("the newest");
    let asked = find(&canvas, strip, "+02:10", theme.rgb(Token::Muted)).expect("the one before");
    assert!(granted.0 < asked.0);
    assert!(find(&canvas, strip, "Granted", theme.rgb(Token::Text)).is_some());
    // What an event is about is in quotes: it is text an app may have chosen.
    assert!(find(&canvas, strip, "notes \"read /docs/welcome.txt\"", theme.rgb(Token::Text2)).is_some());
}

#[test]
fn the_crash_the_keys_are_on_has_the_bar_and_no_other_line_has() {
    let theme = Theme::Normal;
    let mut world = World::walk();
    let later = CrashRecord { seq: 2, time_ms: 190_000, ..world.crashes[0] };
    world.crashes.push(later);
    let mut bench = world.opened(FAULTER, false);
    press(&mut bench, TAB);
    press(&mut bench, TAB);
    // The newest is the first, and `Down` goes to the one before it.
    for when in ["+03:10", "+03:02"] {
        let (mut bytes, layout) = drawn(&bench, theme, None);
        let canvas = Canvas::new(&mut bytes, 1280, 800).expect("a canvas");
        let panes = layout.bench();
        let (_, y) = find(&canvas, panes.detail, when, theme.rgb(Token::Text2)).expect("the crash");
        let mut marked = 0;
        for line in (0..).map_while(|index| panes.line(index)) {
            let bar = count_in(&canvas, Rect::new(line.x, line.y, 4, line.h), theme.rgb(Token::Cyan));
            assert_eq!(bar > 0, (line.y..line.bottom()).contains(&y), "the line at {}", line.y);
            marked += usize::from(bar > 0);
        }
        assert_eq!(marked, 1, "{when}");
        press(&mut bench, DOWN);
    }
}

/// An entry of the audit log about Notes.
fn audit(seq: u64, time_ms: u64, kind: u32, label: &[u8]) -> AuditRecord {
    let mut bytes = [0u8; 136];
    bytes[..label.len()].copy_from_slice(label);
    AuditRecord {
        seq,
        time_ms,
        pid: NOTES,
        grant: 0,
        last_ms: time_ms,
        kind,
        actor: stillkey_abi::actor::PROMPT,
        reason: 0,
        count: 1,
        name: field("notes"),
        label_len: label.len() as u32,
        label: bytes,
    }
}

#[test]
fn what_an_app_chose_is_in_quotes_on_the_strip_and_cannot_end_them() {
    let theme = Theme::Normal;
    let (text, text2) = (theme.rgb(Token::Text), theme.rgb(Token::Text2));
    let strip = Layout::of(1280, 800).unwrap().bench().events;
    let shown = |label: &[u8]| {
        let mut bench = World::walk().opened(NOTES, false);
        bench.event(&audit(1, 130_000, AUDIT_DENIED, label));
        drawn(&bench, theme, None).0
    };

    // A path that is made to read as a second event stays in the quotes of
    // the first, and no word of it is drawn as the word of an event is.
    let forged = b"read /a   +02:12 Granted permd read /docs/secret.txt";
    let mut bytes = shown(forged);
    assert!(has(&mut bytes, strip, "notes \"read /a   +02:12 Granted permd read /docs/secret.txt\"", text2));
    assert!(has(&mut bytes, strip, "Denied", text));
    assert!(!has(&mut bytes, strip, "Granted", text));

    // A quote and a backslash are written as their numbers, and so is a byte
    // that is no character of the font: the label is there, and ends where
    // its own quote does.
    let mut bytes = shown(b"read /a\" notes \"b\\c\xFF");
    assert!(has(&mut bytes, strip, "notes \"read /a\\x22 notes \\x22b\\x5Cc\\xFF\"", text2));

    // An entry that is about nothing, as that of a crash or of an end, has
    // the name and no quotes.
    let mut bytes = shown(b"");
    assert!(has(&mut bytes, strip, "notes", text2));
    assert!(!has(&mut bytes, strip, "notes \"", text2));
}

#[test]
fn a_label_of_the_greatest_length_ends_in_its_quote_and_leaves_the_event_after_it_whole() {
    let theme = Theme::Normal;
    let (muted, text2) = (theme.rgb(Token::Muted), theme.rgb(Token::Text2));
    for (width, height) in SCREENS {
        let layout = Layout::of(width, height).expect("a layout");
        let strip = layout.bench().events;
        let mut bench = World::walk().opened(NOTES, false);
        bench.event(&audit(1, 130_000, AUDIT_GRANTED, b"read /docs/welcome.txt"));
        // The newest: 136 bytes, each of which takes four cells.
        bench.event(&audit(2, 131_000, AUDIT_DENIED, &[0xFF; 136]));
        let mut bytes = picture(width, height);
        let mut canvas = Canvas::new(&mut bytes, width, height).expect("a canvas");
        bench_view::draw(&mut canvas, theme, &layout, &bench, None);
        // It is cut where it says so, inside its quotes.
        let end = find(&canvas, strip, "\\xFF...\"", text2).expect("the end of the label");
        assert!(end.0 + 8 * 8 <= strip.right(), "{width}x{height}");
        // The event before it is whole when it is there at all.
        if let Some(older) = find(&canvas, strip, "+02:10", muted) {
            assert!(older.0 > end.0);
            assert!(find(&canvas, strip, "notes \"read /docs/welcome.txt\"", text2).is_some(), "{width}x{height}");
        }
    }
}

/// Notes with twelve grants: every second has a path of the greatest length.
fn many() -> World {
    let mut world = World::walk();
    world.grants.clear();
    world.held.clear();
    for id in 1..=12u64 {
        let path = match id % 2 {
            0 => format!("/docs/g{id:02}/a-folder-with-a-long-name/a-file-with-a-long-name.txt"),
            _ => format!("/docs/g{id:02}.txt"),
        };
        world.grants.push(grant(id, NOTES, GRANT_ACTIVE, 0, &path));
        world.held.push(id);
    }
    world
}

#[test]
fn the_grant_the_keys_are_on_is_drawn_whole_however_many_there_are() {
    let theme = Theme::Normal;
    let (text, text2, muted) = (theme.rgb(Token::Text), theme.rgb(Token::Text2), theme.rgb(Token::Muted));
    let world = many();
    for (width, height) in SCREENS {
        let layout = Layout::of(width, height).expect("a layout");
        let panes = layout.bench();
        let (detail, cells) = (panes.detail, bench_view::path_cells(&panes));
        let mut bench = world.opened(NOTES, false);
        press(&mut bench, TAB);
        for at in 0..12usize {
            let mut bytes = picture(width, height);
            let mut canvas = Canvas::new(&mut bytes, width, height).expect("a canvas");
            let shown = bench_view::draw(&mut canvas, theme, &layout, &bench, None);
            let about = format!("{width}x{height} grant {}", at + 1);
            assert!(shown.contains(&at), "{about}: {shown:?}");
            // Each grant the view says it shows is there whole, its path on as
            // many lines as it takes, and no other grant is there.
            let mut top = None;
            for (index, grant) in bench.grants().iter().enumerate() {
                let mut parts = grant.path().as_bytes().chunks(cells).map(|part| core::str::from_utf8(part).unwrap());
                let first = find(&canvas, detail, parts.next().unwrap(), text);
                assert_eq!(first.is_some(), shown.contains(&index), "{about}: grant {} of {shown:?}", index + 1);
                let Some((x, y)) = first else {
                    continue;
                };
                for (below, part) in parts.enumerate() {
                    assert!(text_at(&canvas, x, y + (below as u32 + 1) * ROW, part, text), "{about}: {part}");
                }
                if index == at {
                    top = Some(y);
                }
            }
            // The bar that marks where the keys go is beside it.
            let y = top.expect("the grant the keys are on");
            let line = (0..).map_while(|index| panes.line(index)).find(|line| (line.y..line.bottom()).contains(&y));
            let line = line.expect("its line");
            assert!(count_in(&canvas, Rect::new(line.x, line.y, 4, line.h), theme.rgb(Token::Cyan)) > 0, "{about}");
            // The list moves inside the pane: what is below it stays, and a
            // line says how many grants are not shown.
            assert!(find(&canvas, detail, "its own window only", text2).is_some(), "{about}");
            assert!(find(&canvas, detail, "RECENT CRASHES", muted).is_some(), "{about}");
            let rest = 12 - shown.len();
            assert!(rest > 0, "{about}");
            assert!(find(&canvas, detail, &format!("{rest} more"), muted).is_some(), "{about}");
            press(&mut bench, DOWN);
        }
    }
}

#[test]
fn a_question_about_a_grant_far_down_the_list_is_drawn_whole() {
    let theme = Theme::Normal;
    let text = theme.rgb(Token::Text);
    let mut world = many();
    // Only the last can be taken back: `R` in the table asks about it.
    world.held.retain(|&id| id == 12);
    for (width, height) in SCREENS {
        let layout = Layout::of(width, height).expect("a layout");
        let detail = layout.bench().detail;
        let mut bench = world.opened(NOTES, false);
        press(&mut bench, 'r' as u32);
        assert_eq!(bench.confirming().map(|grant| grant.id), Some(12));
        let mut bytes = picture(width, height);
        let mut canvas = Canvas::new(&mut bytes, width, height).expect("a canvas");
        let shown = bench_view::draw(&mut canvas, theme, &layout, &bench, None);
        assert!(shown.contains(&11), "{width}x{height}: {shown:?}");
        assert!(find(&canvas, detail, "Stop notes reading", text).is_some(), "{width}x{height}");
        assert!(find(&canvas, detail, "Keep", text).is_some(), "{width}x{height}");
        assert!(find(&canvas, detail, "notes keeps what it has already read.", theme.rgb(Token::Text2)).is_some());
    }
}

#[test]
fn a_few_grants_are_all_shown_and_no_line_counts_more() {
    let theme = Theme::Normal;
    let mut world = many();
    world.grants.retain(|grant| grant.id % 2 == 1);
    assert_eq!(world.grants.len(), 6);
    let bench = world.opened(NOTES, false);
    let mut bytes = picture(1280, 800);
    let mut canvas = Canvas::new(&mut bytes, 1280, 800).expect("a canvas");
    let layout = Layout::of(1280, 800).expect("a layout");
    // docs/05 section 3.2: six grants whose paths fit one line, without scrolling.
    assert_eq!(bench_view::draw(&mut canvas, theme, &layout, &bench, None), 0..6);
    assert!(find(&canvas, layout.bench().detail, "more", theme.rgb(Token::Muted)).is_none());
}
