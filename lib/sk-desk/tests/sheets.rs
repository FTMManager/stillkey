//! The list sheet and the access sheet (docs/13 section 8.6): the rows of a
//! request with a tick each, and what a program holds with a tick where a
//! grant is active. They wait, show and close as the file sheet of stage 4a
//! does, in the same queue.
//!
//! The API these tests ask for, in `sk_desk::prompt` beside what is there:
//!
//!   pub const ROWS_SHOWN: usize = 12;     rows of a sheet on the screen at once
//!   pub const ACCESS_MAX: usize = 32;     rows of the access sheet
//!   pub enum Sheet { File, List, Access }
//!   pub enum Target { App(u32), File(Path) }          App: the row of the registry
//!   pub struct Row { pub action: u32, pub target: Target, pub tick: bool, pub grant: u64 }
//!   Row::of(action, target: &[u8]) -> Option<Row>      tick set, no grant
//!   Row::text(&self) -> &str                           the process name or the path
//!   pub enum Focus { Deny, Allow, List(usize) }
//!   Open { serial, request, focus, sheet: Sheet, outside: bool }
//!   pub struct Held<'a> { pub id: u64, pub action: u32, pub target: &'a [u8], pub active: bool }
//!   Prompt::ask_list(id, pid, registry, outside, rows: &[Row]) -> bool
//!   Prompt::access(pid, registry, apps: &[u32], held: &[Held]) -> bool
//!   Prompt::rows(&self) -> &[Row]         the rows of the open sheet; none for a file sheet
//!   Prompt::first(&self) -> usize         the first row that is on the screen
//!   Prompt::rows_of(&self, id) -> &[Row]  the rows of a list that is kept
//!   Prompt::allowed(&self, id) -> u8      a bit for each row of an allowed list whose tick was set
//!   Prompt::given(&self) -> impl Iterator<Item = Row>     after Allow on the access sheet
//!   Prompt::taken(&self) -> impl Iterator<Item = u64>
//!   Prompt::hands_off(&mut self) -> u32   the lists that waited and are forgotten
//!
//! The request of a list has no action and no path of its own (`action` 0
//! and an empty `path`); that of the access sheet has the number 0 too.

use sk_desk::prompt::{ACCESS_MAX, Focus, Held, How, Prompt, REQUESTS_MAX, ROWS_SHOWN, Request, Row, Sheet, Target};
use stillkey_abi::action::{END, READ, SEE, START, TYPE};
use stillkey_abi::assist::LINES_MAX;
use stillkey_abi::keys::{DOWN, ENTER, ESC, LEFT, RIGHT, SPACE, TAB, UP};
use stillkey_abi::launcher::{FAULTER, NOTES, TICKER};

const WELCOME: &[u8] = b"/docs/welcome.txt";
const OLD: &[u8] = b"/docs/old.txt";
/// The registry id of the Assistant, as a boot filesystem might give it.
const ID_ASSISTANT: u32 = 38;
/// Its PID.
const ASSISTANT: u64 = 9;

fn app(action: u32, row: u32) -> Row {
    Row { action, target: Target::App(row), tick: true, grant: 0 }
}

fn file(path: &[u8]) -> Row {
    Row::of(READ, path).expect("a path a sheet can show")
}

/// The three rows of the list 2.
fn three() -> [Row; 3] {
    [app(START, NOTES), file(WELCOME), app(TYPE, NOTES)]
}

/// A queue with the file request 1 of the program 5 and the list 2 of the Assistant.
fn waiting() -> Prompt {
    let mut prompt = Prompt::new();
    assert!(prompt.ask(Request::of(1, 5, 4, READ, WELCOME).unwrap()));
    assert!(prompt.ask_list(2, ASSISTANT, ID_ASSISTANT, true, &three()));
    prompt
}

/// The same with the sheet of the list open.
fn shown() -> Prompt {
    let mut prompt = waiting();
    assert!(prompt.show(ASSISTANT));
    prompt
}

fn focus(prompt: &Prompt) -> Focus {
    prompt.open().expect("a sheet").focus
}

fn ticks(prompt: &Prompt) -> Vec<bool> {
    prompt.rows().iter().map(|row| row.tick).collect()
}

/// Presses that answer nothing.
fn press(prompt: &mut Prompt, keys: &[u32]) {
    for key in keys {
        assert_eq!(prompt.key(*key), None, "{key:#x}");
    }
}

// ---- A row -----------------------------------------------------------------

#[test]
fn a_row_is_an_action_on_an_app_that_can_be_delegated_or_the_read_of_a_path() {
    let row = Row::of(TYPE, b"notes").unwrap();
    assert_eq!(row, Row { action: TYPE, target: Target::App(NOTES), tick: true, grant: 0 });
    assert_eq!(row.text(), "notes");
    for (action, name, at) in [(START, "ticker", TICKER), (SEE, "faulter", FAULTER), (END, "notes", NOTES)] {
        assert_eq!(Row::of(action, name.as_bytes()), Some(app(action, at)));
    }
    let row = Row::of(READ, WELCOME).unwrap();
    assert_eq!((row.action, row.tick, row.grant, row.text()), (READ, true, 0, "/docs/welcome.txt"));
    assert!(matches!(row.target, Target::File(path) if path.as_str() == "/docs/welcome.txt"));
}

#[test]
fn a_row_a_sheet_could_not_show_as_it_is_is_none() {
    let bad: [(u32, &[u8]); 16] = [
        (TYPE, b"nobody"),
        (TYPE, b""),
        // The name a person reads is not the name of the process.
        (TYPE, b"Notes"),
        (TYPE, b"notes "),
        (TYPE, b"notes\0"),
        (TYPE, b"/docs/welcome.txt"),
        // Programs the registry names and nothing can be delegated over.
        (TYPE, b"workbench"),
        (START, b"imposter"),
        (SEE, b"assistant"),
        (END, b"assist-probe"),
        (READ, b"notes"),
        (READ, b"docs/welcome.txt"),
        (READ, b"/docs/../secret.txt"),
        (READ, b"/docs/wel come.txt"),
        // An action that has no word.
        (0, b"notes"),
        (6, b"notes"),
    ];
    for (action, target) in bad {
        assert_eq!(Row::of(action, target), None, "{action} {:?}", String::from_utf8_lossy(target));
    }
}

// ---- The list sheet ----------------------------------------------------------

#[test]
fn a_list_waits_among_the_requests_and_no_sheet_opens_by_itself() {
    let prompt = waiting();
    assert_eq!(prompt.open(), None);
    assert_eq!((prompt.asking(), prompt.waiting_of(5), prompt.waiting_of(ASSISTANT)), (2, 1, 1));
    assert_eq!(prompt.rows_of(2), three());
    // A file request has no rows, and neither has a number nobody knows.
    assert!(prompt.rows_of(1).is_empty() && prompt.rows_of(99).is_empty());
    assert!(prompt.rows().is_empty());
}

#[test]
fn the_sheet_of_a_list_has_its_rows_each_with_its_tick_set_and_the_focus_on_deny() {
    let mut prompt = waiting();
    assert!(prompt.show(ASSISTANT));
    let open = prompt.open().unwrap();
    assert_eq!((open.sheet, open.outside, open.focus), (Sheet::List, true, Focus::Deny));
    assert_eq!((open.request.id, open.request.pid, open.request.registry), (2, ASSISTANT, ID_ASSISTANT));
    assert_eq!((open.request.action, open.request.path.is_empty()), (0, true));
    assert_eq!(prompt.rows(), three());
    assert_eq!(prompt.first(), 0);
    // One sheet at a time, whatever it asks.
    assert!(!prompt.show(5));
    prompt.cover();
    assert!(prompt.show(5));
    let open = prompt.open().unwrap();
    assert_eq!((open.sheet, open.outside, open.request.id), (Sheet::File, false, 1));
    assert!(prompt.rows().is_empty());
}

#[test]
fn a_list_that_is_not_outside_s_says_so() {
    let mut prompt = Prompt::new();
    assert!(prompt.ask_list(7, 5, 4, false, &[file(WELCOME)]));
    assert!(prompt.show(5));
    let open = prompt.open().unwrap();
    assert_eq!((open.sheet, open.outside), (Sheet::List, false));
}

#[test]
fn a_list_without_a_row_or_with_more_than_eight_is_not_kept() {
    let mut prompt = Prompt::new();
    assert!(!prompt.ask_list(1, ASSISTANT, ID_ASSISTANT, true, &[]));
    let nine = [app(SEE, NOTES); LINES_MAX + 1];
    assert!(!prompt.ask_list(1, ASSISTANT, ID_ASSISTANT, true, &nine));
    assert_eq!(prompt.asking(), 0);
    assert!(prompt.ask_list(1, ASSISTANT, ID_ASSISTANT, true, &nine[..LINES_MAX]));
    assert_eq!(prompt.rows_of(1).len(), 8);
}

#[test]
fn every_row_comes_to_the_sheet_ticked_whatever_was_sent() {
    let mut prompt = Prompt::new();
    let sent = [Row { tick: false, grant: 77, ..app(TYPE, NOTES) }];
    assert!(prompt.ask_list(1, ASSISTANT, ID_ASSISTANT, true, &sent));
    assert_eq!(prompt.rows_of(1), [app(TYPE, NOTES)], "a request has no tick removed and no grant yet");
}

#[test]
fn lists_and_requests_share_the_sixteen_places_and_the_numbers() {
    let mut prompt = Prompt::new();
    for id in 0..REQUESTS_MAX as u64 {
        if id % 2 == 0 {
            assert!(prompt.ask(Request::of(id + 1, 5 + id, 4, READ, WELCOME).unwrap()));
        } else {
            assert!(prompt.ask_list(id + 1, 5 + id, ID_ASSISTANT, true, &three()));
        }
    }
    assert!(!prompt.ask_list(99, 5, ID_ASSISTANT, true, &three()));
    assert_eq!(prompt.asking(), 16);
    // A number is kept once: a list with the number of a request ends both, and so the other way.
    assert!(!prompt.ask_list(1, 70, ID_ASSISTANT, true, &three()));
    assert!(!prompt.ask(Request::of(2, 70, 4, READ, WELCOME).unwrap()));
    assert_eq!((prompt.asking(), prompt.waiting_of(5), prompt.waiting_of(6), prompt.waiting_of(70)), (14, 0, 0, 0));
    assert!(prompt.rows_of(2).is_empty());
}

#[test]
fn tab_goes_from_deny_to_allow_to_the_list_and_to_deny_again() {
    let mut prompt = shown();
    for expected in [Focus::Allow, Focus::List(0), Focus::Deny, Focus::Allow, Focus::List(0)] {
        let stamp = prompt.stamp();
        assert_eq!(prompt.key(TAB), None);
        assert_eq!(focus(&prompt), expected);
        assert_ne!(prompt.stamp(), stamp, "the stamp follows the focus");
    }
    // The list is entered at the row it was left at.
    press(&mut prompt, &[DOWN, DOWN, TAB, TAB, TAB]);
    assert_eq!(focus(&prompt), Focus::List(2));
}

#[test]
fn up_and_down_move_through_the_rows_while_the_list_has_the_focus() {
    let mut prompt = shown();
    // On a button they do nothing.
    for start in [&[][..], &[RIGHT][..]] {
        press(&mut prompt, start);
        let before = (focus(&prompt), prompt.stamp());
        press(&mut prompt, &[UP, DOWN, DOWN]);
        assert_eq!((focus(&prompt), prompt.stamp()), before);
    }
    press(&mut prompt, &[TAB]);
    for (key, expected) in [(DOWN, 1), (DOWN, 2), (DOWN, 2), (UP, 1), (UP, 0), (UP, 0), (DOWN, 1)] {
        let before = (focus(&prompt), prompt.stamp());
        assert_eq!(prompt.key(key), None);
        assert_eq!(focus(&prompt), Focus::List(expected));
        assert_eq!(prompt.stamp() != before.1, Focus::List(expected) != before.0, "no step past either end");
    }
    assert_eq!(prompt.first(), 0, "a list of a request is on the screen whole");
    assert_eq!(ticks(&prompt), [true; 3], "moving sets and removes nothing");
}

#[test]
fn space_on_a_row_sets_or_removes_its_tick_and_enter_on_a_row_does_nothing() {
    let mut prompt = shown();
    press(&mut prompt, &[TAB, TAB, DOWN]);
    let stamp = prompt.stamp();
    assert_eq!(prompt.key(SPACE), None);
    assert_eq!(ticks(&prompt), [true, false, true]);
    assert_ne!(prompt.stamp(), stamp, "the stamp follows the ticks");
    assert_eq!(prompt.key(SPACE), None);
    assert_eq!(ticks(&prompt), [true; 3]);
    press(&mut prompt, &[SPACE, UP, SPACE]);
    assert_eq!(ticks(&prompt), [false, false, true]);
    // Enter answers with a button, and no button has the focus.
    let before = (prompt.stamp(), prompt.open());
    assert_eq!(prompt.key(ENTER), None);
    assert_eq!((prompt.stamp(), prompt.open()), before);
    assert_eq!((focus(&prompt), prompt.asking()), (Focus::List(0), 2));
    // Space on a button is stage 4a's: it answers.
    press(&mut prompt, &[LEFT]);
    assert!(matches!(prompt.key(SPACE), Some((request, false)) if request.id == 2));
}

#[test]
fn left_and_right_go_to_deny_and_to_allow_from_the_list_too() {
    let mut prompt = shown();
    press(&mut prompt, &[TAB, TAB, DOWN, RIGHT]);
    assert_eq!(focus(&prompt), Focus::Allow);
    press(&mut prompt, &[TAB]);
    assert_eq!(focus(&prompt), Focus::List(1));
    press(&mut prompt, &[LEFT]);
    assert_eq!(focus(&prompt), Focus::Deny);
    press(&mut prompt, &[LEFT, RIGHT, RIGHT]);
    assert_eq!(focus(&prompt), Focus::Allow);
}

#[test]
fn any_other_key_does_nothing_to_a_list_sheet() {
    let mut prompt = shown();
    for start in [&[][..], &[TAB][..], &[TAB][..]] {
        press(&mut prompt, start);
        let before = (prompt.stamp(), prompt.open(), ticks(&prompt));
        press(&mut prompt, &[u32::from(b'y'), u32::from(b'a'), stillkey_abi::keys::F9, stillkey_abi::keys::HOME]);
        assert_eq!((prompt.stamp(), prompt.open(), ticks(&prompt)), before);
    }
}

#[test]
fn allow_answers_with_the_ticks_that_are_left() {
    for last in [ENTER, SPACE] {
        let mut prompt = shown();
        let open = prompt.open().unwrap();
        press(&mut prompt, &[TAB, TAB, DOWN, SPACE, RIGHT]);
        assert_eq!(prompt.key(last), Some((open.request, true)));
        assert_eq!(prompt.open(), None);
        assert_eq!(prompt.take_closed(), Some((open.serial, How::Allow)));
        // The first row and the third.
        assert_eq!(prompt.allowed(2), 0b101);
        assert_eq!(prompt.rows_of(2).iter().map(|row| row.tick).collect::<Vec<_>>(), [true, false, true]);
        // It asks no more, is not shown again, and has its place until its result is known.
        assert_eq!((prompt.asking(), prompt.waiting_of(ASSISTANT)), (1, 0));
        assert!(!prompt.show(ASSISTANT));
        assert_eq!(prompt.outcome(2), Some(open.request));
        assert_eq!((prompt.allowed(2), prompt.rows_of(2).len()), (0, 0));
        assert_eq!(prompt.outcome(2), None);
    }
}

#[test]
fn allow_with_no_tick_left_is_deny() {
    let mut prompt = shown();
    let open = prompt.open().unwrap();
    press(&mut prompt, &[TAB, TAB, SPACE, DOWN, SPACE, DOWN, SPACE, RIGHT]);
    assert_eq!(ticks(&prompt), [false; 3]);
    assert_eq!(prompt.key(ENTER), Some((open.request, false)));
    assert_eq!(prompt.take_closed(), Some((open.serial, How::Deny)));
    // Denied, it is forgotten: nothing is allowed and no result is waited for.
    assert_eq!((prompt.allowed(2), prompt.rows_of(2).len(), prompt.asking()), (0, 0, 1));
    assert_eq!(prompt.outcome(2), None);
}

#[test]
fn deny_and_esc_deny_the_whole_list_whatever_is_ticked() {
    for keys in [
        &[ENTER][..],
        &[SPACE],
        &[ESC],
        &[TAB, ESC],
        &[TAB, TAB, ESC],
        &[TAB, TAB, DOWN, SPACE, ESC],
        &[RIGHT, LEFT, ENTER],
    ] {
        let mut prompt = shown();
        let open = prompt.open().unwrap();
        let (last, before) = keys.split_last().unwrap();
        press(&mut prompt, before);
        assert_eq!(prompt.key(*last), Some((open.request, false)), "{keys:?}");
        assert_eq!(prompt.take_closed(), Some((open.serial, How::Deny)));
        assert_eq!((prompt.allowed(2), prompt.asking()), (0, 1));
        // An answer is given once.
        press(&mut prompt, &[ENTER, SPACE, ESC, RIGHT, TAB, DOWN]);
    }
}

#[test]
fn the_ticks_and_the_focus_start_over_each_time_the_sheet_appears() {
    let mut prompt = shown();
    let first = prompt.open().unwrap();
    press(&mut prompt, &[TAB, TAB, DOWN, DOWN, SPACE, RIGHT]);
    assert_eq!((focus(&prompt), ticks(&prompt)), (Focus::Allow, vec![true, true, false]));
    prompt.cover();
    assert_eq!(prompt.take_closed(), Some((first.serial, How::Covered)));
    assert_eq!(prompt.asking(), 2, "covered, it waits");
    assert!(prompt.show(ASSISTANT));
    let second = prompt.open().unwrap();
    assert_ne!(second.serial, first.serial);
    assert_eq!((second.focus, ticks(&prompt)), (Focus::Deny, vec![true; 3]));
    // And the list is entered at its first row again.
    press(&mut prompt, &[TAB, TAB]);
    assert_eq!(focus(&prompt), Focus::List(0));
}

#[test]
fn a_cancel_a_reset_and_a_result_do_to_a_list_what_they_do_to_a_request() {
    // A cancel closes the open sheet and forgets the list.
    let mut prompt = shown();
    let open = prompt.open().unwrap();
    assert_eq!(prompt.cancel(2), None);
    assert_eq!(prompt.take_closed(), Some((open.serial, How::Cancel)));
    assert_eq!((prompt.asking(), prompt.rows_of(2).len()), (1, 0));
    // A cancel in the place of a result gives the list that was allowed.
    let mut prompt = shown();
    press(&mut prompt, &[RIGHT]);
    assert_eq!(prompt.key(ENTER), Some((open.request, true)));
    assert_eq!(prompt.cancel(2), Some(open.request));
    assert_eq!((prompt.allowed(2), prompt.outcome(2)), (0, None));
    // A reset forgets all, and gives the newest that was allowed.
    let mut prompt = shown();
    press(&mut prompt, &[RIGHT]);
    assert_eq!(prompt.key(ENTER), Some((open.request, true)));
    assert_eq!(prompt.reset(), Some(open.request));
    assert_eq!((prompt.asking(), prompt.allowed(2), prompt.rows_of(2).len()), (0, 0, 0));
}

// ---- The access sheet ----------------------------------------------------------

/// What the Assistant holds or held: Type in Notes and the welcome text now,
/// an older grant of the same text, another text and See Ticker once.
fn held() -> [Held<'static>; 5] {
    [
        Held { id: 1, action: READ, target: WELCOME, active: false },
        Held { id: 2, action: READ, target: OLD, active: false },
        Held { id: 3, action: TYPE, target: b"app:notes", active: true },
        Held { id: 4, action: READ, target: WELCOME, active: true },
        Held { id: 5, action: SEE, target: b"app:ticker", active: false },
    ]
}

/// The access sheet of the Assistant over Notes and Ticker, open.
fn access() -> Prompt {
    let mut prompt = Prompt::new();
    assert!(prompt.access(ASSISTANT, ID_ASSISTANT, &[NOTES, TICKER], &held()));
    prompt
}

fn off(row: Row) -> Row {
    Row { tick: false, ..row }
}

#[test]
fn the_access_sheet_has_four_rows_for_each_app_and_one_for_each_file_with_a_tick_where_a_grant_is_active() {
    let prompt = access();
    let open = prompt.open().unwrap();
    assert_eq!((open.sheet, open.outside, open.focus), (Sheet::Access, true, Focus::Deny));
    assert_eq!((open.request.id, open.request.pid, open.request.registry), (0, ASSISTANT, ID_ASSISTANT));
    assert_eq!(
        prompt.rows(),
        [
            off(app(START, NOTES)),
            off(app(SEE, NOTES)),
            Row { grant: 3, ..app(TYPE, NOTES) },
            off(app(END, NOTES)),
            off(app(START, TICKER)),
            // A grant that ended is no tick.
            off(app(SEE, TICKER)),
            off(app(TYPE, TICKER)),
            off(app(END, TICKER)),
            // The files: what is active first, each path once.
            Row { grant: 4, ..file(WELCOME) },
            off(file(OLD)),
        ]
    );
    assert_eq!(prompt.first(), 0);
    // It is no request: nothing waits, and nothing is given or taken before an answer.
    assert_eq!((prompt.asking(), prompt.waiting_of(ASSISTANT)), (0, 0));
    assert_eq!((prompt.given().count(), prompt.taken().count()), (0, 0));
}

#[test]
fn the_access_sheet_opens_only_when_no_sheet_is_open() {
    let mut prompt = shown();
    assert!(!prompt.access(ASSISTANT, ID_ASSISTANT, &[NOTES], &[]));
    assert_eq!(prompt.open().unwrap().sheet, Sheet::List);
    let mut prompt = access();
    let serial = prompt.open().unwrap().serial;
    assert!(!prompt.access(ASSISTANT, ID_ASSISTANT, &[NOTES], &[]));
    assert_eq!((prompt.open().unwrap().serial, prompt.rows().len()), (serial, 10));
    // With nothing to show there is no sheet.
    assert!(!Prompt::new().access(ASSISTANT, ID_ASSISTANT, &[], &[]));
}

#[test]
fn a_record_the_sheet_cannot_show_has_no_row() {
    let mut prompt = Prompt::new();
    let held = [
        Held { id: 1, action: READ, target: b"docs/no-slash.txt", active: true },
        Held { id: 2, action: READ, target: b"app:notes", active: true },
        Held { id: 3, action: TYPE, target: b"notes", active: true },
        Held { id: 4, action: TYPE, target: b"app:workbench", active: true },
        Held { id: 5, action: TYPE, target: b"app:ticker", active: true },
        Held { id: 6, action: 9, target: b"app:notes", active: true },
        Held { id: 7, action: TYPE, target: b"/docs/welcome.txt", active: true },
    ];
    assert!(prompt.access(ASSISTANT, ID_ASSISTANT, &[NOTES], &held));
    // Ticker is not among the apps of this sheet.
    assert_eq!(
        prompt.rows(),
        [off(app(START, NOTES)), off(app(SEE, NOTES)), off(app(TYPE, NOTES)), off(app(END, NOTES))]
    );
}

/// An access sheet over the three apps and `files` texts, the five oldest of them active.
fn long(files: u64) -> Prompt {
    let paths: Vec<String> = (1..=files).map(|id| format!("/docs/f{id:02}.txt")).collect();
    let held: Vec<Held> = paths
        .iter()
        .zip(1..)
        .map(|(path, id)| Held { id, action: READ, target: path.as_bytes(), active: id <= 5 })
        .collect();
    let mut prompt = Prompt::new();
    assert!(prompt.access(ASSISTANT, ID_ASSISTANT, &[NOTES, TICKER, FAULTER], &held));
    prompt
}

#[test]
fn the_access_sheet_shows_twelve_rows_and_moves_with_the_focus() {
    let mut prompt = long(5);
    assert_eq!((prompt.rows().len(), prompt.first(), ROWS_SHOWN), (17, 0, 12));
    press(&mut prompt, &[TAB, TAB]);
    // Down to the last row that is on the screen: nothing moves.
    press(&mut prompt, &[DOWN; 11]);
    assert_eq!((focus(&prompt), prompt.first()), (Focus::List(11), 0));
    // Each step further brings one row more.
    for (at, first) in [(12, 1), (13, 2), (14, 3), (15, 4), (16, 5), (16, 5)] {
        let before = (focus(&prompt), prompt.stamp());
        press(&mut prompt, &[DOWN]);
        assert_eq!((focus(&prompt), prompt.first()), (Focus::List(at), first));
        assert_eq!(prompt.stamp() != before.1, focus(&prompt) != before.0);
    }
    // Up inside what is shown moves the focus alone, and above it the rows follow.
    press(&mut prompt, &[UP; 11]);
    assert_eq!((focus(&prompt), prompt.first()), (Focus::List(5), 5));
    press(&mut prompt, &[UP]);
    assert_eq!((focus(&prompt), prompt.first()), (Focus::List(4), 4));
    press(&mut prompt, &[UP; 9]);
    assert_eq!((focus(&prompt), prompt.first()), (Focus::List(0), 0));
    // The buttons do not move the rows, and the list is entered where it was left.
    press(&mut prompt, &[DOWN; 14]);
    press(&mut prompt, &[TAB, TAB, TAB]);
    assert_eq!((focus(&prompt), prompt.first()), (Focus::List(14), 3));
}

#[test]
fn the_access_sheet_has_32_rows_at_most_and_what_is_active_is_never_what_is_left_out() {
    let prompt = long(30);
    let rows = prompt.rows();
    assert_eq!((rows.len(), ACCESS_MAX), (32, 32));
    let names: Vec<&str> = rows[12..].iter().map(|row| row.text()).collect();
    // The five that are active, the newest first; then the newest that ended.
    let mut expected: Vec<String> = (1..=5u64).rev().map(|id| format!("/docs/f{id:02}.txt")).collect();
    expected.extend((16..=30u64).rev().map(|id| format!("/docs/f{id:02}.txt")));
    assert_eq!(names, expected);
    assert_eq!(rows[12..].iter().map(|row| row.grant).collect::<Vec<_>>()[..6], [5, 4, 3, 2, 1, 0]);
    assert!(rows[12..17].iter().all(|row| row.tick) && rows[17..].iter().all(|row| !row.tick));
}

#[test]
fn allow_on_the_access_sheet_gives_what_was_ticked_and_takes_what_was_unticked() {
    let mut prompt = access();
    let open = prompt.open().unwrap();
    // Start Notes is ticked, Type in Notes unticked, the older text ticked.
    press(&mut prompt, &[TAB, TAB, SPACE, DOWN, DOWN, SPACE]);
    press(&mut prompt, &[DOWN; 7]);
    press(&mut prompt, &[SPACE, RIGHT]);
    assert_eq!(prompt.key(ENTER), Some((open.request, true)));
    assert_eq!(prompt.take_closed(), Some((open.serial, How::Allow)));
    assert_eq!(prompt.given().collect::<Vec<_>>(), [app(START, NOTES), file(OLD)]);
    assert_eq!(prompt.taken().collect::<Vec<_>>(), [3]);
    // No result is waited for.
    assert_eq!((prompt.asking(), prompt.outcome(0), prompt.cancel(0)), (0, None, None));
    assert!(prompt.rows().is_empty());
}

#[test]
fn allow_with_nothing_changed_gives_and_takes_nothing_and_with_every_tick_removed_takes_all() {
    let mut prompt = access();
    let open = prompt.open().unwrap();
    press(&mut prompt, &[RIGHT]);
    assert_eq!(prompt.key(SPACE), Some((open.request, true)));
    assert_eq!((prompt.given().count(), prompt.taken().count()), (0, 0));
    // Here Allow with no tick left is an answer of its own: everything is taken back.
    let mut prompt = access();
    press(&mut prompt, &[TAB, TAB, DOWN, DOWN, SPACE]);
    press(&mut prompt, &[DOWN; 6]);
    press(&mut prompt, &[SPACE, RIGHT]);
    assert!(prompt.rows().iter().all(|row| !row.tick));
    assert!(matches!(prompt.key(ENTER), Some((_, true))));
    assert_eq!(prompt.given().count(), 0);
    let mut taken: Vec<u64> = prompt.taken().collect();
    taken.sort_unstable();
    assert_eq!(taken, [3, 4]);
}

#[test]
fn a_tick_that_is_removed_takes_every_active_grant_of_its_row() {
    let mut prompt = Prompt::new();
    let held = [
        Held { id: 3, action: TYPE, target: b"app:notes", active: true },
        Held { id: 6, action: TYPE, target: b"app:notes", active: false },
        Held { id: 8, action: TYPE, target: b"app:notes", active: true },
        Held { id: 9, action: READ, target: WELCOME, active: true },
        Held { id: 11, action: READ, target: WELCOME, active: true },
    ];
    assert!(prompt.access(ASSISTANT, ID_ASSISTANT, &[NOTES], &held));
    assert_eq!(prompt.rows()[2], Row { grant: 8, ..app(TYPE, NOTES) }, "the row has the newest");
    assert_eq!(prompt.rows()[4], Row { grant: 11, ..file(WELCOME) });
    press(&mut prompt, &[TAB, TAB, DOWN, DOWN, SPACE, DOWN, DOWN, SPACE, RIGHT]);
    assert!(matches!(prompt.key(ENTER), Some((_, true))));
    let mut taken: Vec<u64> = prompt.taken().collect();
    taken.sort_unstable();
    assert_eq!(taken, [3, 8, 9, 11], "else the tick would be there again the next time");
}

#[test]
fn deny_esc_and_a_cover_change_nothing_on_the_access_sheet() {
    let changed = || {
        let mut prompt = access();
        press(&mut prompt, &[TAB, TAB, SPACE, DOWN, DOWN, SPACE]);
        prompt
    };
    for keys in [&[ESC][..], &[LEFT, ENTER], &[LEFT, SPACE], &[RIGHT, ESC]] {
        let mut prompt = changed();
        let open = prompt.open().unwrap();
        let (last, before) = keys.split_last().unwrap();
        press(&mut prompt, before);
        assert_eq!(prompt.key(*last), Some((open.request, false)), "{keys:?}");
        assert_eq!(prompt.take_closed(), Some((open.serial, How::Deny)));
        assert_eq!((prompt.given().count(), prompt.taken().count()), (0, 0));
    }
    // Covered, it is gone: it was no request, and nothing brings it back.
    let mut prompt = changed();
    let serial = prompt.open().unwrap().serial;
    prompt.cover();
    assert_eq!(prompt.take_closed(), Some((serial, How::Covered)));
    assert!(!prompt.show(ASSISTANT));
    assert_eq!((prompt.given().count(), prompt.taken().count(), prompt.rows().len()), (0, 0, 0));
    // What an answer gave is not given again by the sheet that follows.
    let mut prompt = changed();
    press(&mut prompt, &[RIGHT]);
    assert!(matches!(prompt.key(ENTER), Some((_, true))));
    assert_eq!((prompt.given().count(), prompt.taken().count()), (1, 1));
    assert!(prompt.access(ASSISTANT, ID_ASSISTANT, &[NOTES, TICKER], &held()));
    assert_eq!((prompt.given().count(), prompt.taken().count()), (0, 0));
    assert_eq!(prompt.key(ESC).map(|(_, allow)| allow), Some(false));
    assert_eq!((prompt.given().count(), prompt.taken().count()), (0, 0));
}

#[test]
fn a_reset_closes_the_access_sheet_too() {
    let mut prompt = access();
    let serial = prompt.open().unwrap().serial;
    assert_eq!(prompt.reset(), None);
    assert_eq!(prompt.take_closed(), Some((serial, How::Cancel)));
    assert_eq!((prompt.open(), prompt.given().count(), prompt.taken().count()), (None, 0, 0));
}

// ---- Hands off -------------------------------------------------------------------

#[test]
fn hands_off_closes_a_list_sheet_as_denied_and_forgets_every_list_that_waits() {
    let mut prompt = waiting();
    assert!(prompt.ask_list(3, 10, ID_ASSISTANT, true, &three()));
    assert!(prompt.show(ASSISTANT));
    let serial = prompt.open().unwrap().serial;
    assert_eq!(prompt.hands_off(), 2);
    assert_eq!(prompt.take_closed(), Some((serial, How::Deny)));
    assert_eq!((prompt.open(), prompt.asking(), prompt.waiting_of(5)), (None, 1, 1));
    assert!(prompt.rows_of(2).is_empty() && prompt.rows_of(3).is_empty());
    assert!(!prompt.show(ASSISTANT) && !prompt.show(10));
    // Once more there is nothing to forget.
    assert_eq!(prompt.hands_off(), 0);
    assert_eq!(prompt.take_closed(), None);
}

#[test]
fn hands_off_leaves_a_file_sheet_open_and_a_list_that_was_allowed_to_its_result() {
    let mut prompt = waiting();
    assert!(prompt.show(ASSISTANT));
    let list = prompt.open().unwrap().request;
    press(&mut prompt, &[RIGHT]);
    assert_eq!(prompt.key(ENTER), Some((list, true)));
    prompt.take_closed();
    assert!(prompt.ask_list(3, 10, ID_ASSISTANT, true, &three()));
    assert!(prompt.show(5));
    let open = prompt.open().unwrap();
    assert_eq!(prompt.hands_off(), 1, "the list 3, which waited");
    assert_eq!(prompt.open(), Some(open));
    assert_eq!(prompt.take_closed(), None);
    // What `permd` made of the list that was allowed still comes.
    assert_eq!(prompt.allowed(2), 0b111);
    assert_eq!(prompt.outcome(2), Some(list));
}

#[test]
fn hands_off_closes_the_access_sheet_as_denied() {
    let mut prompt = access();
    let serial = prompt.open().unwrap().serial;
    press(&mut prompt, &[TAB, TAB, SPACE]);
    assert_eq!(prompt.hands_off(), 0, "it is no list that waited");
    assert_eq!(prompt.take_closed(), Some((serial, How::Deny)));
    assert_eq!((prompt.open(), prompt.given().count(), prompt.taken().count()), (None, 0, 0));
}
