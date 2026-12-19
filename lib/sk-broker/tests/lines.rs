//! `sk_broker::lines` and the lists of `sk_broker::clients` (docs/13 section
//! 9.2): what `permd` does with a list of lines from a program declared
//! Outside, line by line, and what the person's answer means for each.
//!
//! The API these tests ask for:
//!
//!   sk_broker::lines:
//!     pub enum What { Read(Path), App { action: u32, row: u32 } }
//!     pub fn judge(action: u32, target: &[u8]) -> Result<What, u32>      // Err: the reason of the refusal
//!     pub fn well_formed(lines: Lines<'_>) -> bool
//!     pub struct List { pub plain: bool, .. }                            // Copy
//!     List::of(lines: Lines<'_>, plain: bool) -> Option<List>
//!     List::count() / lines() -> Lines<'_> / refused(index) -> Option<u32>
//!     List::asked() -> impl Iterator<Item = (usize, What)>               // the place in the list, what it asks
//!     List::asked_lines() -> LinesBuf                                    // what `AskList` carries
//!     List::answered(allow: u32, unserved: u32, ends: usize) -> [Fate; LINES_MAX]
//!     pub enum Fate { None, Refused(u32), Denied, Unserved, Read(Path), Wrap { action: u32, row: u32, end: usize } }
//!
//!   sk_broker::clients:
//!     pub struct WaitingList { pub request_id: u64, pub list: List, pub asked_ns: u64 }
//!     pub enum ListStep { Malformed, Refuse(u32), Reply(List), Ask { request_id: u64, list: List } }
//!     Clients::request_list(place, now_ns, outside: bool, lines: Lines<'_>, plain: bool) -> ListStep
//!     Clients::waiting_list(place) / decided_list(place) / by_list(request_id) / next_list(after)
//!
//!   and, for what `permd` looks up, writes and tells:
//!     pub struct Entries;  Entries::of(look) / entry(row) / row(entry) / outside(entry)
//!     pub fn object(action: u32, target: &[u8], out: &mut [u8; OBJECT_MAX]) -> &[u8]
//!     pub struct Tally;  Tally::granted() / failed(why) / told() -> Told

use sk_broker::Path;
use sk_broker::clients::{Clients, ListStep, Step};
use sk_broker::lines::{Entries, Fate, List, OBJECT_MAX, Tally, Told, What, judge, object, well_formed};
use stillkey_abi::assist::{LINES_MAX, LinesBuf};
use stillkey_abi::{action, launcher, reason};

const SECOND: u64 = 1_000_000_000;
const WELCOME: &[u8] = b"/docs/welcome.txt";

fn lines(rows: &[(u32, &[u8])]) -> LinesBuf {
    let mut buf = LinesBuf::new(LINES_MAX);
    for (action, target) in rows {
        assert!(buf.push(*action, target));
    }
    buf
}

fn list(rows: &[(u32, &[u8])]) -> List {
    List::of(lines(rows).lines(), false).expect("a well-formed list")
}

fn path(bytes: &[u8]) -> Path {
    Path::of(bytes).unwrap()
}

/// `start notes`, `read /docs/welcome.txt`, `type desktop` (refused), `type notes`, `read nonsense` (refused).
fn mixed() -> List {
    list(&[
        (action::START, b"notes"),
        (action::READ, WELCOME),
        (action::TYPE, b"desktop"),
        (action::TYPE, b"notes"),
        (action::READ, b"nonsense"),
    ])
}

// ---- One line by itself ------------------------------------------------------

#[test]
fn a_read_names_a_well_formed_path() {
    assert_eq!(judge(action::READ, WELCOME), Ok(What::Read(path(WELCOME))));
    for bad in [&b""[..], b"/", b"docs/welcome.txt", b"/docs/../secret.txt", b"/docs/wel come.txt", b"notes"] {
        assert_eq!(judge(action::READ, bad), Err(reason::BAD_PATH), "{bad:?}");
    }
}

#[test]
fn the_four_actions_on_an_app_name_an_app_that_can_be_delegated() {
    for code in [action::START, action::SEE, action::TYPE, action::END] {
        for (name, row) in
            [(&b"notes"[..], launcher::NOTES), (b"ticker", launcher::TICKER), (b"faulter", launcher::FAULTER)]
        {
            assert_eq!(judge(code, name), Ok(What::App { action: code, row }), "{code} {name:?}");
        }
        // The Workbench is of the system, the imposter is not listed, and the
        // Assistant and the probe are Outside themselves; the rest are no rows.
        let never: [&[u8]; 14] = [
            b"workbench",
            b"imposter",
            b"assistant",
            b"assist-probe",
            b"desktop",
            b"permd",
            b"init",
            b"modeld",
            b"launcher",
            b"shell",
            b"",
            b"Notes",
            b"notes ",
            b"/docs/welcome.txt",
        ];
        for name in never {
            assert_eq!(judge(code, name), Err(reason::NOT_DELEGABLE), "{code} {name:?}");
        }
    }
}

#[test]
fn a_list_has_one_to_eight_lines_and_each_an_action_that_exists() {
    assert!(!well_formed(lines(&[]).lines()));
    assert!(well_formed(lines(&[(action::READ, b"anything at all")]).lines()));
    assert!(well_formed(lines(&[(action::END, &b"notes"[..]); 8]).lines()));
    for none in [0, 6, 0x10, 255] {
        assert!(!well_formed(lines(&[(action::READ, WELCOME), (none, b"notes")]).lines()), "action {none}");
        assert_eq!(List::of(lines(&[(none, b"notes")]).lines(), false), None);
    }
    assert_eq!(List::of(lines(&[]).lines(), true), None);
}

// ---- A list --------------------------------------------------------------------

#[test]
fn a_list_keeps_every_line_and_says_which_were_refused_before_anybody_was_asked() {
    let list = mixed();
    assert_eq!((list.count(), list.plain), (5, false));
    let kept: Vec<(u32, Vec<u8>)> = list.lines().iter().map(|line| (line.action, line.target.to_vec())).collect();
    assert_eq!(kept[2], (action::TYPE, b"desktop".to_vec()));
    assert_eq!(kept.len(), 5);
    let refused: Vec<Option<u32>> = (0..6).map(|index| list.refused(index)).collect();
    assert_eq!(refused, [None, None, Some(reason::NOT_DELEGABLE), None, Some(reason::BAD_PATH), None]);
    // What goes to the person: the three lines left, with their places in the list.
    let asked: Vec<(usize, What)> = list.asked().collect();
    assert_eq!(
        asked,
        [
            (0, What::App { action: action::START, row: launcher::NOTES }),
            (1, What::Read(path(WELCOME))),
            (3, What::App { action: action::TYPE, row: launcher::NOTES }),
        ]
    );
    let sent = list.asked_lines();
    let sent: Vec<(u32, Vec<u8>)> = sent.lines().iter().map(|line| (line.action, line.target.to_vec())).collect();
    assert_eq!(
        sent,
        [(action::START, b"notes".to_vec()), (action::READ, WELCOME.to_vec()), (action::TYPE, b"notes".to_vec())]
    );
}

#[test]
fn a_list_of_which_no_line_is_left_asks_nobody() {
    let list = list(&[(action::TYPE, b"permd"), (action::READ, b"x")]);
    assert_eq!(list.asked().count(), 0);
    assert_eq!(list.asked_lines().lines().count(), 0);
    assert_eq!(
        list.answered(u32::MAX, 0, 0)[..3],
        [Fate::Refused(reason::NOT_DELEGABLE), Fate::Refused(reason::BAD_PATH), Fate::None]
    );
}

// ---- The person's answer ----------------------------------------------------------

#[test]
fn the_bits_of_an_answer_count_the_lines_that_were_asked_not_the_lines_of_the_list() {
    let list = mixed();
    // Asked were the lines 0, 1 and 3. Allowed: the first and the third asked.
    let fates = list.answered(0b101, 0, 2);
    assert_eq!(
        fates,
        [
            Fate::Wrap { action: action::START, row: launcher::NOTES, end: 0 },
            Fate::Denied,
            Fate::Refused(reason::NOT_DELEGABLE),
            Fate::Wrap { action: action::TYPE, row: launcher::NOTES, end: 1 },
            Fate::Refused(reason::BAD_PATH),
            Fate::None,
            Fate::None,
            Fate::None,
        ]
    );
    // Allowed: the file alone. It brings no control end.
    let fates = list.answered(0b010, 0, 0);
    assert_eq!(
        fates[..4],
        [Fate::Denied, Fate::Read(path(WELCOME)), Fate::Refused(reason::NOT_DELEGABLE), Fate::Denied]
    );
    // Nothing allowed.
    let fates = list.answered(0, 0, 0);
    assert_eq!(fates[..4], [Fate::Denied, Fate::Denied, Fate::Refused(reason::NOT_DELEGABLE), Fate::Denied]);
}

#[test]
fn a_line_that_was_allowed_and_could_not_be_served_brings_no_end_and_is_told_apart() {
    let list = mixed();
    // All three allowed; `desktop` could not serve the first. One end came, for the last.
    let fates = list.answered(0b111, 0b001, 1);
    assert_eq!(fates[0], Fate::Unserved);
    assert_eq!(fates[1], Fate::Read(path(WELCOME)));
    assert_eq!(fates[3], Fate::Wrap { action: action::TYPE, row: launcher::NOTES, end: 0 });
    // A line that was not allowed is denied, whatever its other bit says.
    assert_eq!(list.answered(0b100, 0b011, 1)[..2], [Fate::Denied, Fate::Denied]);
    // `desktop` has nothing to serve in a file. An answer that says it could not is taken at its
    // word all the same: a confused answer issues nothing.
    assert_eq!(list.answered(0b010, 0b010, 0)[1], Fate::Unserved);
}

#[test]
fn an_answer_whose_ends_are_not_those_of_its_bits_wraps_nothing() {
    let list = mixed();
    for ends in [0, 1, 3, 16] {
        let fates = list.answered(0b111, 0, ends);
        assert_eq!(fates[0], Fate::Unserved, "{ends} ends for two lines");
        assert_eq!(fates[3], Fate::Unserved);
        // The file is the kernel's to open: it does not depend on what came.
        assert_eq!(fates[1], Fate::Read(path(WELCOME)));
    }
    // An end too many for an answer that allows no app.
    assert_eq!(list.answered(0b010, 0, 1)[1], Fate::Read(path(WELCOME)));
}

#[test]
fn bits_above_the_lines_that_were_asked_mean_nothing() {
    let list = mixed();
    assert_eq!(list.answered(0xFFFF_FFF8, 0xFFFF_FFF8, 0), list.answered(0, 0, 0));
    assert_eq!(list.answered(0xFFFF_FFFF, 0xFFFF_FFF8, 2), list.answered(0b111, 0, 2));
}

// ---- The list as a request of a client -------------------------------------------------

fn outside() -> (Clients, usize, usize) {
    let mut clients = Clients::new();
    let assistant = clients.add(7, 36, 0x1004).unwrap();
    let notes = clients.add(8, 30, 0x1005).unwrap();
    (clients, assistant, notes)
}

fn asked(step: ListStep) -> (u64, List) {
    match step {
        ListStep::Ask { request_id, list } => (request_id, list),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_list_from_a_program_that_is_not_outside_is_refused_whole() {
    let (mut clients, _, notes) = outside();
    let step = clients.request_list(notes, 0, false, mixed().lines(), false);
    assert_eq!(step, ListStep::Refuse(reason::NOT_DELEGABLE));
    assert!(clients.waiting_list(notes).is_none() && clients.waiting(notes).is_none());
    // It is refused before it is looked at: a list that is none gets the same answer.
    assert_eq!(
        clients.request_list(notes, 0, false, lines(&[]).lines(), false),
        ListStep::Refuse(reason::NOT_DELEGABLE)
    );
}

#[test]
fn a_list_that_is_none_is_malformed_and_takes_nothing() {
    let (mut clients, assistant, _) = outside();
    assert_eq!(clients.request_list(assistant, 0, true, lines(&[]).lines(), false), ListStep::Malformed);
    assert_eq!(clients.request_list(assistant, 0, true, lines(&[(9, b"notes")]).lines(), false), ListStep::Malformed);
    assert!(clients.waiting_list(assistant).is_none());
    // A malformed list is not one of the eight a second.
    for _ in 0..20 {
        assert_eq!(clients.request_list(assistant, 5, true, lines(&[]).lines(), false), ListStep::Malformed);
    }
    asked(clients.request_list(assistant, 6, true, mixed().lines(), false));
}

#[test]
fn a_list_waits_as_one_request_under_one_id() {
    let (mut clients, assistant, notes) = outside();
    let (id, list) = asked(clients.request_list(assistant, 40, true, mixed().lines(), false));
    assert_eq!((id, list), (1, mixed()));
    let waiting = clients.waiting_list(assistant).unwrap();
    assert_eq!((waiting.request_id, waiting.list, waiting.asked_ns), (1, mixed(), 40));
    assert_eq!((clients.by_list(1), clients.by_list(2)), (Some(assistant), None));
    // An answer to a plain request does not find a list, and the other way round.
    assert_eq!(clients.by_request(1), None);
    assert!(clients.waiting(assistant).is_none());
    // Ids are one sequence with the plain requests of every client.
    let Step::Ask { request_id, .. } = clients.request(notes, 41, WELCOME) else { panic!("refused") };
    assert_eq!(request_id, 2);
    assert_eq!(clients.by_list(2), None);
    // Decided, it waits no more.
    assert_eq!(clients.decided_list(assistant).map(|done| done.request_id), Some(1));
    assert!(clients.waiting_list(assistant).is_none() && clients.decided_list(assistant).is_none());
    assert_eq!(clients.by_list(1), None);
}

#[test]
fn one_thing_waits_a_client_be_it_a_list_or_a_request() {
    let (mut clients, assistant, _) = outside();
    asked(clients.request_list(assistant, 0, true, mixed().lines(), false));
    assert_eq!(clients.request_list(assistant, 1, true, mixed().lines(), false), ListStep::Refuse(reason::BUSY));
    assert_eq!(clients.request(assistant, 2, WELCOME), Step::Refuse(reason::BUSY));
    clients.decided_list(assistant);
    // And a plain request that waits keeps a list out.
    let mut clients = Clients::new();
    let probe = clients.add(6, 37, 0x1004).unwrap();
    assert!(matches!(clients.request(probe, 0, WELCOME), Step::Ask { .. }));
    assert_eq!(clients.request_list(probe, 1, true, mixed().lines(), false), ListStep::Refuse(reason::BUSY));
}

#[test]
fn lists_and_requests_share_the_eight_a_second() {
    let (mut clients, assistant, _) = outside();
    for n in 0..4 {
        asked(clients.request_list(assistant, 100 + n, true, mixed().lines(), false));
        clients.decided_list(assistant);
        assert!(matches!(clients.request(assistant, 100 + n, WELCOME), Step::Ask { .. }));
        clients.decided(assistant);
    }
    assert_eq!(clients.request_list(assistant, 200, true, mixed().lines(), false), ListStep::Refuse(reason::BUSY));
    assert_eq!(clients.request(assistant, 200, WELCOME), Step::Refuse(reason::BUSY));
    asked(clients.request_list(assistant, 100 + SECOND, true, mixed().lines(), false));
}

#[test]
fn a_list_with_no_line_left_is_answered_at_once_and_waits_for_nobody() {
    let (mut clients, assistant, _) = outside();
    let none = list(&[(action::TYPE, b"desktop"), (action::END, b"permd")]);
    let step = clients.request_list(assistant, 0, true, none.lines(), false);
    assert_eq!(step, ListStep::Reply(none));
    assert!(clients.waiting_list(assistant).is_none());
    // It used no id, and it was one of the eight.
    assert_eq!(asked(clients.request_list(assistant, 1, true, mixed().lines(), false)).0, 1);
    clients.decided_list(assistant);
    for n in 0..6 {
        assert_eq!(clients.request_list(assistant, 2 + n, true, none.lines(), false), ListStep::Reply(none));
    }
    assert_eq!(clients.request_list(assistant, 9, true, none.lines(), false), ListStep::Refuse(reason::BUSY));
}

#[test]
fn a_plain_request_of_an_outside_program_is_a_list_of_one_line_that_remembers_its_form() {
    let (mut clients, assistant, _) = outside();
    let one = lines(&[(action::READ, WELCOME)]);
    let (_, list) = asked(clients.request_list(assistant, 0, true, one.lines(), true));
    assert!(list.plain);
    assert_eq!(list.asked().collect::<Vec<_>>(), [(0, What::Read(path(WELCOME)))]);
    // A bad path is refused as a request's is, and is answered as a request.
    clients.decided_list(assistant);
    let bad = lines(&[(action::READ, b"nonsense")]);
    let ListStep::Reply(list) = clients.request_list(assistant, 1, true, bad.lines(), true) else { panic!("asked") };
    assert!(list.plain);
    assert_eq!(list.refused(0), Some(reason::BAD_PATH));
}

#[test]
fn a_client_that_is_gone_gives_the_list_that_waited() {
    let (mut clients, assistant, notes) = outside();
    let (id, _) = asked(clients.request_list(assistant, 0, true, mixed().lines(), false));
    let gone = clients.gone(assistant).unwrap();
    assert_eq!(gone.waiting_list().map(|waiting| waiting.request_id), Some(id));
    assert!(gone.waiting().is_none());
    assert_eq!(clients.by_list(id), None);
    assert_eq!(clients.request_list(assistant, 1, true, mixed().lines(), false), ListStep::Refuse(reason::BUSY));
    assert_eq!(clients.get(notes).unwrap().pid, 8);
}

#[test]
fn the_lists_that_wait_are_found_in_the_order_of_their_ids() {
    let mut clients = Clients::new();
    let a = clients.add(7, 36, 0x1004).unwrap();
    let b = clients.add(6, 37, 0x1005).unwrap();
    assert!(clients.next_list(0).is_none());
    asked(clients.request_list(b, 0, true, mixed().lines(), false));
    asked(clients.request_list(a, 0, true, mixed().lines(), false));
    let found: Vec<(usize, u64)> =
        core::iter::successors(clients.next_list(0).map(|(place, w)| (place, w.request_id)), |&(_, id)| {
            clients.next_list(id).map(|(place, w)| (place, w.request_id))
        })
        .collect();
    assert_eq!(found, [(b, 1), (a, 2)]);
}

// ---- What `permd` looks up at its start, writes in the log and tells the desktop ------

#[test]
fn the_entries_of_the_registry_say_which_program_is_outside() {
    // The image entries as a boot image might have them. The imposter's image is not in it.
    let entries = Entries::of(|image| match image {
        "bin/notes" => Some(30),
        "bin/ticker" => Some(33),
        "bin/faulter" => Some(27),
        "bin/workbench" => Some(34),
        "bin/assistant" => Some(24),
        "bin/assist-probe" => Some(23),
        _ => None,
    });
    assert_eq!(entries.entry(launcher::NOTES), Some(30));
    assert_eq!(entries.entry(launcher::ASSIST_PROBE), Some(23));
    assert_eq!((entries.entry(launcher::IMPOSTER), entries.entry(7), entries.entry(u32::MAX)), (None, None, None));
    assert_eq!((entries.row(24), entries.row(34)), (Some(launcher::ASSISTANT), Some(launcher::WORKBENCH)));
    assert_eq!((entries.row(31), entries.row(0)), (None, None));
    assert!(entries.outside(24) && entries.outside(23));
    for entry in [30, 33, 27, 34, 31, 0, u32::MAX] {
        assert!(!entries.outside(entry), "{entry}");
    }
    // Nothing found: nothing is Outside, and no row has an entry.
    let none = Entries::of(|_| None);
    assert!((0..8).all(|row| none.entry(row).is_none()) && !none.outside(24));
}

#[test]
fn the_object_of_a_note_is_the_path_or_the_app() {
    let mut out = [0u8; OBJECT_MAX];
    assert_eq!(object(action::READ, WELCOME, &mut out), WELCOME);
    assert_eq!(object(action::TYPE, b"notes", &mut out), b"app:notes");
    assert_eq!(object(action::END, b"", &mut out), b"app:");
    // The longest target a line can have.
    let long = [b'n'; 255];
    assert_eq!(object(action::READ, &long, &mut out), &long[..]);
    let text = object(action::START, &long, &mut out);
    assert_eq!((text.len(), &text[..5], text[258]), (259, &b"app:n"[..], b'n'));
}

#[test]
fn the_desktop_is_told_granted_only_when_every_allowed_line_was() {
    // Nothing was allowed: there is nothing to tell.
    assert_eq!(Tally::default().told(), Told::Nothing);
    let mut tally = Tally::default();
    tally.granted();
    tally.granted();
    assert_eq!(tally.told(), Told::Granted);
    // One allowed line that came to nothing, and the whole is failed.
    tally.failed(reason::BUSY);
    assert_eq!(tally.told(), Told::Failed);
    // A path that names no file is told as that when nothing else was allowed, as for a request.
    let mut tally = Tally::default();
    tally.failed(reason::NO_FILE);
    assert_eq!(tally.told(), Told::NoFile);
    tally.failed(reason::NO_FILE);
    assert_eq!(tally.told(), Told::NoFile);
    tally.granted();
    assert_eq!(tally.told(), Told::Failed);
    let mut tally = Tally::default();
    tally.failed(reason::NO_FILE);
    tally.failed(reason::REQUESTER_EXIT);
    assert_eq!(tally.told(), Told::Failed);
}
