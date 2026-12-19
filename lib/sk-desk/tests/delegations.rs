//! Delegations in the Workbench (docs/13 sections 8.7, 8.9 and 9.7, docs/05
//! section 3.4): a grant over an app is listed under its holder like a file
//! grant, with its uses; the row of a program declared Outside says so; `R`
//! revokes a delegation as it revokes a file grant.
//!
//! The API these tests ask for:
//!
//!   sk_desk::bench::Grant { uses: u64, .. }
//!   Grant::app() -> Option<&str>          the process name a delegation is over; `None` for a file
//!   Row::outside() -> bool                an app whose registry row declares Outside
//!   Row::access()                         `grants:<n>` for such a row, as the launcher's line has it
//!   the `VIEW` line                       ` outside=1` at its end for such a row
//!   sk_desk::bench_view::grant_words(&Grant) -> (&str, Buf<128>)   the word and what stands beside it
//!   bench_view::uses(u64) -> Buf<32>      "41 uses"
//!   bench_view::asking(&Row, &Grant) -> Buf<192>, bench_view::keeping(&Row, &Grant) -> Buf<96>

use sk_desk::bench::{Act, Bench, Button, Focus, GRANT_LINES};
use sk_desk::bench_view::{self, asking, grant_words, keeping, uses};
use sk_desk::copies::Copies;
use sk_desk::keys::KeyEvent;
use sk_desk::layout::Layout;
use sk_ui::Canvas;
use sk_ui::font::{self, Size};
use sk_ui::tokens::{Theme, Token};
use stillkey_abi::diag::{
    CLASS_APP, CLASS_SYSTEM, GRANT_ACTIVE, GRANT_REVOKED, GrantRecord, ProcessRecord, STATE_ALIVE, Totals,
};
use stillkey_abi::keys::{DOWN, ENTER, STATE_DOWN};
use stillkey_abi::{action, actor};

const PERMD: u64 = 2;
const NOTES: u64 = 5;
const ASSISTANT: u64 = 7;
const PROBE: u64 = 8;

const VIEW: &str = "SK:WORKBENCH:VIEW";
const GRANT: &str = "SK:WORKBENCH:GRANT";

fn field<const N: usize>(text: &str) -> [u8; N] {
    let mut bytes = [0u8; N];
    bytes[..text.len()].copy_from_slice(text.as_bytes());
    bytes
}

fn process(pid: u64, name: &str, class: u32) -> ProcessRecord {
    ProcessRecord {
        pid,
        parent: 1,
        class,
        state: STATE_ALIVE,
        threads: 1,
        name: field(name),
        ..ProcessRecord::default()
    }
}

/// A grant as the kernel records it: the label is the action's word and the
/// path, or `app:` and the process name of the target (D-K-37).
fn grant(id: u64, pid: u64, state: u32, action: u32, label: &str, used: u64) -> GrantRecord {
    GrantRecord {
        id,
        grantee_pid: pid,
        creator_pid: PERMD,
        created_ms: 182_000,
        ended_ms: if state == GRANT_ACTIVE { 0 } else { 240_000 },
        revoked_ms: if state == GRANT_REVOKED { 240_000 } else { 0 },
        state,
        rights: 3,
        actor: actor::PROMPT,
        handles: u32::from(state == GRANT_ACTIVE),
        uses: used,
        action,
        target: 9,
        label: field(label),
    }
}

struct World {
    processes: Vec<ProcessRecord>,
    grants: Vec<GrantRecord>,
    held: Vec<u64>,
}

impl World {
    /// Notes with a file, the Assistant with three delegations and a file,
    /// and the probe with nothing.
    fn walk() -> World {
        World {
            processes: vec![
                process(1, "init", CLASS_SYSTEM),
                process(PERMD, "permd", CLASS_SYSTEM),
                process(NOTES, "notes", CLASS_APP),
                process(ASSISTANT, "assistant", CLASS_APP),
                process(PROBE, "assist-probe", CLASS_APP),
            ],
            grants: vec![
                grant(1, NOTES, GRANT_ACTIVE, action::READ, "read /docs/welcome.txt", 0),
                grant(2, ASSISTANT, GRANT_ACTIVE, action::START, "start app:notes", 1),
                grant(3, ASSISTANT, GRANT_ACTIVE, action::TYPE, "type app:notes", 41),
                grant(4, ASSISTANT, GRANT_REVOKED, action::SEE, "see app:notes", 2),
                grant(5, ASSISTANT, GRANT_ACTIVE, action::READ, "read /docs/inject.txt", 0),
            ],
            held: vec![1, 2, 3, 5],
        }
    }

    fn show(&self, bench: &mut Bench) {
        bench.begin(200_000);
        self.processes.iter().for_each(|record| bench.process(record));
        bench.listed();
        self.grants.iter().for_each(|record| bench.grant(record));
        self.held.iter().for_each(|&id| bench.held(id));
        let alive = self.processes.len() as u32;
        bench.totals(&Totals {
            uptime_ms: 200_000,
            total_pages: 65_536,
            free_pages: 60_000,
            processes: alive,
            ..Totals::default()
        });
        bench.end();
    }

    fn opened(&self, pid: u64) -> Bench {
        let mut bench = Bench::new(false);
        bench.front(pid);
        self.show(&mut bench);
        bench
    }
}

fn press(bench: &mut Bench, key: u32) -> Act {
    bench.key(KeyEvent { key, mods: 0, state: STATE_DOWN })
}

/// The lines of the frame `seq` that begin with `start`.
fn lines(bench: &mut Bench, copies: &mut Copies, seq: u32, start: &str) -> Vec<String> {
    let shown = 0..bench.grants().len().min(GRANT_LINES);
    bench.report(seq, copies, true, shown);
    let mut out = Vec::new();
    let mut now = 0;
    while !copies.is_empty() {
        while let Some(text) = copies.next(now) {
            out.push(text.as_str().to_string());
        }
        now += 1000;
    }
    out.into_iter().filter(|line| line.starts_with(start)).collect()
}

// ---- The model ---------------------------------------------------------------------

#[test]
fn a_delegation_is_listed_under_its_holder_with_its_uses() {
    let bench = World::walk().opened(ASSISTANT);
    let listed: Vec<(u64, &str, &str, Option<&str>, u64)> =
        bench.grants().iter().map(|grant| (grant.id, grant.action(), grant.path(), grant.app(), grant.uses)).collect();
    let want = [
        (2, "start", "app:notes", Some("notes"), 1),
        (3, "type", "app:notes", Some("notes"), 41),
        (4, "see", "app:notes", Some("notes"), 2),
        (5, "read", "/docs/inject.txt", None, 0),
    ];
    assert_eq!(listed, want);
    // Under Notes there is Notes' own grant and none that is over Notes.
    let bench = World::walk().opened(NOTES);
    let listed: Vec<(u64, Option<&str>)> = bench.grants().iter().map(|grant| (grant.id, grant.app())).collect();
    assert_eq!(listed, [(1, None)]);
}

#[test]
fn only_a_label_that_names_an_app_is_a_delegation() {
    let mut world = World::walk();
    world.grants = vec![
        grant(1, ASSISTANT, GRANT_ACTIVE, action::READ, "read /app:notes", 0),
        grant(2, ASSISTANT, GRANT_ACTIVE, action::READ, "read app", 0),
        grant(3, ASSISTANT, GRANT_ACTIVE, action::START, "start app:", 0),
        grant(4, ASSISTANT, GRANT_ACTIVE, action::END, "end app:ticker", 0),
    ];
    let bench = world.opened(ASSISTANT);
    let apps: Vec<Option<&str>> = bench.grants().iter().map(|grant| grant.app()).collect();
    assert_eq!(apps, [None, None, None, Some("ticker")]);
}

#[test]
fn the_row_of_a_program_declared_outside_says_so() {
    let world = World::walk();
    let bench = world.opened(ASSISTANT);
    let mut rows: Vec<(u64, String, bool, String)> = (0..bench.row_count())
        .filter_map(|place| bench.row(place))
        .map(|row| (row.pid, row.name().to_string(), row.outside(), row.access().as_str().to_string()))
        .collect();
    rows.sort();
    let want = [
        (1, "init".to_string(), false, "system".to_string()),
        (PERMD, "permd".to_string(), false, "system".to_string()),
        (NOTES, "notes".to_string(), false, "files:1".to_string()),
        (ASSISTANT, "assistant".to_string(), true, "grants:3".to_string()),
        (PROBE, "assist-probe".to_string(), true, "none".to_string()),
    ];
    assert_eq!(rows, want);
}

#[test]
fn a_service_with_the_name_of_an_outside_app_is_a_service() {
    // The class is the kernel's word; the name alone says nothing.
    let mut world = World::walk();
    world.processes[3] = process(ASSISTANT, "assistant", CLASS_SYSTEM);
    let bench = world.opened(ASSISTANT);
    let row = bench.selected().unwrap();
    assert!(!row.outside());
    assert_eq!(row.access().as_str(), "system");
}

#[test]
fn the_lines_of_the_frame_name_the_delegations_and_the_outside_row() {
    let world = World::walk();
    let mut bench = world.opened(ASSISTANT);
    let mut copies = Copies::new("SK:WORKBENCH");
    let view = lines(&mut bench, &mut copies, 1, VIEW);
    assert_eq!(
        view,
        [format!("{VIEW} seq=1 pid=7 name=assistant state=Running access=grants:3 focus=table button=none outside=1")]
    );
    let mut bench = world.opened(ASSISTANT);
    let mut copies = Copies::new("SK:WORKBENCH");
    let grants = lines(&mut bench, &mut copies, 1, GRANT);
    let want = [
        format!("{GRANT} seq=1 pid=7 grant=2 state=Active revoked=0 focused=0 action=start path=app:notes"),
        format!("{GRANT} seq=1 pid=7 grant=3 state=Active revoked=0 focused=0 action=type path=app:notes"),
        format!("{GRANT} seq=1 pid=7 grant=4 state=Revoked revoked=1 focused=0 action=see path=app:notes"),
        format!("{GRANT} seq=1 pid=7 grant=5 state=Active revoked=0 focused=0 action=read path=/docs/inject.txt"),
    ];
    assert_eq!(grants, want);
    // The uses are drawn and are in no line: they change with every key.
    assert!(grants.iter().all(|line| !line.contains("uses")));
    // A row that is not Outside keeps the line of stage 4a.
    let mut bench = world.opened(NOTES);
    let mut copies = Copies::new("SK:WORKBENCH");
    let view = lines(&mut bench, &mut copies, 1, VIEW);
    assert_eq!(view, [format!("{VIEW} seq=1 pid=5 name=notes state=Running access=files:1 focus=table button=none")]);
}

#[test]
fn r_revokes_a_delegation_as_it_revokes_a_file_grant() {
    let world = World::walk();
    let mut bench = world.opened(ASSISTANT);
    // Three grants can be revoked: `R` goes to the first, and `Down` to the next.
    assert_eq!(press(&mut bench, 'r' as u32), Act::Changed);
    assert_eq!((bench.focus(), bench.grant_at()), (Focus::Grants, 0));
    assert_eq!(press(&mut bench, DOWN), Act::Changed);
    assert_eq!(press(&mut bench, 'r' as u32), Act::Changed);
    assert_eq!((bench.focus(), bench.button()), (Focus::Revoke, Button::Confirm));
    assert_eq!(bench.confirming().map(|grant| (grant.id, grant.app())), Some((3, Some("notes"))));
    assert_eq!(press(&mut bench, ENTER), Act::Revoke(3));
    // The one that is revoked already has no control.
    let revoked = bench.grants().iter().find(|grant| grant.id == 4).unwrap();
    assert!(!revoked.can_revoke());
}

// ---- The words ---------------------------------------------------------------------

fn kept(bench: &Bench, id: u64) -> sk_desk::bench::Grant {
    *bench.grants().iter().find(|grant| grant.id == id).unwrap()
}

#[test]
fn a_grant_reads_as_its_action_and_what_it_is_over() {
    let mut world = World::walk();
    world.grants.push(grant(6, ASSISTANT, GRANT_ACTIVE, action::END, "end app:ticker", 0));
    world.grants.push(grant(7, ASSISTANT, GRANT_ACTIVE, action::SEE, "see app:ghost", 0));
    let bench = world.opened(ASSISTANT);
    let words = |id: u64| {
        let grant = kept(&bench, id);
        let (word, beside) = grant_words(&grant);
        (word.to_string(), beside.as_str().to_string())
    };
    assert_eq!(words(2), ("Start".to_string(), "Notes".to_string()));
    assert_eq!(words(3), ("Type".to_string(), "in Notes".to_string()));
    assert_eq!(words(4), ("See".to_string(), "Notes".to_string()));
    assert_eq!(words(5), ("Read".to_string(), "/docs/inject.txt".to_string()));
    assert_eq!(words(6), ("End".to_string(), "Ticker".to_string()));
    // An app the launcher does not know keeps its process name.
    assert_eq!(words(7), ("See".to_string(), "ghost".to_string()));
}

#[test]
fn the_uses_are_counted_in_words() {
    assert_eq!(uses(0).as_str(), "0 uses");
    assert_eq!(uses(1).as_str(), "1 use");
    assert_eq!(uses(41).as_str(), "41 uses");
    assert_eq!(uses(u64::MAX).as_str(), "18446744073709551615 uses");
}

#[test]
fn the_question_names_what_would_stop() {
    let world = World::walk();
    let bench = world.opened(ASSISTANT);
    let row = *bench.selected().unwrap();
    let asks = |id: u64| asking(&row, &kept(&bench, id)).as_str().to_string();
    assert_eq!(asks(2), "Stop assistant starting Notes?");
    assert_eq!(asks(3), "Stop assistant typing in Notes?");
    assert_eq!(asks(4), "Stop assistant seeing Notes?");
    assert_eq!(asks(5), "Stop assistant reading /docs/inject.txt?");
    assert_eq!(keeping(&row, &kept(&bench, 3)).as_str(), "What assistant has already done stays done.");
    assert_eq!(keeping(&row, &kept(&bench, 5)).as_str(), "assistant keeps what it has already read.");
    let mut world = World::walk();
    world.grants.push(grant(6, ASSISTANT, GRANT_ACTIVE, action::END, "end app:ticker", 0));
    let bench = world.opened(ASSISTANT);
    assert_eq!(asking(&row, &kept(&bench, 6)).as_str(), "Stop assistant ending Ticker?");
}

// ---- The picture -------------------------------------------------------------------

const WIDE: (u32, u32) = (1280, 800);
/// The narrowest screen the desktop draws on.
const NARROW: (u32, u32) = (1024, 768);

fn drawn(bench: &Bench, theme: Theme, (width, height): (u32, u32)) -> Vec<u8> {
    let layout = Layout::of(width, height).expect("a layout");
    let mut bytes = [0xFF, 0x00, 0xFF, 0].repeat((width * height) as usize);
    let mut canvas = Canvas::new(&mut bytes, width, height).expect("a canvas");
    bench_view::draw(&mut canvas, theme, &layout, bench, None);
    bytes
}

fn glyph_at(canvas: &Canvas, x: u32, y: u32, ch: char, ink: u32) -> bool {
    font::glyph(Size::Body, ch).iter().enumerate().all(|(row, bits)| {
        (0..8).all(|column| (canvas.at(x + column, y + row as u32) == Some(ink)) == (bits & (0x8000 >> column) != 0))
    })
}

fn text_at(canvas: &Canvas, x: u32, y: u32, text: &str, ink: u32) -> bool {
    text.chars().enumerate().all(|(cell, ch)| glyph_at(canvas, x + cell as u32 * 8, y, ch, ink))
}

/// Where on the screen `text` stands in the colour `ink`: every place.
fn places(bytes: &mut [u8], (width, height): (u32, u32), text: &str, ink: u32) -> Vec<(u32, u32)> {
    let canvas = Canvas::new(bytes, width, height).expect("a canvas");
    let cells = text.chars().count() as u32 * 8;
    let all = (0..height - 15).flat_map(|y| (0..width - cells + 1).map(move |x| (x, y)));
    all.filter(|&(x, y)| text_at(&canvas, x, y, text, ink)).collect()
}

#[test]
fn the_table_marks_the_rows_of_outside_programs_in_amber() {
    for (theme, screen) in [(Theme::Normal, WIDE), (Theme::Contrast, WIDE), (Theme::Normal, NARROW)] {
        let bench = World::walk().opened(NOTES);
        let mut bytes = drawn(&bench, theme, screen);
        let marks = places(&mut bytes, screen, "Outside", theme.rgb(Token::Amber));
        // One for the Assistant's row and one for the probe's, where the
        // column of what a row reaches begins: the mark is never the part
        // that the table's edge cuts.
        assert_eq!(marks.len(), 2, "{theme:?} {screen:?}: {marks:?}");
        assert_eq!((marks[0].0, marks[1].0), (56 * 8, 56 * 8));
        assert!(marks[0].1 < marks[1].1);
        // What the row reaches stands after the mark; a row that reaches nothing has the mark alone.
        let access = places(&mut bytes, screen, " \u{b7} 3 grants", theme.rgb(Token::Text));
        assert_eq!(access, [(marks[0].0 + 7 * 8, marks[0].1)], "{theme:?} {screen:?}");
        assert!(places(&mut bytes, screen, "No access", theme.rgb(Token::Text2)).is_empty());
        // Notes' row is the one of stage 4a.
        assert_eq!(places(&mut bytes, screen, "1 file", theme.rgb(Token::Text)).len(), 1);
    }
}

#[test]
fn one_grant_of_an_outside_program_is_one_grant() {
    let mut world = World::walk();
    world.grants.truncate(2);
    let bench = world.opened(NOTES);
    let mut bytes = drawn(&bench, Theme::Normal, WIDE);
    assert_eq!(places(&mut bytes, WIDE, " \u{b7} 1 grant", Theme::Normal.rgb(Token::Text)).len(), 1);
    assert!(places(&mut bytes, WIDE, " \u{b7} 1 grants", Theme::Normal.rgb(Token::Text)).is_empty());
}

#[test]
fn a_delegation_is_drawn_with_its_app_its_uses_and_who_granted_it() {
    for theme in [Theme::Normal, Theme::Contrast] {
        let bench = World::walk().opened(ASSISTANT);
        let mut bytes = drawn(&bench, theme, WIDE);
        let (text, text2) = (theme.rgb(Token::Text), theme.rgb(Token::Text2));
        // The word in the column of words, the app in the column of values.
        let word = places(&mut bytes, WIDE, "Type", text);
        let beside = places(&mut bytes, WIDE, "in Notes", text);
        assert_eq!((word.len(), beside.len()), (1, 1), "{theme:?}");
        assert_eq!((beside[0].0 - word[0].0, beside[0].1), (8 * 8, word[0].1));
        // Under it, in the column of values: the uses, then when and by whom.
        let when = places(&mut bytes, WIDE, "41 uses \u{b7} granted at +03:02 by you", text2);
        assert_eq!(when, [(beside[0].0, beside[0].1 + 28)], "{theme:?}");
        assert_eq!(places(&mut bytes, WIDE, "1 use \u{b7} granted at +03:02 by you", text2).len(), 1);
        // A file grant has no uses: its line is the one of stage 4a.
        let file = places(&mut bytes, WIDE, "/docs/inject.txt", text);
        assert_eq!(file.len(), 1);
        let granted = places(&mut bytes, WIDE, "granted at +03:02 by you", text2);
        assert!(granted.contains(&(file[0].0, file[0].1 + 28)), "{theme:?}: {granted:?}");
        assert!(places(&mut bytes, WIDE, "0 uses", text2).is_empty());
        // A delegation that ended keeps its uses before the word that says how.
        let ended = places(&mut bytes, WIDE, "2 uses", text2);
        let revoked = places(&mut bytes, WIDE, "Revoked +04:00", theme.rgb(Token::Red));
        assert_eq!((ended.len(), revoked.len()), (1, 1), "{theme:?}");
        assert_eq!((revoked[0].0 - ended[0].0, revoked[0].1), ((6 + 2) * 8, ended[0].1));
    }
}
