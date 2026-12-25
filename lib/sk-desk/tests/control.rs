//! The control service (docs/13 section 8.5): what `desktop` answers to each
//! message a delegate sends through its grant, the counts of those answers,
//! and the mark of the top bar.
//!
//! The API these tests ask for, in `sk_desk::control`:
//!
//!   pub const CONTROLS_MAX: usize = 16;
//!   pub const LINE_MS: u64 = 500;
//!   pub struct Counts { pub done: u32, pub dropped: u32, pub not_allowed: u32, pub not_running: u32 }
//!   pub struct Seen { pub sheet: bool, pub running: bool, pub window: bool }
//!   pub enum Do { Answer(u32), Start, Outline, Key(KeyEvent), End }
//!   pub fn decide(action: u32, msg: Option<Assist<'_>>, seen: Seen) -> Do
//!   Do::result() -> u32                                  // what is counted for it
//!   pub struct Control { pub channel: u32, pub holder: u64, pub holder_row: u32, pub action: u32, pub target: u32 }
//!   pub struct Controls;  Controls::new()
//!   Controls::add(Control) -> Option<usize>;  remove(place) -> Option<(Control, Counts)>
//!   Controls::get(place) -> Option<&Control>; by_channel(channel) -> Option<usize>; len(); places()
//!   Controls::counted(place, result: u32, now_ms: u64) -> Option<Counts>   // a line to write now
//!   Controls::overdue(now_ms: u64) -> Option<(usize, Counts)>              // a line that waited its 500 ms
//!   Controls::next_line_ms() -> Option<u64>
//!   pub const KEYS_DOWN: usize = 16;
//!   Controls::decide(place, msg, seen) -> Do     // `decide`, and a release follows its press
//!   Controls::keyed(place, key: u32, state: u32, result: u32)   // after each key message's answer
//!   Controls::mark() -> Mark;   pub struct Mark { pub rows: [u32; 2], pub shown: usize, pub more: usize }
//!   Mark::any() -> bool

use sk_desk::control::{CONTROLS_MAX, Control, Controls, Counts, Do, KEYS_DOWN, LINE_MS, Mark, Seen, decide};
use sk_desk::keys::KeyEvent;
use stillkey_abi::assist::{Assist, CONTROL_DONE, CONTROL_DROPPED, CONTROL_NOT_ALLOWED, CONTROL_NOT_RUNNING};
use stillkey_abi::keys::{
    ALT, CTRL, ENTER, F1, F8, F9, F10, F11, F12, RIGHT, SHIFT, STATE_DOWN, STATE_REPEAT, STATE_UP, TAB,
};
use stillkey_abi::{action, launcher};

const NOT_ALLOWED: Do = Do::Answer(CONTROL_NOT_ALLOWED);
const NOT_RUNNING: Do = Do::Answer(CONTROL_NOT_RUNNING);
const DROPPED: Do = Do::Answer(CONTROL_DROPPED);

/// The app runs, has a window, and no sheet is open.
const QUIET: Seen = Seen { sheet: false, running: true, window: true };
const STOPPED: Seen = Seen { sheet: false, running: false, window: false };
const SHEET: Seen = Seen { sheet: true, running: true, window: true };

fn key(key: u32, mods: u32, state: u32) -> Assist<'static> {
    Assist::ControlKey { key, mods, state }
}

fn press(code: u32) -> Assist<'static> {
    key(code, 0, STATE_DOWN)
}

// ---- One message ---------------------------------------------------------------

#[test]
fn each_of_the_four_messages_is_served_on_a_channel_of_its_own_action_and_on_no_other() {
    let all = [
        (action::START, Assist::ControlStart, Do::Start),
        (action::SEE, Assist::ControlOutline, Do::Outline),
        (action::TYPE, press(u32::from(b'r')), Do::Key(KeyEvent { key: u32::from(b'r'), mods: 0, state: STATE_DOWN })),
        (action::END, Assist::ControlEnd, Do::End),
    ];
    for (own, msg, served) in all {
        for channel in [action::READ, action::START, action::SEE, action::TYPE, action::END, 0, 6] {
            let want = if channel == own { served } else { NOT_ALLOWED };
            assert_eq!(decide(channel, Some(msg), QUIET), want, "{msg:?} on a channel for action {channel}");
        }
    }
}

#[test]
fn what_is_no_control_message_is_not_allowed_on_any_channel() {
    let others = [
        Assist::HandsOff,
        Assist::ControlReply { result: CONTROL_DONE },
        Assist::Outline { text: b"heading \"x\" \"\"\n" },
        Assist::Take { count: 0, ids: [0; 16] },
        Assist::ModelState { up: 1 },
    ];
    for channel in [action::START, action::SEE, action::TYPE, action::END] {
        // A message that did not decode, or was of an earlier stage.
        assert_eq!(decide(channel, None, QUIET), NOT_ALLOWED);
        for msg in others {
            assert_eq!(decide(channel, Some(msg), QUIET), NOT_ALLOWED, "{msg:?}");
        }
    }
}

#[test]
fn a_start_is_done_whatever_the_app_does_now() {
    for seen in [QUIET, STOPPED, SHEET] {
        assert_eq!(decide(action::START, Some(Assist::ControlStart), seen), Do::Start);
    }
    assert_eq!(Do::Start.result(), CONTROL_DONE);
}

#[test]
fn an_outline_and_an_end_need_a_running_process_and_no_window() {
    let windowless = Seen { sheet: false, running: true, window: false };
    assert_eq!(decide(action::SEE, Some(Assist::ControlOutline), windowless), Do::Outline);
    assert_eq!(decide(action::SEE, Some(Assist::ControlOutline), STOPPED), NOT_RUNNING);
    assert_eq!(decide(action::END, Some(Assist::ControlEnd), windowless), Do::End);
    assert_eq!(decide(action::END, Some(Assist::ControlEnd), STOPPED), NOT_RUNNING);
    // A sheet that is open hides nothing from them and stops neither.
    assert_eq!(decide(action::SEE, Some(Assist::ControlOutline), SHEET), Do::Outline);
    assert_eq!(decide(action::END, Some(Assist::ControlEnd), SHEET), Do::End);
    assert_eq!((Do::Outline.result(), Do::End.result()), (CONTROL_DONE, CONTROL_DONE));
}

#[test]
fn a_reserved_key_is_not_allowed_with_any_modifier_in_either_state() {
    for seen in [QUIET, STOPPED, SHEET] {
        for mods in 0..8 {
            for state in [STATE_DOWN, STATE_UP] {
                for code in [F8, F9, F10, F11, F12] {
                    assert_eq!(
                        decide(action::TYPE, Some(key(code, mods, state)), seen),
                        NOT_ALLOWED,
                        "{code:#x} {mods}"
                    );
                }
                let tab = decide(action::TYPE, Some(key(TAB, mods, state)), QUIET);
                assert_eq!(tab == NOT_ALLOWED, mods & ALT != 0, "Tab with modifiers {mods}");
            }
        }
    }
    // The keys beside them are keys like any other.
    for code in [F1, F8 - 1, TAB, ENTER] {
        assert!(matches!(decide(action::TYPE, Some(press(code)), QUIET), Do::Key(_)), "{code:#x}");
    }
}

#[test]
fn a_key_code_a_modifier_or_a_state_that_is_none_is_not_allowed() {
    for code in [0, 0x1F, 0x7F, 0x80, 0xFF, 0x105, 0x118, 0x11F, 0x12C, 0x1FF, 0x200, u32::MAX] {
        assert_eq!(decide(action::TYPE, Some(press(code)), QUIET), NOT_ALLOWED, "key {code:#x}");
    }
    for mods in [8, 16, 0x100, u32::MAX, SHIFT | 8] {
        assert_eq!(decide(action::TYPE, Some(key(RIGHT, mods, STATE_DOWN)), QUIET), NOT_ALLOWED, "modifiers {mods:#x}");
    }
    for state in [STATE_REPEAT, 3, u32::MAX] {
        assert_eq!(decide(action::TYPE, Some(key(RIGHT, 0, state)), QUIET), NOT_ALLOWED, "state {state}");
    }
    // And they are refused as such before the sheet or the app is looked at.
    assert_eq!(decide(action::TYPE, Some(press(0x1FF)), SHEET), NOT_ALLOWED);
    assert_eq!(decide(action::TYPE, Some(key(RIGHT, 0, STATE_REPEAT)), STOPPED), NOT_ALLOWED);
}

#[test]
fn every_key_is_dropped_while_a_sheet_is_open_press_and_release() {
    for code in [RIGHT, ENTER, u32::from(b' '), TAB, u32::from(b'y')] {
        for mods in [0, SHIFT, CTRL, SHIFT | CTRL] {
            for state in [STATE_DOWN, STATE_UP] {
                assert_eq!(
                    decide(action::TYPE, Some(key(code, mods, state)), SHEET),
                    DROPPED,
                    "{code:#x} {mods} {state}"
                );
            }
        }
    }
    // Also when the app the keys are for does not run: the sheet comes first.
    let seen = Seen { sheet: true, running: false, window: false };
    assert_eq!(decide(action::TYPE, Some(press(RIGHT)), seen), DROPPED);
}

#[test]
fn a_key_for_an_app_without_a_window_is_not_running_and_else_goes_as_it_came() {
    assert_eq!(decide(action::TYPE, Some(press(RIGHT)), STOPPED), NOT_RUNNING);
    let starting = Seen { sheet: false, running: true, window: false };
    assert_eq!(decide(action::TYPE, Some(press(RIGHT)), starting), NOT_RUNNING);
    let event = KeyEvent { key: u32::from(b'R'), mods: SHIFT | CTRL, state: STATE_UP };
    let sent = decide(action::TYPE, Some(key(event.key, event.mods, event.state)), QUIET);
    assert_eq!(sent, Do::Key(event));
    assert_eq!(sent.result(), CONTROL_DONE);
    assert_eq!((NOT_ALLOWED.result(), DROPPED.result(), NOT_RUNNING.result()), (2, 1, 3));
}

// ---- The channels and their counts ---------------------------------------------------

fn control(channel: u32, action: u32, target: u32) -> Control {
    Control { channel, holder: 7, holder_row: launcher::ASSISTANT, action, target }
}

#[test]
fn sixteen_channels_are_served_and_a_seventeenth_has_no_place() {
    let mut controls = Controls::new();
    assert!(controls.is_empty());
    for n in 0..CONTROLS_MAX as u32 {
        assert_eq!(controls.add(control(0x2000 + n, action::TYPE, launcher::NOTES)), Some(n as usize));
        assert!(!controls.is_empty());
    }
    assert_eq!(controls.add(control(0x3000, action::TYPE, launcher::NOTES)), None);
    assert_eq!(controls.len(), 16);
    assert_eq!(controls.by_channel(0x2005), Some(5));
    assert_eq!(controls.by_channel(0x3000), None);
    // A place that is given up is used again.
    let (gone, counts) = controls.remove(5).unwrap();
    assert_eq!((gone.channel, counts), (0x2005, Counts::default()));
    assert!(controls.remove(5).is_none() && controls.get(5).is_none());
    assert_eq!(controls.by_channel(0x2005), None);
    assert_eq!(controls.add(control(0x3000, action::SEE, launcher::TICKER)), Some(5));
    assert_eq!(controls.places().collect::<Vec<_>>(), (0..16).collect::<Vec<usize>>());
}

#[test]
fn the_answers_of_a_channel_are_counted_by_their_kind() {
    let mut controls = Controls::new();
    let a = controls.add(control(0x2000, action::TYPE, launcher::NOTES)).unwrap();
    let b = controls.add(control(0x2001, action::SEE, launcher::NOTES)).unwrap();
    // The first answer of a channel is a line at once.
    assert_eq!(controls.counted(a, CONTROL_DONE, 1000), Some(Counts { done: 1, ..Counts::default() }));
    // What follows within 500 ms is counted and waits.
    assert_eq!(controls.counted(a, CONTROL_DROPPED, 1001), None);
    assert_eq!(controls.counted(a, CONTROL_NOT_ALLOWED, 1002), None);
    assert_eq!(controls.counted(a, CONTROL_NOT_RUNNING, 1499), None);
    assert_eq!(controls.counted(a, CONTROL_DONE, 1499), None);
    // The other channel has its own counts and its own 500 ms.
    assert_eq!(controls.counted(b, CONTROL_NOT_RUNNING, 1200), Some(Counts { not_running: 1, ..Counts::default() }));
    // When they have passed, the next answer is a line with everything so far.
    let all = Counts { done: 3, dropped: 1, not_allowed: 1, not_running: 1 };
    assert_eq!(controls.counted(a, CONTROL_DONE, 1500), Some(all));
    assert_eq!(controls.counted(a, CONTROL_DONE, 1501), None);
    // A result that is none, and a place that is none, count nothing.
    assert_eq!(controls.counted(a, 4, 9000), None);
    assert_eq!(controls.counted(9, CONTROL_DONE, 9000), None);
    let (_, counts) = controls.remove(a).unwrap();
    assert_eq!(counts, Counts { done: 4, ..all });
}

#[test]
fn counts_that_wait_are_written_when_their_500_ms_have_passed_without_another_answer() {
    let mut controls = Controls::new();
    let a = controls.add(control(0x2000, action::TYPE, launcher::NOTES)).unwrap();
    assert_eq!((controls.overdue(0), controls.next_line_ms()), (None, None));
    assert!(controls.counted(a, CONTROL_DONE, 1000).is_some());
    // Nothing waits: the line has everything.
    assert_eq!((controls.overdue(5000), controls.next_line_ms()), (None, None));
    assert_eq!(controls.counted(a, CONTROL_DONE, 1100), None);
    assert_eq!(controls.next_line_ms(), Some(1000 + LINE_MS));
    assert_eq!(controls.overdue(1499), None);
    assert_eq!(controls.overdue(1500), Some((a, Counts { done: 2, ..Counts::default() })));
    // Written once.
    assert_eq!((controls.overdue(1500), controls.overdue(9000), controls.next_line_ms()), (None, None, None));
    // The next 500 ms count from that line.
    assert_eq!(controls.counted(a, CONTROL_DONE, 1900), None);
    assert_eq!(controls.next_line_ms(), Some(2000));
}

#[test]
fn ten_thousand_refused_keys_are_a_few_lines() {
    let mut controls = Controls::new();
    let a = controls.add(control(0x2000, action::TYPE, launcher::NOTES)).unwrap();
    // 10,002 answers in two seconds.
    let lines = (0..10_002u64).filter(|n| controls.counted(a, CONTROL_DROPPED, n / 5).is_some()).count();
    assert!((4..=6).contains(&lines), "{lines} lines");
    let (_, counts) = controls.remove(a).unwrap();
    assert_eq!(counts, Counts { dropped: 10_002, ..Counts::default() });
}

// ---- The mark ---------------------------------------------------------------------------

#[test]
fn the_mark_names_the_apps_something_can_be_done_to_and_not_those_that_are_only_seen() {
    let mut controls = Controls::new();
    assert_eq!(controls.mark(), Mark { rows: [0; 2], shown: 0, more: 0 });
    assert!(!controls.mark().any());
    // Seeing an outline changes nothing in the app: no mark.
    let see = controls.add(control(0x2000, action::SEE, launcher::NOTES)).unwrap();
    assert!(!controls.mark().any());
    controls.add(control(0x2001, action::TYPE, launcher::TICKER)).unwrap();
    assert_eq!(controls.mark(), Mark { rows: [launcher::TICKER, 0], shown: 1, more: 0 });
    // An app is named once, whatever is held for it.
    controls.add(control(0x2002, action::END, launcher::TICKER)).unwrap();
    controls.add(control(0x2003, action::START, launcher::NOTES)).unwrap();
    assert_eq!(controls.mark(), Mark { rows: [launcher::TICKER, launcher::NOTES], shown: 2, more: 0 });
    // Two names, and a count for the rest.
    controls.add(control(0x2004, action::START, launcher::FAULTER)).unwrap();
    let mark = controls.mark();
    assert_eq!(mark, Mark { rows: [launcher::TICKER, launcher::NOTES], shown: 2, more: 1 });
    assert!(mark.any());
    // The mark goes with the last such channel.
    controls.remove(see);
    for place in [1, 2, 3, 4] {
        controls.remove(place);
    }
    assert!(!controls.mark().any());
}

#[test]
fn hands_off_takes_every_channel() {
    let mut controls = Controls::new();
    for n in 0..5 {
        controls.add(control(0x2000 + n, action::TYPE, launcher::NOTES)).unwrap();
    }
    let places: Vec<usize> = controls.places().collect();
    let closed: Vec<u32> =
        places.into_iter().filter_map(|place| controls.remove(place)).map(|(c, _)| c.channel).collect();
    assert_eq!(closed, [0x2000, 0x2001, 0x2002, 0x2003, 0x2004]);
    assert_eq!((controls.len(), controls.mark().any(), controls.next_line_ms()), (0, false, None));
}

// ---- A release follows its press ---------------------------------------------------

const R: u32 = b'r' as u32;

fn release(code: u32) -> Assist<'static> {
    key(code, 0, STATE_UP)
}

fn sent(code: u32, state: u32) -> Do {
    Do::Key(KeyEvent { key: code, mods: 0, state })
}

/// One channel to type in Notes, at place 0.
fn typing() -> Controls {
    let mut controls = Controls::new();
    assert_eq!(controls.add(control(0x2000, action::TYPE, launcher::NOTES)), Some(0));
    controls
}

/// A key message as `desktop` takes it: what is decided, and the answer noted.
fn take(controls: &mut Controls, msg: Assist<'static>, seen: Seen) -> Do {
    let what = controls.decide(0, Some(msg), seen);
    if let Assist::ControlKey { key, state, .. } = msg {
        controls.keyed(0, key, state, what.result());
    }
    what
}

#[test]
fn the_release_of_a_key_that_went_to_the_app_follows_it_under_a_sheet() {
    let mut controls = typing();
    // The press makes the app ask, and the sheet is open before the release comes.
    assert_eq!(take(&mut controls, press(R), QUIET), sent(R, STATE_DOWN));
    assert_eq!(take(&mut controls, release(R), SHEET), sent(R, STATE_UP));
    // Once: the key is up, and its next release is a key like any other.
    assert_eq!(take(&mut controls, release(R), SHEET), DROPPED);
    // And a press is dropped under the sheet whatever went before it.
    assert_eq!(take(&mut controls, press(R), SHEET), DROPPED);
    assert_eq!(take(&mut controls, release(R), SHEET), DROPPED);
}

#[test]
fn a_key_that_never_went_to_the_app_has_no_release_that_does() {
    let mut controls = typing();
    // Dropped under the sheet, press and release: the keys of an answer.
    for code in [RIGHT, ENTER] {
        assert_eq!(take(&mut controls, press(code), SHEET), DROPPED);
        assert_eq!(take(&mut controls, release(code), SHEET), DROPPED);
    }
    // A press the app's queue had no room for was answered `DROPPED` by `desktop`.
    assert_eq!(controls.decide(0, Some(press(R)), QUIET), sent(R, STATE_DOWN));
    controls.keyed(0, R, STATE_DOWN, CONTROL_DROPPED);
    assert_eq!(take(&mut controls, release(R), SHEET), DROPPED);
    // A press for an app without a window went nowhere.
    assert_eq!(take(&mut controls, press(R), STOPPED), NOT_RUNNING);
    assert_eq!(take(&mut controls, release(R), SHEET), DROPPED);
    // Another key's press does not carry this key's release.
    assert_eq!(take(&mut controls, press(R), QUIET), sent(R, STATE_DOWN));
    assert_eq!(take(&mut controls, release(u32::from(b'x')), SHEET), DROPPED);
    assert_eq!(take(&mut controls, release(R), SHEET), sent(R, STATE_UP));
}

#[test]
fn a_release_that_follows_its_press_is_still_checked_as_a_key() {
    let mut controls = typing();
    assert_eq!(take(&mut controls, press(R), QUIET), sent(R, STATE_DOWN));
    // The app's window is gone: there is nothing to follow the press to, and the key is forgotten.
    let gone = Seen { sheet: true, running: true, window: false };
    assert_eq!(take(&mut controls, release(R), gone), NOT_RUNNING);
    assert_eq!(take(&mut controls, release(R), SHEET), DROPPED);
    // A modifier that is none makes it no key at all, and the key stays down.
    assert_eq!(take(&mut controls, press(R), QUIET), sent(R, STATE_DOWN));
    assert_eq!(take(&mut controls, key(R, 0x80, STATE_UP), SHEET), NOT_ALLOWED);
    // The modifiers of the release are its own.
    let up = KeyEvent { key: R, mods: SHIFT, state: STATE_UP };
    assert_eq!(take(&mut controls, key(R, SHIFT, STATE_UP), SHEET), Do::Key(up));
    // A reserved key never goes to the app, so none is ever down.
    for state in [STATE_DOWN, STATE_UP] {
        assert_eq!(take(&mut controls, key(F12, 0, state), QUIET), NOT_ALLOWED);
        assert_eq!(take(&mut controls, key(F12, 0, state), SHEET), NOT_ALLOWED);
    }
}

#[test]
fn the_keys_that_are_down_are_those_of_one_channel() {
    let mut controls = typing();
    assert_eq!(controls.add(control(0x2001, action::TYPE, launcher::NOTES)), Some(1));
    assert_eq!(take(&mut controls, press(R), QUIET), sent(R, STATE_DOWN));
    // The other channel to the same app pressed nothing.
    assert_eq!(controls.decide(1, Some(release(R)), SHEET), DROPPED);
    // A channel that is given up takes its keys with it: the place is new.
    controls.remove(0);
    assert_eq!(controls.add(control(0x2002, action::TYPE, launcher::NOTES)), Some(0));
    assert_eq!(controls.decide(0, Some(release(R)), SHEET), DROPPED);
    // A place that is none serves nothing.
    assert_eq!(controls.decide(9, Some(press(R)), QUIET), NOT_ALLOWED);
    controls.keyed(9, R, STATE_DOWN, CONTROL_DONE);
}

#[test]
fn every_other_message_is_decided_as_before() {
    let mut controls = Controls::new();
    let actions = [action::START, action::SEE, action::TYPE, action::END];
    for (place, own) in actions.into_iter().enumerate() {
        assert_eq!(controls.add(control(0x2000 + place as u32, own, launcher::NOTES)), Some(place));
    }
    let messages =
        [Assist::ControlStart, Assist::ControlOutline, press(R), release(R), Assist::ControlEnd, Assist::HandsOff];
    for (place, own) in actions.into_iter().enumerate() {
        for msg in messages {
            for seen in [QUIET, STOPPED, SHEET] {
                assert_eq!(controls.decide(place, Some(msg), seen), decide(own, Some(msg), seen), "{own} {msg:?}");
            }
        }
        assert_eq!(controls.decide(place, None, QUIET), NOT_ALLOWED);
    }
}

#[test]
fn sixteen_keys_of_a_channel_can_be_down_and_one_more_is_not_followed() {
    assert_eq!(KEYS_DOWN, 16);
    let mut controls = typing();
    let codes: Vec<u32> = (0..=KEYS_DOWN as u32).map(|n| u32::from(b'a') + n).collect();
    for &code in &codes {
        assert_eq!(take(&mut controls, press(code), QUIET), sent(code, STATE_DOWN));
    }
    // A key pressed twice is down once.
    assert_eq!(take(&mut controls, press(codes[0]), QUIET), sent(codes[0], STATE_DOWN));
    let (last, rest) = codes.split_last().unwrap();
    assert_eq!(take(&mut controls, release(*last), SHEET), DROPPED);
    for &code in rest {
        assert_eq!(take(&mut controls, release(code), SHEET), sent(code, STATE_UP));
        assert_eq!(take(&mut controls, release(code), SHEET), DROPPED);
    }
    // With those up there is room again.
    assert_eq!(take(&mut controls, press(*last), QUIET), sent(*last, STATE_DOWN));
    assert_eq!(take(&mut controls, release(*last), SHEET), sent(*last, STATE_UP));
}
