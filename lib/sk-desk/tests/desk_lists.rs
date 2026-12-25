//! `desktop`'s decisions of stage 4b as one piece (docs/13 sections 8.6, 8.7
//! and 9.3): lists and the access sheet, `F8` and `F10`, the Outside row,
//! the mark of the top bar, and what the control service sees of an app.
//!
//! The API these tests ask for, in `sk_desk::desk` beside what is there:
//!
//!   pub const HANDS_OFF_MS: u64 = 2000;
//!   Effect::AnswerList { request_id: u64, allow: u8 }   a bit for each row allowed
//!   Effect::Access(u64)     F8 before an Outside program: read what it holds, then `Desk::access`
//!   Effect::Given(u64)      Allow on the access sheet of this PID: send `given()` and `taken()`
//!   Effect::HandsOff        F10
//!   Desk::ask_list(id, pid, registry, outside: bool, lines: Lines<'_>) -> Option<Effect>
//!   Desk::access(pid, held: &[Held]) -> bool
//!   Desk::rows(&self) -> &[Row]     Desk::first(&self) -> usize     the open sheet
//!   Desk::rows_of(&self, id) -> &[Row]
//!   Desk::given(&self) -> impl Iterator<Item = Row>     Desk::taken(&self) -> impl Iterator<Item = u64>
//!   Desk::given_read(&mut self)     both were read: what waited behind the access sheet may open
//!   Desk::hands_off_done(&mut self, grants: u32)        Desk::notice(&self) -> Option<u32>
//!   Desk::set_mark(&mut self, mark: Mark)
//!   Desk::seen(&self, row: u32) -> Seen                 Desk::pid_of(&self, row: u32) -> Option<u64>
//!   Desk::control_start(&mut self, row: u32) -> Option<Effect>

use sk_desk::control::{Mark, Seen};
use sk_desk::copies::Copies;
use sk_desk::desk::{Bar, Desk, Effect, HANDS_OFF_MS};
use sk_desk::keys::KeyEvent;
use sk_desk::launcher::Front;
use sk_desk::prompt::{Focus, Held, Kind, Row, Sheet, Target};
use sk_desk::route::GUARD_MS;
use sk_ui::Rect;
use stillkey_abi::action::{READ, SEE, START, TYPE};
use stillkey_abi::assist::{LINES_MAX, LinesBuf};
use stillkey_abi::keys::{
    DOWN, ENTER, ESC, F8, F9, F10, F11, F12, RIGHT, SPACE, STATE_DOWN, STATE_REPEAT, STATE_UP, TAB, UP,
};
use stillkey_abi::launcher::{ASSIST_PROBE, ASSISTANT, FAULTER, IMPOSTER, NOTES, TICKER, WORKBENCH};
use stillkey_abi::msg::OUTCOME_GRANTED;

// Registry ids as a boot filesystem might give them.
const ID_NOTES: u32 = 4;
const ID_TICKER: u32 = 6;
const ID_FAULTER: u32 = 7;
const ID_WORKBENCH: u32 = 36;
const ID_IMPOSTER: u32 = 37;
const ID_ASSISTANT: u32 = 38;
const ID_PROBE: u32 = 39;

/// The PIDs: the Workbench, Notes, Ticker and the Assistant.
const BENCH: u64 = 4;
const NOTES_PID: u64 = 5;
const TICKER_PID: u64 = 6;
const HELPER: u64 = 9;

const WELCOME: &[u8] = b"/docs/welcome.txt";
const SHEET: Rect = Rect::new(320, 190, 640, 452);
const BAR_QUIET: &str = "SK:DESKTOP:BAR band=normal running=2 grants=0 crashes=0 asking=0 debug=0 app=-";
const BAR_ASKED: &str = "SK:DESKTOP:BAR band=trusted running=2 grants=0 crashes=0 asking=1 debug=0 app=assistant";
const LIST_LINES: [&str; 3] = [
    "SK:DESKTOP:LINE request=2 i=0 action=start target=notes tick=1",
    "SK:DESKTOP:LINE request=2 i=1 action=read target=/docs/welcome.txt tick=1",
    "SK:DESKTOP:LINE request=2 i=2 action=type target=notes tick=1",
];

fn event(key: u32, mods: u32, state: u32) -> KeyEvent {
    KeyEvent { key, mods, state }
}

fn down(key: u32) -> KeyEvent {
    event(key, 0, STATE_DOWN)
}

fn up(key: u32) -> KeyEvent {
    event(key, 0, STATE_UP)
}

/// A press and its release; what the press did.
fn tap(desk: &mut Desk, key: u32) -> Option<Effect> {
    let effect = desk.key(down(key));
    desk.key(up(key));
    effect
}

/// Presses that ask nothing of `desktop`.
fn taps(desk: &mut Desk, keys: &[u32]) {
    for key in keys {
        assert_eq!(tap(desk, *key), None, "{key:#x}");
    }
}

/// The desk when `init` has named the seven programs and the Workbench has its window.
fn started() -> Desk {
    let mut desk = Desk::new(false);
    for (id, row) in [
        (ID_NOTES, NOTES),
        (ID_TICKER, TICKER),
        (ID_FAULTER, FAULTER),
        (ID_WORKBENCH, WORKBENCH),
        (ID_IMPOSTER, IMPOSTER),
        (ID_ASSISTANT, ASSISTANT),
        (ID_PROBE, ASSIST_PROBE),
    ] {
        assert!(desk.entry(id, row));
    }
    assert!(desk.client(BENCH, ID_WORKBENCH));
    desk.set_sheet(SHEET);
    desk
}

/// The same with the Assistant started from the fifth row of the launcher, in front.
fn with_assistant() -> Desk {
    let mut desk = started();
    taps(&mut desk, &[DOWN; 4]);
    assert_eq!(tap(&mut desk, ENTER), Some(Effect::Start(ID_ASSISTANT)));
    assert!(desk.client(HELPER, ID_ASSISTANT));
    assert_eq!(desk.front(), Front::App(HELPER));
    desk
}

/// Notes first, then the Assistant, which is in front.
fn with_both() -> Desk {
    let mut desk = started();
    assert_eq!(tap(&mut desk, ENTER), Some(Effect::Start(ID_NOTES)));
    assert!(desk.client(NOTES_PID, ID_NOTES));
    assert!(desk.surface_asked(NOTES_PID));
    taps(&mut desk, &[F11, DOWN, DOWN, DOWN, DOWN]);
    assert_eq!(tap(&mut desk, ENTER), Some(Effect::Start(ID_ASSISTANT)));
    assert!(desk.client(HELPER, ID_ASSISTANT));
    assert_eq!(desk.front(), Front::App(HELPER));
    desk
}

fn list(rows: &[(u32, &[u8])]) -> LinesBuf {
    let mut buf = LinesBuf::new(LINES_MAX);
    for (action, target) in rows {
        assert!(buf.push(*action, target));
    }
    buf
}

/// Start Notes, read the welcome text, type in Notes.
fn three() -> LinesBuf {
    list(&[(START, b"notes"), (READ, WELCOME), (TYPE, b"notes")])
}

/// Every line that waits, as the budget lets them out.
fn lines(copies: &mut Copies) -> Vec<String> {
    let mut out = Vec::new();
    let mut now = 0;
    while !copies.is_empty() {
        while let Some(text) = copies.next(now) {
            out.push(text.as_str().to_string());
        }
        now += 1000;
    }
    out
}

/// What the next frame adds to the log.
fn frame(desk: &mut Desk, copies: &mut Copies) -> Vec<String> {
    desk.report(&Bar::default(), None, copies);
    lines(copies)
}

/// The sheet's frame is out and its guard has ended, at the time [`GUARD_MS`]. The lines so far are taken.
fn past_guard(desk: &mut Desk, copies: &mut Copies) {
    desk.report(&Bar::default(), None, copies);
    desk.guard_from(0, copies);
    desk.tick(GUARD_MS, copies);
    lines(copies);
}

/// The Assistant in front with its list 2 on an open sheet that takes keys.
fn answerable() -> (Desk, Copies) {
    let mut desk = with_assistant();
    assert_eq!(desk.ask_list(2, HELPER, ID_ASSISTANT, true, three().lines()), None);
    let mut copies = Copies::new("SK:DESKTOP");
    past_guard(&mut desk, &mut copies);
    (desk, copies)
}

fn sheet_line(request: u64, focus: &str) -> String {
    format!("SK:DESKTOP:SHEET request={request} pid=9 x=320 y=190 w=640 h=452 focus={focus}")
}

fn answer(allow: u8) -> Option<Effect> {
    Some(Effect::AnswerList { request_id: 2, allow })
}

// ---- The Outside row -------------------------------------------------------------

#[test]
fn the_row_of_an_outside_program_says_so_and_counts_its_grants() {
    let mut desk = started();
    let lines = frame(&mut desk, &mut Copies::new("SK:DESKTOP"));
    assert_eq!(
        lines[..6],
        [
            "SK:DESKTOP:ROW i=0 id=4 name=notes access=none state=stopped",
            "SK:DESKTOP:ROW i=1 id=6 name=ticker access=none state=stopped",
            "SK:DESKTOP:ROW i=2 id=7 name=faulter access=none state=stopped",
            "SK:DESKTOP:ROW i=3 id=36 name=workbench access=system state=running",
            "SK:DESKTOP:ROW i=4 id=38 name=assistant access=none state=stopped outside=1",
            // The probe and the imposter have no row.
            "SK:DESKTOP:LAUNCHER rows=5 sel=0 focus=list details=0 filter=0",
        ]
    );

    let mut desk = with_both();
    desk.set_files(NOTES_PID, 1);
    desk.set_files(HELPER, 2);
    taps(&mut desk, &[F11]);
    let lines = frame(&mut desk, &mut Copies::new("SK:DESKTOP"));
    assert_eq!(lines[0], "SK:DESKTOP:ROW i=0 id=4 name=notes access=files:1 state=running");
    // Every grant of an Outside program counts, whatever it is over.
    assert_eq!(lines[4], "SK:DESKTOP:ROW i=4 id=38 name=assistant access=grants:2 state=running outside=1");
}

// ---- A list -----------------------------------------------------------------------

#[test]
fn a_list_of_the_app_in_front_opens_its_sheet_and_the_frame_reports_every_row() {
    let mut desk = with_assistant();
    let mut copies = Copies::new("SK:DESKTOP");
    frame(&mut desk, &mut copies);
    let stamp = desk.stamp();
    assert_eq!(desk.ask_list(2, HELPER, ID_ASSISTANT, true, three().lines()), None);
    let open = desk.sheet().unwrap();
    assert_eq!((open.sheet, open.outside, open.focus), (Sheet::List, true, Focus::Deny));
    assert_eq!((open.request.id, open.request.pid, open.request.registry), (2, HELPER, ID_ASSISTANT));
    assert_eq!(desk.rows().len(), 3);
    assert_eq!(desk.rows()[2], Row { action: TYPE, target: Target::App(NOTES), tick: true, grant: 0 });
    assert_eq!(desk.asking(), 1);
    assert_ne!(desk.stamp(), stamp, "there is something to draw");

    let mut expected = vec![BAR_ASKED.to_string(), "SK:DESKTOP:PROMPT app=assistant lines=3 outside=1".to_string()];
    expected.extend(LIST_LINES.map(String::from));
    expected.push(sheet_line(2, "deny"));
    assert_eq!(frame(&mut desk, &mut copies), expected);
    // A frame that shows the same adds nothing.
    assert!(frame(&mut desk, &mut copies).is_empty());
}

#[test]
fn the_guard_holds_over_a_list_sheet_as_over_a_file_sheet() {
    let mut desk = with_assistant();
    let mut copies = Copies::new("SK:DESKTOP");
    assert_eq!(desk.ask_list(2, HELPER, ID_ASSISTANT, true, three().lines()), None);
    assert!(!desk.guard_pending(), "not before the sheet's frame is on the screen");
    frame(&mut desk, &mut copies);
    assert!(desk.guard_pending());
    desk.guard_from(1000, &mut copies);
    assert_eq!(lines(&mut copies), ["SK:DESKTOP:GUARD request=2 state=on"]);
    // What is pressed now does nothing: no focus moves, no tick, no answer.
    taps(&mut desk, &[RIGHT, ENTER, TAB, SPACE]);
    assert_eq!((desk.sheet().unwrap().focus, desk.rows().iter().all(|row| row.tick)), (Focus::Deny, true));
    desk.tick(1000 + GUARD_MS - 1, &mut copies);
    assert!(copies.is_empty());
    desk.tick(1000 + GUARD_MS, &mut copies);
    assert_eq!(lines(&mut copies), ["SK:DESKTOP:GUARD request=2 state=off dropped=4"]);
    taps(&mut desk, &[RIGHT]);
    assert_eq!(tap(&mut desk, ENTER), answer(0b111));
}

#[test]
fn the_keys_of_the_list_sheet_are_reported_as_they_change_it() {
    let (mut desk, mut copies) = answerable();
    for (keys, expected) in [
        (&[TAB][..], vec![sheet_line(2, "allow")]),
        (&[TAB][..], vec![sheet_line(2, "list:0")]),
        (&[SPACE][..], vec!["SK:DESKTOP:LINE request=2 i=0 action=start target=notes tick=0".to_string()]),
        (&[DOWN, DOWN][..], vec![sheet_line(2, "list:2")]),
        // Past the last row nothing moves, and nothing is said.
        (&[DOWN][..], vec![]),
        (
            &[SPACE, UP][..],
            vec!["SK:DESKTOP:LINE request=2 i=2 action=type target=notes tick=0".to_string(), sheet_line(2, "list:1")],
        ),
        // A tick that is set again before the next frame was never seen removed.
        (&[SPACE, SPACE][..], vec![]),
        (&[TAB][..], vec![sheet_line(2, "deny")]),
    ] {
        taps(&mut desk, keys);
        assert_eq!(frame(&mut desk, &mut copies), expected, "{keys:?}");
    }
    assert_eq!(desk.sheet().unwrap().request.id, 2, "none of them was an answer");
}

#[test]
fn allow_answers_with_a_bit_for_each_row_that_kept_its_tick() {
    let (mut desk, mut copies) = answerable();
    taps(&mut desk, &[TAB, TAB, SPACE, RIGHT]);
    assert_eq!(tap(&mut desk, ENTER), answer(0b110));
    assert_eq!((desk.sheet(), desk.asking()), (None, 0));
    // The rows stay to be read until `permd` says what became of them.
    assert_eq!(desk.rows_of(2).iter().map(|row| row.tick).collect::<Vec<_>>(), [false, true, true]);
    // The tick that was removed had no frame of its own, and a sheet that is gone has no rows.
    assert_eq!(frame(&mut desk, &mut copies), [BAR_QUIET, "SK:DESKTOP:CLOSED request=2 how=allow"]);
    desk.outcome(2, OUTCOME_GRANTED);
    assert!(desk.rows_of(2).is_empty());
    assert_eq!(frame(&mut desk, &mut copies), ["SK:DESKTOP:STRIP kind=allowed app=assistant path=-"]);
}

#[test]
fn deny_esc_and_allow_with_no_tick_left_answer_with_no_bit() {
    for keys in [&[ENTER][..], &[ESC], &[TAB, TAB, ESC], &[TAB, TAB, SPACE, DOWN, SPACE, DOWN, SPACE, RIGHT, ENTER]] {
        let (mut desk, mut copies) = answerable();
        let (last, before) = keys.split_last().unwrap();
        taps(&mut desk, before);
        assert_eq!(tap(&mut desk, *last), answer(0), "{keys:?}");
        assert_eq!((desk.sheet(), desk.asking(), desk.rows_of(2).len()), (None, 0, 0));
        let said = frame(&mut desk, &mut copies);
        assert!(said.contains(&"SK:DESKTOP:CLOSED request=2 how=deny".to_string()), "{said:?}");
        assert_eq!(said.last().map(String::as_str), Some("SK:DESKTOP:STRIP kind=denied app=assistant path=-"));
    }
}

#[test]
fn a_list_that_was_allowed_and_could_not_be_granted_whole_says_so() {
    let (mut desk, mut copies) = answerable();
    taps(&mut desk, &[RIGHT]);
    assert_eq!(tap(&mut desk, ENTER), answer(0b111));
    frame(&mut desk, &mut copies);
    // `permd` takes it back: a line could not be served, or a grant could not be made.
    desk.cancel(2);
    // It is not the strip of a window that could not be made, which has no path either.
    assert_eq!(desk.strip().map(|strip| (strip.kind, strip.registry)), Some((Kind::NotAll, ID_ASSISTANT)));
    assert_eq!(frame(&mut desk, &mut copies), ["SK:DESKTOP:STRIP kind=failed app=assistant path=-"]);
    assert!(desk.rows_of(2).is_empty());

    // The same when the channel the list came from is gone.
    let (mut desk, _) = answerable();
    taps(&mut desk, &[RIGHT]);
    assert_eq!(tap(&mut desk, ENTER), answer(0b111));
    desk.reset();
    assert_eq!(desk.strip().map(|strip| strip.kind), Some(Kind::NotAll));
    // A request of one file keeps its own words.
    let mut desk = with_both();
    taps(&mut desk, &[F9]);
    assert_eq!(desk.ask(1, NOTES_PID, ID_NOTES, READ, WELCOME), None);
    past_guard(&mut desk, &mut Copies::new("SK:DESKTOP"));
    taps(&mut desk, &[RIGHT]);
    assert_eq!(tap(&mut desk, ENTER), Some(Effect::Answer { request_id: 1, allow: true }));
    desk.cancel(1);
    assert_eq!(desk.strip().map(|strip| strip.kind), Some(Kind::Failed));
}

#[test]
fn a_request_names_who_asked_until_its_result_is_known() {
    let (mut desk, _) = answerable();
    assert_eq!(desk.asker_of(2), Some((HELPER, ID_ASSISTANT)));
    assert_eq!(desk.asker_of(3), None);
    taps(&mut desk, &[RIGHT]);
    assert_eq!(tap(&mut desk, ENTER), answer(0b111));
    // It is allowed: the control channels of its rows are made for this program.
    assert_eq!(desk.asker_of(2), Some((HELPER, ID_ASSISTANT)));
    desk.outcome(2, OUTCOME_GRANTED);
    assert_eq!(desk.asker_of(2), None);
}

#[test]
fn a_tick_of_the_access_sheet_that_cannot_be_served_gets_the_strip_of_a_list() {
    let mut desk = with_both();
    desk.unserved(HELPER);
    assert_eq!(desk.strip().map(|strip| (strip.kind, strip.registry)), Some((Kind::NotAll, ID_ASSISTANT)));
    assert_eq!(desk.strip().map(|strip| strip.path.is_empty()), Some(true));
    // A program that has no tile has no name to say it with.
    let mut desk = with_both();
    desk.unserved(77);
    assert_eq!(desk.strip(), None);
}

#[test]
fn a_list_a_sheet_cannot_show_whole_is_denied_at_once() {
    let denied = |id| Some(Effect::AnswerList { request_id: id, allow: 0 });
    let mut desk = with_assistant();
    let bad: [&[(u32, &[u8])]; 7] = [
        // No row.
        &[],
        // A name the registry does not have.
        &[(START, b"notes"), (TYPE, b"nobody")],
        // A program nothing can be delegated over.
        &[(TYPE, b"workbench")],
        &[(SEE, b"assistant")],
        // A path that is none.
        &[(READ, b"/docs/../secret.txt"), (START, b"notes")],
        &[(READ, b"notes")],
        // An action without a word.
        &[(6, b"notes")],
    ];
    for (id, rows) in (10..).zip(bad) {
        assert_eq!(desk.ask_list(id, HELPER, ID_ASSISTANT, true, list(rows).lines()), denied(id), "{id}");
        assert_eq!((desk.sheet(), desk.asking()), (None, 0));
    }
    // An app whose image this boot filesystem does not have: `init` named no Ticker.
    let mut desk = Desk::new(false);
    for (id, row) in [(ID_NOTES, NOTES), (ID_WORKBENCH, WORKBENCH), (ID_ASSISTANT, ASSISTANT)] {
        assert!(desk.entry(id, row));
    }
    assert!(desk.client(HELPER, ID_ASSISTANT));
    assert_eq!(desk.ask_list(3, HELPER, ID_ASSISTANT, true, list(&[(SEE, b"ticker")]).lines()), denied(3));
    assert_eq!(desk.ask_list(4, HELPER, ID_ASSISTANT, true, list(&[(SEE, b"notes")]).lines()), None);
    // A number that is known already ends both, as with a request.
    assert_eq!(desk.ask_list(4, HELPER, ID_ASSISTANT, true, list(&[(SEE, b"notes")]).lines()), denied(4));
    assert_eq!(desk.asking(), 0);
}

#[test]
fn a_list_waits_until_its_app_is_in_front() {
    let mut desk = with_both();
    taps(&mut desk, &[F9]);
    assert_eq!(desk.front(), Front::App(NOTES_PID));
    assert_eq!(desk.ask_list(2, HELPER, ID_ASSISTANT, true, three().lines()), None);
    assert_eq!((desk.sheet(), desk.asking()), (None, 1));
    // Notes gets its keys meanwhile.
    assert_eq!(desk.key(down(ENTER)), Some(Effect::Key(NOTES_PID, down(ENTER))));
    desk.key(up(ENTER));
    taps(&mut desk, &[F9]);
    assert_eq!(desk.front(), Front::App(HELPER));
    assert_eq!(desk.sheet().map(|open| (open.sheet, open.request.id)), Some((Sheet::List, 2)));
    // And leaves the screen with its app, to wait again with every tick set.
    taps(&mut desk, &[F11]);
    assert_eq!((desk.sheet(), desk.asking()), (None, 1));
}

// ---- F8, the access sheet -------------------------------------------------------------

/// What the Assistant holds: Type in Notes and the welcome text.
fn held() -> [Held<'static>; 2] {
    [
        Held { id: 3, action: TYPE, target: b"app:notes", active: true },
        Held { id: 4, action: READ, target: WELCOME, active: true },
    ]
}

/// The access sheet of the Assistant, open and past its guard.
fn access() -> (Desk, Copies) {
    let mut desk = with_both();
    assert_eq!(tap(&mut desk, F8), Some(Effect::Access(HELPER)));
    assert!(desk.access(HELPER, &held()));
    let mut copies = Copies::new("SK:DESKTOP");
    past_guard(&mut desk, &mut copies);
    (desk, copies)
}

#[test]
fn f8_before_an_outside_program_asks_what_it_holds_and_the_sheet_opens_when_that_is_known() {
    let mut desk = with_both();
    let mut copies = Copies::new("SK:DESKTOP");
    frame(&mut desk, &mut copies);
    assert_eq!(desk.key(down(F8)), Some(Effect::Access(HELPER)));
    assert_eq!(desk.key(event(F8, 0, STATE_REPEAT)), None);
    assert_eq!(desk.key(up(F8)), None);
    assert_eq!(desk.sheet(), None, "not before what it holds was read");
    assert!(desk.access(HELPER, &held()));
    let open = desk.sheet().unwrap();
    assert_eq!((open.sheet, open.outside, open.focus), (Sheet::Access, true, Focus::Deny));
    assert_eq!((open.request.id, open.request.pid, open.request.registry), (0, HELPER, ID_ASSISTANT));
    // Four rows for each of the three apps, and the text.
    assert_eq!((desk.rows().len(), desk.first(), desk.asking()), (13, 0, 0));

    let said = frame(&mut desk, &mut copies);
    assert_eq!(said.len(), 15);
    assert_eq!(said[0], "SK:DESKTOP:BAR band=trusted running=3 grants=0 crashes=0 asking=0 debug=0 app=assistant");
    assert_eq!(said[1], "SK:DESKTOP:PROMPT app=assistant lines=13 outside=1 access=1");
    // The twelve rows that are on the screen.
    assert_eq!(said[2], "SK:DESKTOP:LINE request=0 i=0 action=start target=notes tick=0");
    assert_eq!(said[4], "SK:DESKTOP:LINE request=0 i=2 action=type target=notes tick=1");
    assert_eq!(said[9], "SK:DESKTOP:LINE request=0 i=7 action=end target=ticker tick=0");
    assert_eq!(said[13], "SK:DESKTOP:LINE request=0 i=11 action=end target=faulter tick=0");
    assert_eq!(said[14], sheet_line(0, "deny"));
    // It has its guard as every sheet has.
    assert!(desk.guard_pending());
    desk.guard_from(0, &mut copies);
    assert_eq!(lines(&mut copies), ["SK:DESKTOP:GUARD request=0 state=on"]);
}

#[test]
fn a_row_of_the_access_sheet_has_its_line_when_it_comes_on_the_screen() {
    let (mut desk, mut copies) = access();
    taps(&mut desk, &[TAB, TAB]);
    taps(&mut desk, &[DOWN; 11]);
    assert_eq!(frame(&mut desk, &mut copies), [sheet_line(0, "list:11")]);
    taps(&mut desk, &[DOWN]);
    assert_eq!(desk.first(), 1);
    assert_eq!(
        frame(&mut desk, &mut copies),
        [
            "SK:DESKTOP:LINE request=0 i=12 action=read target=/docs/welcome.txt tick=1".to_string(),
            sheet_line(0, "list:12")
        ]
    );
    // And again when it comes back.
    taps(&mut desk, &[UP; 12]);
    assert_eq!(
        frame(&mut desk, &mut copies),
        ["SK:DESKTOP:LINE request=0 i=0 action=start target=notes tick=0".to_string(), sheet_line(0, "list:0")]
    );
}

#[test]
fn f8_does_nothing_elsewhere_and_no_program_is_sent_it() {
    // Before a program that is not Outside.
    let mut desk = with_both();
    taps(&mut desk, &[F9]);
    assert_eq!(desk.front(), Front::App(NOTES_PID));
    for mods in 0..8 {
        for state in [STATE_DOWN, STATE_REPEAT, STATE_UP] {
            assert_eq!(desk.key(event(F8, mods, state)), None, "{mods} {state}");
        }
    }
    // On the launcher and under the Workbench.
    taps(&mut desk, &[F11, F8, F12, F8]);
    assert_eq!((desk.front(), desk.sheet()), (Front::Workbench, None));
    // With a sheet open, its own or another.
    let (mut desk, _) = answerable();
    taps(&mut desk, &[F8]);
    assert_eq!(desk.sheet().map(|open| open.sheet), Some(Sheet::List));
    let (mut desk, _) = access();
    taps(&mut desk, &[F8]);
    assert_eq!(desk.sheet().map(|open| open.sheet), Some(Sheet::Access));
}

#[test]
fn what_a_program_holds_comes_too_late_when_it_is_in_front_no_more() {
    let mut desk = with_both();
    assert_eq!(tap(&mut desk, F8), Some(Effect::Access(HELPER)));
    taps(&mut desk, &[F9]);
    assert!(!desk.access(HELPER, &held()));
    assert_eq!(desk.sheet(), None);
    // Nor for a program that is not Outside, or that nobody knows.
    assert!(!desk.access(NOTES_PID, &held()));
    assert!(!desk.access(77, &held()));
    // Nor over a sheet that opened meanwhile.
    taps(&mut desk, &[F9]);
    assert_eq!(tap(&mut desk, F8), Some(Effect::Access(HELPER)));
    assert_eq!(desk.ask_list(2, HELPER, ID_ASSISTANT, true, three().lines()), None);
    assert!(!desk.access(HELPER, &held()));
    assert_eq!(desk.sheet().map(|open| open.sheet), Some(Sheet::List));
}

#[test]
fn allow_on_the_access_sheet_says_whose_grants_change_and_deny_says_nothing() {
    let (mut desk, mut copies) = access();
    // Start Notes is ticked, Type in Notes unticked.
    taps(&mut desk, &[TAB, TAB, SPACE, DOWN, DOWN, SPACE, RIGHT]);
    assert_eq!(tap(&mut desk, ENTER), Some(Effect::Given(HELPER)));
    assert_eq!(
        desk.given().collect::<Vec<_>>(),
        [Row { action: START, target: Target::App(NOTES), tick: true, grant: 0 }]
    );
    assert_eq!(desk.taken().collect::<Vec<_>>(), [3]);
    desk.given_read();
    let said = frame(&mut desk, &mut copies);
    assert_eq!(said.last().map(String::as_str), Some("SK:DESKTOP:CLOSED request=0 how=allow"));
    assert!(
        !said.iter().any(|line| line.contains("STRIP")),
        "what became of it is in the Workbench and on the next sheet"
    );

    for keys in [&[ESC][..], &[ENTER], &[TAB, TAB, SPACE, ESC]] {
        let (mut desk, mut copies) = access();
        taps(&mut desk, keys);
        assert_eq!(desk.sheet(), None, "{keys:?}");
        assert_eq!((desk.given().count(), desk.taken().count()), (0, 0));
        let said = frame(&mut desk, &mut copies);
        assert_eq!(said.last().map(String::as_str), Some("SK:DESKTOP:CLOSED request=0 how=deny"));
    }
}

#[test]
fn what_was_applied_is_there_to_read_when_a_list_waits_behind_the_sheet() {
    let (mut desk, mut copies) = access();
    assert_eq!(desk.ask_list(2, HELPER, ID_ASSISTANT, true, three().lines()), None);
    taps(&mut desk, &[TAB, TAB, SPACE, DOWN, DOWN, SPACE, RIGHT]);
    assert_eq!(desk.key(down(ENTER)), Some(Effect::Given(HELPER)));
    let start = Row { action: START, target: Target::App(NOTES), tick: true, grant: 0 };
    assert_eq!(desk.given().collect::<Vec<_>>(), [start]);
    assert_eq!(desk.taken().collect::<Vec<_>>(), [3]);
    // Once that is read, and with no key more, the list that waited has its sheet, with a guard of its own.
    desk.given_read();
    let open = desk.sheet().unwrap();
    assert_eq!((open.sheet, open.request.id, open.focus), (Sheet::List, 2, Focus::Deny));
    assert_eq!((desk.rows().len(), desk.asking()), (3, 1));
    assert_eq!(desk.key(up(ENTER)), None);
    assert!(frame(&mut desk, &mut copies).contains(&"SK:DESKTOP:CLOSED request=0 how=allow".to_string()));
    assert!(desk.guard_pending());
}

#[test]
fn the_access_sheet_leaves_with_its_app_and_does_not_come_back() {
    let (mut desk, mut copies) = access();
    taps(&mut desk, &[TAB, TAB, SPACE, F11]);
    assert_eq!((desk.front(), desk.sheet()), (Front::Launcher, None));
    assert!(frame(&mut desk, &mut copies).contains(&"SK:DESKTOP:CLOSED request=0 how=covered".to_string()));
    taps(&mut desk, &[F9]);
    taps(&mut desk, &[F9]);
    assert_eq!((desk.front(), desk.sheet()), (Front::App(HELPER), None));
    assert_eq!((desk.given().count(), desk.taken().count()), (0, 0));
}

// ---- F10, hands off ------------------------------------------------------------------------

#[test]
fn f10_is_hands_off_wherever_it_is_pressed_and_no_program_is_sent_it() {
    let mut desk = with_both();
    for go in [&[][..], &[F9], &[F11], &[F12]] {
        taps(&mut desk, go);
        assert_eq!(desk.key(down(F10)), Some(Effect::HandsOff), "{:?}", desk.front());
        // Held, it is one press.
        assert_eq!(desk.key(event(F10, 0, STATE_REPEAT)), None);
        assert_eq!(desk.key(up(F10)), None);
    }
    // With any modifier.
    for mods in 1..8 {
        assert_eq!(desk.key(event(F10, mods, STATE_DOWN)), Some(Effect::HandsOff));
        assert_eq!(desk.key(event(F10, mods, STATE_UP)), None);
    }
}

#[test]
fn hands_off_closes_a_list_sheet_as_denied_also_under_its_guard() {
    let mut desk = with_assistant();
    let mut copies = Copies::new("SK:DESKTOP");
    assert_eq!(desk.ask_list(2, HELPER, ID_ASSISTANT, true, three().lines()), None);
    frame(&mut desk, &mut copies);
    desk.guard_from(0, &mut copies);
    lines(&mut copies);
    assert_eq!(tap(&mut desk, F10), Some(Effect::HandsOff));
    // `permd` refuses the list itself when it is told: no answer goes.
    assert_eq!((desk.sheet(), desk.asking(), desk.rows_of(2).len()), (None, 0, 0));
    let said = frame(&mut desk, &mut copies);
    assert_eq!(said, [BAR_QUIET, "SK:DESKTOP:CLOSED request=2 how=deny"]);
    // The keys go to the app again, and the guard that was running ends with its sheet.
    assert_eq!(desk.key(down(ENTER)), Some(Effect::Key(HELPER, down(ENTER))));
    desk.tick(GUARD_MS, &mut copies);
    assert!(copies.is_empty());
}

#[test]
fn hands_off_closes_the_access_sheet_and_forgets_the_lists_that_wait_behind() {
    let (mut desk, mut copies) = access();
    taps(&mut desk, &[TAB, TAB, SPACE]);
    assert_eq!(tap(&mut desk, F10), Some(Effect::HandsOff));
    assert_eq!((desk.sheet(), desk.given().count(), desk.taken().count()), (None, 0, 0));
    assert!(frame(&mut desk, &mut copies).contains(&"SK:DESKTOP:CLOSED request=0 how=deny".to_string()));

    let mut desk = with_both();
    taps(&mut desk, &[F9]);
    assert_eq!(desk.ask_list(2, HELPER, ID_ASSISTANT, true, three().lines()), None);
    assert_eq!(desk.asking(), 1);
    assert_eq!(tap(&mut desk, F10), Some(Effect::HandsOff));
    assert_eq!(desk.asking(), 0);
    taps(&mut desk, &[F9]);
    assert_eq!((desk.front(), desk.sheet()), (Front::App(HELPER), None));
}

#[test]
fn hands_off_leaves_the_file_sheet_of_an_app_that_is_not_outside() {
    let mut desk = with_both();
    taps(&mut desk, &[F9]);
    assert_eq!(desk.ask(1, NOTES_PID, ID_NOTES, READ, WELCOME), None);
    let open = desk.sheet().unwrap();
    assert_eq!(tap(&mut desk, F10), Some(Effect::HandsOff));
    assert_eq!(desk.sheet(), Some(open));
    assert_eq!(desk.asking(), 1);
}

#[test]
fn the_bar_says_for_two_seconds_how_many_grants_ended() {
    let mut desk = with_assistant();
    let mut copies = Copies::new("SK:DESKTOP");
    frame(&mut desk, &mut copies);
    assert_eq!((desk.notice(), desk.wake()), (None, None));
    desk.at(5000);
    let stamp = desk.stamp();
    desk.hands_off_done(3);
    assert_eq!(desk.notice(), Some(3));
    assert_ne!(desk.stamp(), stamp, "there is something to draw");
    assert_eq!(frame(&mut desk, &mut copies), ["SK:DESKTOP:HANDSOFF grants=3"]);
    assert_eq!(desk.wake(), Some(5000 + HANDS_OFF_MS));
    desk.tick(5000 + HANDS_OFF_MS - 1, &mut copies);
    assert_eq!(desk.notice(), Some(3));
    let stamp = desk.stamp();
    desk.tick(5000 + HANDS_OFF_MS, &mut copies);
    assert_eq!((desk.notice(), desk.wake()), (None, None));
    assert_ne!(desk.stamp(), stamp);
    // None ended: the bar says that too, and each time has its line.
    desk.hands_off_done(0);
    assert_eq!(desk.notice(), Some(0));
    assert_eq!(frame(&mut desk, &mut copies), ["SK:DESKTOP:HANDSOFF grants=0"]);
    desk.hands_off_done(0);
    assert_eq!(frame(&mut desk, &mut copies), ["SK:DESKTOP:HANDSOFF grants=0"]);
    // Under the Workbench, which has the whole screen, the line is written all the same.
    taps(&mut desk, &[F12]);
    frame(&mut desk, &mut copies);
    desk.hands_off_done(1);
    assert_eq!(frame(&mut desk, &mut copies), ["SK:DESKTOP:HANDSOFF grants=1"]);
}

// ---- The mark ---------------------------------------------------------------------------------

#[test]
fn the_bar_names_at_most_two_apps_that_can_be_acted_on_and_counts_the_rest() {
    let mut desk = with_assistant();
    let mut copies = Copies::new("SK:DESKTOP");
    assert_eq!(frame(&mut desk, &mut copies).iter().filter(|line| line.contains("controls=")).count(), 0);
    for (mark, end) in [
        (Mark { rows: [NOTES, 0], shown: 1, more: 0 }, " controls=notes"),
        (Mark { rows: [TICKER, NOTES], shown: 2, more: 0 }, " controls=ticker,notes"),
        (Mark { rows: [TICKER, NOTES], shown: 2, more: 3 }, " controls=ticker,notes+3"),
        (Mark { rows: [0; 2], shown: 0, more: 0 }, ""),
    ] {
        desk.set_mark(mark);
        assert_eq!(frame(&mut desk, &mut copies), [format!("{BAR_QUIET}{end}")], "{mark:?}");
    }
    // The same mark again is no line and nothing to draw.
    let stamp = desk.stamp();
    desk.set_mark(Mark { rows: [0; 2], shown: 0, more: 0 });
    assert_eq!(desk.stamp(), stamp);
    desk.set_mark(Mark { rows: [NOTES, 0], shown: 1, more: 0 });
    assert_ne!(desk.stamp(), stamp);
    frame(&mut desk, &mut copies);
    // With a sheet open the trusted band has the mark too.
    assert_eq!(desk.ask_list(2, HELPER, ID_ASSISTANT, true, three().lines()), None);
    assert_eq!(frame(&mut desk, &mut copies)[0], format!("{BAR_ASKED} controls=notes"));
}

// ---- What the control service sees and starts ------------------------------------------------------

#[test]
fn the_control_service_sees_whether_a_sheet_is_open_and_whether_the_app_runs_and_has_its_window() {
    let mut desk = with_both();
    let quiet = Seen { sheet: false, running: true, window: true };
    assert_eq!((desk.seen(NOTES), desk.pid_of(NOTES)), (quiet, Some(NOTES_PID)));
    let stopped = Seen { sheet: false, running: false, window: false };
    assert_eq!((desk.seen(TICKER), desk.pid_of(TICKER)), (stopped, None));
    // A program that has not asked for its surface has no window to type in.
    assert!(desk.client(TICKER_PID, ID_TICKER));
    assert_eq!(desk.seen(TICKER), Seen { sheet: false, running: true, window: false });
    assert!(desk.surface_asked(TICKER_PID));
    assert_eq!((desk.seen(TICKER), desk.pid_of(TICKER)), (quiet, Some(TICKER_PID)));
    // One that crashed runs no more.
    desk.gone(TICKER_PID, true);
    assert_eq!((desk.seen(TICKER), desk.pid_of(TICKER)), (stopped, None));
    // A sheet, of any kind and also under its guard, is seen for every app.
    assert_eq!(desk.ask_list(2, HELPER, ID_ASSISTANT, true, three().lines()), None);
    assert_eq!(desk.seen(NOTES), Seen { sheet: true, ..quiet });
    assert_eq!(desk.seen(TICKER), Seen { sheet: true, ..stopped });
    // It is seen as well when its guard is over and it takes the keys of the person.
    past_guard(&mut desk, &mut Copies::new("SK:DESKTOP"));
    assert_eq!(desk.seen(NOTES), Seen { sheet: true, ..quiet });
    // A row the registry or this boot does not have.
    assert_eq!((desk.seen(99), desk.pid_of(99)), (Seen { sheet: true, ..stopped }, None));
}

#[test]
fn a_start_through_a_delegation_is_the_launcher_s_own_and_does_not_come_to_the_front() {
    let mut desk = with_assistant();
    assert_eq!(desk.control_start(TICKER), Some(Effect::Start(ID_TICKER)));
    // It is starting: nothing is asked a second time.
    assert_eq!(desk.control_start(TICKER), None);
    taps(&mut desk, &[F11]);
    let said = frame(&mut desk, &mut Copies::new("SK:DESKTOP"));
    assert_eq!(said[1], "SK:DESKTOP:ROW i=1 id=6 name=ticker access=none state=starting");
    // Its window comes while the launcher is in front, and the launcher stays there.
    assert!(desk.client(TICKER_PID, ID_TICKER));
    assert_eq!(desk.front(), Front::Launcher);
    // An app that runs is not started again, and neither is what `init` would not start.
    assert_eq!(desk.control_start(TICKER), None);
    assert_eq!(desk.control_start(WORKBENCH), None);
    assert_eq!(desk.control_start(IMPOSTER), None);
    assert_eq!(desk.control_start(99), None);
}

#[test]
fn a_person_who_asks_for_an_app_that_is_starting_quietly_gets_it_in_front() {
    let mut desk = with_assistant();
    assert_eq!(desk.control_start(TICKER), Some(Effect::Start(ID_TICKER)));
    taps(&mut desk, &[F11, UP, UP, UP]);
    assert_eq!(desk.launcher().selected(), 1);
    // `init` is not asked twice; the Enter is remembered.
    assert_eq!(tap(&mut desk, ENTER), None);
    assert!(desk.client(TICKER_PID, ID_TICKER));
    assert_eq!(desk.front(), Front::App(TICKER_PID));
}

#[test]
fn a_quiet_start_that_failed_can_be_asked_again() {
    let mut desk = with_assistant();
    assert_eq!(desk.control_start(FAULTER), Some(Effect::Start(ID_FAULTER)));
    desk.start_failed(ID_FAULTER);
    assert_eq!(desk.control_start(FAULTER), Some(Effect::Start(ID_FAULTER)));
    // An app that crashed is started as one that stopped.
    assert!(desk.client(7, ID_FAULTER));
    desk.gone(7, true);
    assert_eq!(desk.control_start(FAULTER), Some(Effect::Start(ID_FAULTER)));
}
