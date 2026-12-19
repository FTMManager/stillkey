//! The requests that wait and the sheet that asks (docs/12 section 9.3):
//! one sheet at a time, only for the app in front, the focus on Deny every
//! time, and an answer only from a key of the sheet.

use sk_desk::prompt::{Focus, How, Prompt, REQUESTS_MAX, Request};
use stillkey_abi::action::READ;
use stillkey_abi::keys::{DOWN, ENTER, ESC, F9, LEFT, RIGHT, SPACE, TAB};

const WELCOME: &[u8] = b"/docs/welcome.txt";

fn request(id: u64, pid: u64) -> Request {
    Request::of(id, pid, 4, READ, WELCOME).unwrap()
}

/// A queue with the requests 1 and 2 of the program 5 and 3 of the program 6.
fn three() -> Prompt {
    let mut prompt = Prompt::new();
    for (id, pid) in [(1, 5), (2, 5), (3, 6)] {
        assert!(prompt.ask(request(id, pid)));
    }
    prompt
}

fn open_id(prompt: &Prompt) -> Option<u64> {
    prompt.open().map(|open| open.request.id)
}

#[test]
fn a_request_is_what_permd_sent_when_a_sheet_can_show_it_whole() {
    let request = request(7, 5);
    assert_eq!((request.id, request.pid, request.registry, request.action), (7, 5, 4, READ));
    assert_eq!(request.path.as_str(), "/docs/welcome.txt");
    // The longest name of the boot filesystem, behind its `/`.
    let mut longest = vec![b'/'];
    longest.extend([b'a'; 64]);
    assert_eq!(Request::of(1, 5, 4, READ, &longest).unwrap().path.len(), 65);
}

#[test]
fn a_request_a_sheet_could_not_show_as_it_is_is_none() {
    let mut long = vec![b'/'];
    long.extend([b'a'; 65]);
    let bad: [&[u8]; 12] = [
        b"",
        b"/",
        b"docs/welcome.txt",
        b"//docs",
        b"/docs/",
        b"/docs/../secret.txt",
        b"/docs/./welcome.txt",
        b"/docs/wel come.txt",
        b"/docs/welcome.txt\n",
        b"/docs\\welcome.txt",
        b"/docs/\xC3\xA9.txt",
        &long,
    ];
    for path in bad {
        assert_eq!(Request::of(1, 5, 4, READ, path), None, "{path:?}");
    }
    // An action that has no word, and the four whose target is an app: a
    // sheet of one request asks about a file.
    for action in [0, 2, 3, 4, 5, 6, 0x10] {
        assert_eq!(Request::of(1, 5, 4, action, WELCOME), None, "{action}");
    }
}

#[test]
fn no_sheet_opens_by_itself() {
    let prompt = three();
    assert_eq!(prompt.open(), None);
    assert_eq!(prompt.asking(), 3);
}

#[test]
fn the_sheet_is_for_the_oldest_request_of_the_program_and_there_is_one_at_a_time() {
    let mut prompt = three();
    assert!(!prompt.show(7), "a program without a request");
    assert!(prompt.show(6));
    assert_eq!(open_id(&prompt), Some(3));
    // Not a second one, of this program or of another.
    assert!(!prompt.show(5));
    assert!(!prompt.show(6));
    assert_eq!(open_id(&prompt), Some(3));
    prompt.cover();
    assert_eq!(prompt.open(), None);
    assert!(prompt.show(5));
    assert_eq!(open_id(&prompt), Some(1), "the older of its two");
}

#[test]
fn the_focus_is_on_deny_every_time_a_sheet_appears() {
    let mut prompt = three();
    assert!(prompt.show(5));
    let first = prompt.open().unwrap();
    assert_eq!(first.focus, Focus::Deny);
    assert_eq!(prompt.key(RIGHT), None);
    assert_eq!(prompt.open().unwrap().focus, Focus::Allow);
    // Covered and shown again: the same request, as a new sheet.
    prompt.cover();
    assert_eq!(prompt.take_closed(), Some((first.serial, How::Covered)));
    assert!(prompt.show(5));
    let second = prompt.open().unwrap();
    assert_eq!((second.request.id, second.focus), (1, Focus::Deny));
    assert_ne!(second.serial, first.serial);
    // And the next request after an answer.
    prompt.key(RIGHT);
    assert_eq!(prompt.key(ENTER), Some((request(1, 5), true)));
    assert!(prompt.show(5));
    assert_eq!((open_id(&prompt), prompt.open().unwrap().focus), (Some(2), Focus::Deny));
}

#[test]
fn left_right_and_tab_move_the_focus_and_answer_nothing() {
    let mut prompt = three();
    assert!(prompt.show(5));
    let focus = |prompt: &Prompt| prompt.open().unwrap().focus;
    for (key, expected) in [
        (LEFT, Focus::Deny),
        (RIGHT, Focus::Allow),
        (RIGHT, Focus::Allow),
        (LEFT, Focus::Deny),
        (TAB, Focus::Allow),
        (TAB, Focus::Deny),
    ] {
        let before = (prompt.stamp(), focus(&prompt));
        assert_eq!(prompt.key(key), None);
        assert_eq!(focus(&prompt), expected);
        assert_eq!(prompt.stamp() != before.0, expected != before.1, "the stamp follows the focus");
    }
    // Any other key does nothing.
    for key in [DOWN, F9, u32::from(b'y'), u32::from(b'a')] {
        let stamp = prompt.stamp();
        assert_eq!(prompt.key(key), None);
        assert_eq!((focus(&prompt), prompt.stamp()), (Focus::Deny, stamp));
    }
    assert_eq!(prompt.asking(), 3);
}

#[test]
fn enter_and_space_answer_with_the_focused_button_and_esc_denies() {
    for (keys, allow, how) in [
        (&[ENTER][..], false, How::Deny),
        (&[SPACE][..], false, How::Deny),
        (&[RIGHT, ENTER][..], true, How::Allow),
        (&[TAB, SPACE][..], true, How::Allow),
        (&[RIGHT, LEFT, ENTER][..], false, How::Deny),
        (&[ESC][..], false, How::Deny),
        (&[RIGHT, ESC][..], false, How::Deny),
    ] {
        let mut prompt = three();
        assert!(prompt.show(5));
        let serial = prompt.open().unwrap().serial;
        let (last, before) = keys.split_last().unwrap();
        for key in before {
            assert_eq!(prompt.key(*key), None);
        }
        assert_eq!(prompt.key(*last), Some((request(1, 5), allow)), "{keys:?}");
        assert_eq!(prompt.open(), None);
        assert_eq!(prompt.take_closed(), Some((serial, how)));
        assert_eq!(prompt.take_closed(), None, "it is taken once");
        // An answer is given once: no key answers again.
        for key in [ENTER, SPACE, ESC, RIGHT] {
            assert_eq!(prompt.key(key), None);
        }
    }
}

#[test]
fn without_a_sheet_no_key_answers() {
    let mut prompt = three();
    for key in [RIGHT, ENTER, SPACE, ESC, TAB] {
        assert_eq!(prompt.key(key), None);
    }
    assert_eq!(prompt.asking(), 3);
    assert_eq!(prompt.take_closed(), None);
}

#[test]
fn a_denied_request_is_forgotten_and_an_allowed_one_waits_for_what_permd_made_of_it() {
    let mut prompt = three();
    assert!(prompt.show(5));
    assert_eq!(prompt.key(ENTER), Some((request(1, 5), false)));
    assert_eq!((prompt.asking(), prompt.waiting_of(5)), (2, 1));
    assert_eq!(prompt.outcome(1), None, "a request that was denied has no result");

    assert!(prompt.show(5));
    prompt.key(RIGHT);
    assert_eq!(prompt.key(ENTER), Some((request(2, 5), true)));
    // It asks no more, and it is not shown again.
    assert_eq!((prompt.asking(), prompt.waiting_of(5)), (1, 0));
    assert!(!prompt.show(5));
    assert_eq!(prompt.outcome(2), Some(request(2, 5)));
    assert_eq!(prompt.outcome(2), None, "a result comes once");
    // A result for a request nobody answered changes nothing.
    assert_eq!(prompt.outcome(3), None);
    assert_eq!(prompt.asking(), 1);
    assert!(prompt.show(6));
}

#[test]
fn a_cancel_closes_the_open_sheet_and_forgets_the_request() {
    let mut prompt = three();
    assert!(prompt.show(5));
    let serial = prompt.open().unwrap().serial;
    // Another request than the open one: the sheet stays.
    assert_eq!(prompt.cancel(3), None);
    assert_eq!((open_id(&prompt), prompt.asking()), (Some(1), 2));
    assert_eq!(prompt.take_closed(), None);
    // The open one.
    assert_eq!(prompt.cancel(1), None);
    assert_eq!((prompt.open(), prompt.asking()), (None, 1));
    assert_eq!(prompt.take_closed(), Some((serial, How::Cancel)));
    assert_eq!(prompt.key(ENTER), None);
    // A number nobody knows.
    assert_eq!(prompt.cancel(1), None);
    assert_eq!(prompt.cancel(99), None);
    assert_eq!(prompt.asking(), 1);
}

#[test]
fn a_cancel_in_the_place_of_a_result_gives_the_request_that_was_allowed() {
    let mut prompt = three();
    assert!(prompt.show(6));
    prompt.key(RIGHT);
    assert_eq!(prompt.key(SPACE), Some((request(3, 6), true)));
    assert_eq!(prompt.cancel(3), Some(request(3, 6)));
    assert_eq!(prompt.cancel(3), None);
    assert_eq!(prompt.outcome(3), None);
}

#[test]
fn a_reset_closes_the_sheet_and_forgets_every_request() {
    let mut prompt = three();
    assert!(prompt.show(6));
    prompt.key(RIGHT);
    prompt.key(ENTER);
    prompt.take_closed();
    assert!(prompt.show(5));
    let serial = prompt.open().unwrap().serial;
    // The request that was allowed has no result, and never will.
    assert_eq!(prompt.reset(), Some(request(3, 6)));
    assert_eq!((prompt.open(), prompt.asking()), (None, 0));
    assert_eq!(prompt.take_closed(), Some((serial, How::Cancel)));
    assert!(!prompt.show(5) && !prompt.show(6));
    assert_eq!(prompt.outcome(3), None);
    assert_eq!(prompt.cancel(1), None);
    // The numbers start again with the new channel.
    assert!(prompt.ask(request(1, 6)));
    assert!(prompt.show(6));
    assert_eq!(prompt.open().unwrap().request, request(1, 6));
    assert_eq!(prompt.reset(), None);
}

#[test]
fn the_queue_is_full_at_sixteen() {
    let mut prompt = Prompt::new();
    for id in 0..REQUESTS_MAX as u64 {
        assert!(prompt.ask(request(id + 1, 5 + id)));
    }
    assert!(!prompt.ask(request(99, 5)));
    assert_eq!(prompt.asking(), 16);
    assert_eq!(prompt.waiting_of(5), 1);
    // One that ended makes room, and the order is that of the arrivals.
    assert_eq!(prompt.cancel(1), None);
    assert!(prompt.ask(request(99, 6)));
    assert!(prompt.show(6));
    assert_eq!(open_id(&prompt), Some(2));
    // One that was allowed has its place until its result is known.
    prompt.key(RIGHT);
    prompt.key(ENTER);
    assert!(!prompt.ask(request(100, 6)));
    assert_eq!(prompt.outcome(2), Some(request(2, 6)));
    assert!(prompt.ask(request(100, 6)));
}

#[test]
fn a_number_is_kept_once_and_a_second_request_with_it_ends_both() {
    let mut prompt = three();
    assert!(prompt.show(5));
    let serial = prompt.open().unwrap().serial;
    assert!(!prompt.ask(request(1, 6)));
    assert_eq!(prompt.open(), None);
    assert_eq!(prompt.take_closed(), Some((serial, How::Cancel)));
    assert_eq!((prompt.asking(), prompt.waiting_of(5), prompt.waiting_of(6)), (2, 1, 1));
}

#[test]
fn what_waits_is_counted_for_each_program() {
    let mut prompt = three();
    assert_eq!((prompt.waiting_of(5), prompt.waiting_of(6), prompt.waiting_of(7)), (2, 1, 0));
    // The open sheet's request waits as the others do.
    assert!(prompt.show(5));
    assert_eq!((prompt.asking(), prompt.waiting_of(5)), (3, 2));
}
