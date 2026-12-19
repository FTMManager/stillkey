//! What `modeld` does with its clients and their turns, without its
//! channels and without the link (docs/13 sections 8.4 and 9.4).
//!
//! The API these tests ask for, in `sk_assist::serve`:
//!
//!   MODEL_CLIENTS = 4, HELLO_WAIT_MS = 2_000, REPLY_WAIT_MS = 60_000
//!   Serve::new(up)                       (const) what the greeting found
//!   Serve::up() -> bool
//!   Serve::client(pid) -> Option<usize>  a new client's slot; it is sent `ModelState` with `up()`.
//!                                        `None`: no place for it, and its channel is closed
//!   Serve::pid(slot) -> Option<u64>
//!   Serve::clients()                     (slot, pid) of every client, in the order of the slots
//!   Serve::turn(slot, now) -> Turn       a `ModelTurn` came from the client
//!   Turn::Send                           it goes out now, as from the client's PID
//!   Turn::Keep                           it is kept for the slot until `Answer::next` names it
//!   Turn::No(why)                        the client is sent `NoModel`
//!   Serve::answer(pid, now) -> Answer    a `TEXT`, `CALL` or `NO_MODEL` frame came for `pid`
//!   Answer { to, next }                  the slot it is passed on to; the slot whose kept turn goes out now
//!   Serve::gone(slot)                    the client's channel closed
//!   Serve::deadline() -> Option<u64>     when the answer that is due is given up
//!   Serve::tick(now) -> Option<Lost>     the time has passed
//!   Serve::lost(why) -> Option<Lost>     the link is down from now on; `None` when it was
//!   Lost { why, flight, waiting }        the slot whose turn was out is sent `NoModel {why}`; each slot of
//!                                        `waiting` is sent `NoModel {down}`; then every client `ModelState` down

use sk_assist::serve::{Answer, HELLO_WAIT_MS, Lost, MODEL_CLIENTS, REPLY_WAIT_MS, Serve, Turn};
use stillkey_abi::assist::{NO_MODEL_BUSY, NO_MODEL_DOWN, NO_MODEL_TIMEOUT};

/// `modeld` with the link up and the clients of these PIDs, in slots 0 and up.
fn serving(pids: &[u64]) -> Serve {
    let mut serve = Serve::new(true);
    for (slot, &pid) in pids.iter().enumerate() {
        assert_eq!(serve.client(pid), Some(slot));
    }
    serve
}

fn nobody() -> Answer {
    Answer { to: None, next: None }
}

fn waiting(slots: &[usize]) -> [bool; MODEL_CLIENTS] {
    core::array::from_fn(|slot| slots.contains(&slot))
}

#[test]
fn the_numbers_of_the_service() {
    assert_eq!((MODEL_CLIENTS, HELLO_WAIT_MS, REPLY_WAIT_MS), (4, 2_000, 60_000));
}

// ---- Clients -----------------------------------------------------------------

#[test]
fn a_client_is_taken_on_and_is_told_the_state_of_the_link() {
    let mut serve = Serve::new(true);
    assert!(serve.up());
    assert_eq!(serve.clients().count(), 0);
    assert_eq!(serve.client(7), Some(0));
    assert_eq!(serve.client(9), Some(1));
    assert_eq!((serve.pid(0), serve.pid(1), serve.pid(2), serve.pid(MODEL_CLIENTS)), (Some(7), Some(9), None, None));
    assert_eq!(serve.clients().collect::<Vec<_>>(), [(0, 7), (1, 9)]);

    // With the link down a client is taken on all the same, and is told so.
    let mut serve = Serve::new(false);
    assert!(!serve.up());
    assert_eq!(serve.client(7), Some(0));
    assert!(!serve.up());
}

#[test]
fn the_fifth_client_has_no_place_until_one_has_gone() {
    let mut serve = serving(&[5, 6, 7, 8]);
    assert_eq!(serve.client(9), None);
    assert_eq!(serve.clients().count(), 4);
    serve.gone(2);
    assert_eq!((serve.pid(2), serve.clients().count()), (None, 3));
    // The next client has the place that was given back.
    assert_eq!(serve.client(9), Some(2));
    assert_eq!(serve.clients().collect::<Vec<_>>(), [(0, 5), (1, 6), (2, 9), (3, 8)]);
    // A place that is free, or that there is not, is given back without effect.
    serve.gone(2);
    serve.gone(2);
    serve.gone(MODEL_CLIENTS);
    assert_eq!(serve.clients().count(), 3);
}

#[test]
fn a_pid_that_is_served_already_or_that_no_frame_can_name_gets_no_channel() {
    let mut serve = serving(&[7]);
    // An answer is passed on by the PID: two channels of one PID would be one too many.
    assert_eq!(serve.client(7), None);
    // The frame names its client in four bytes.
    assert_eq!(serve.client(u64::from(u32::MAX) + 1), None);
    assert_eq!(serve.client(u64::MAX), None);
    assert_eq!(serve.client(u64::from(u32::MAX)), Some(1));
    assert_eq!(serve.clients().collect::<Vec<_>>(), [(0, 7), (1, u64::from(u32::MAX))]);
}

// ---- One turn at a time --------------------------------------------------------

#[test]
fn a_turn_goes_out_at_once_when_no_other_is_out() {
    let mut serve = serving(&[7]);
    assert_eq!(serve.deadline(), None);
    assert_eq!(serve.turn(0, 1_000), Turn::Send);
    assert_eq!(serve.deadline(), Some(61_000));
    // The answer goes to the client that asked, and nothing is due after it.
    assert_eq!(serve.answer(7, 5_000), Answer { to: Some(0), next: None });
    assert_eq!(serve.deadline(), None);
    // The next turn of the same client goes out like the first.
    assert_eq!(serve.turn(0, 6_000), Turn::Send);
    assert_eq!(serve.deadline(), Some(66_000));
}

#[test]
fn a_second_program_s_turn_waits_until_the_first_has_its_answer() {
    let mut serve = serving(&[7, 9]);
    assert_eq!(serve.turn(0, 1_000), Turn::Send);
    assert_eq!(serve.turn(1, 2_000), Turn::Keep);
    // The time that runs is the first turn's.
    assert_eq!(serve.deadline(), Some(61_000));
    // An answer for the one that waits is no answer to what is out.
    assert_eq!(serve.answer(9, 3_000), nobody());
    assert_eq!(serve.deadline(), Some(61_000));
    assert_eq!(serve.answer(7, 4_000), Answer { to: Some(0), next: Some(1) });
    // The second turn's time runs from when it went out.
    assert_eq!(serve.deadline(), Some(64_000));
    assert_eq!(serve.answer(9, 5_000), Answer { to: Some(1), next: None });
    assert_eq!(serve.deadline(), None);
}

#[test]
fn the_turns_that_wait_go_out_in_the_order_they_came() {
    let mut serve = serving(&[5, 6, 7, 8]);
    assert_eq!(serve.turn(1, 100), Turn::Send);
    for (at, slot) in [(200, 3), (300, 0), (400, 2)] {
        assert_eq!(serve.turn(slot, at), Turn::Keep);
    }
    assert_eq!(serve.answer(6, 1_000), Answer { to: Some(1), next: Some(3) });
    // The first client asks again: it comes after those that waited before it.
    assert_eq!(serve.turn(1, 1_100), Turn::Keep);
    assert_eq!(serve.answer(8, 2_000), Answer { to: Some(3), next: Some(0) });
    assert_eq!(serve.answer(5, 3_000), Answer { to: Some(0), next: Some(2) });
    assert_eq!(serve.answer(7, 4_000), Answer { to: Some(2), next: Some(1) });
    assert_eq!(serve.answer(6, 5_000), Answer { to: Some(1), next: None });
    assert_eq!(serve.deadline(), None);
}

#[test]
fn a_second_turn_of_a_client_before_its_answer_is_busy() {
    let mut serve = serving(&[7, 9]);
    assert_eq!(serve.turn(0, 1_000), Turn::Send);
    // Its turn is out.
    assert_eq!(serve.turn(0, 1_500), Turn::No(NO_MODEL_BUSY));
    assert_eq!(serve.deadline(), Some(61_000), "the first turn's time is not started again");
    // Its turn waits.
    assert_eq!(serve.turn(1, 2_000), Turn::Keep);
    assert_eq!(serve.turn(1, 2_500), Turn::No(NO_MODEL_BUSY));
    // Each has one answer due, not two.
    assert_eq!(serve.answer(7, 3_000), Answer { to: Some(0), next: Some(1) });
    assert_eq!(serve.answer(7, 3_100), nobody());
    assert_eq!(serve.answer(9, 4_000), Answer { to: Some(1), next: None });
    assert_eq!(serve.answer(9, 4_100), nobody());
}

#[test]
fn a_turn_of_a_slot_that_nobody_has_goes_nowhere() {
    let mut serve = serving(&[7]);
    for slot in [1, MODEL_CLIENTS, usize::MAX] {
        assert_eq!(serve.turn(slot, 1_000), Turn::No(NO_MODEL_DOWN), "slot {slot}");
    }
    assert_eq!(serve.deadline(), None);
    assert_eq!(serve.turn(0, 2_000), Turn::Send);
}

// ---- Answers nobody waits for ----------------------------------------------------

#[test]
fn an_answer_that_is_not_for_the_turn_that_is_out_is_dropped() {
    let mut serve = serving(&[7, 9]);
    // No turn is out.
    assert_eq!(serve.answer(7, 100), nobody());
    assert_eq!(serve.turn(0, 1_000), Turn::Send);
    // For a client that asked nothing, for a PID nobody has, and for no PID.
    for pid in [9, 99, 0, u32::MAX] {
        assert_eq!(serve.answer(pid, 2_000), nobody(), "pid {pid}");
    }
    assert_eq!(serve.deadline(), Some(61_000), "the turn that is out is still out");
    assert_eq!(serve.answer(7, 3_000), Answer { to: Some(0), next: None });
}

// ---- A client that goes ------------------------------------------------------------

#[test]
fn a_client_that_went_is_forgotten_with_the_turn_it_had_waiting() {
    let mut serve = serving(&[5, 6, 7]);
    assert_eq!(serve.turn(0, 100), Turn::Send);
    assert_eq!(serve.turn(1, 200), Turn::Keep);
    assert_eq!(serve.turn(2, 300), Turn::Keep);
    serve.gone(1);
    assert_eq!(serve.answer(5, 1_000), Answer { to: Some(0), next: Some(2) });
    assert_eq!(serve.answer(7, 2_000), Answer { to: Some(2), next: None });
    // The next client in its place has nothing waiting.
    assert_eq!(serve.client(9), Some(1));
    assert_eq!(serve.turn(1, 3_000), Turn::Send);
}

#[test]
fn the_answer_for_a_client_that_went_while_its_turn_was_out_is_dropped_and_the_next_turn_goes() {
    let mut serve = serving(&[7, 9]);
    assert_eq!(serve.turn(0, 1_000), Turn::Send);
    assert_eq!(serve.turn(1, 2_000), Turn::Keep);
    serve.gone(0);
    // The host still owes its one answer: nothing else goes out before it.
    assert_eq!(serve.deadline(), Some(61_000));
    // A new program has the place. The answer is not its own.
    assert_eq!(serve.client(11), Some(0));
    assert_eq!(serve.turn(0, 2_500), Turn::Keep);
    assert_eq!(serve.answer(7, 3_000), Answer { to: None, next: Some(1) });
    assert_eq!(serve.answer(9, 4_000), Answer { to: Some(1), next: Some(0) });
    assert_eq!(serve.answer(11, 5_000), Answer { to: Some(0), next: None });
}

// ---- The link goes down --------------------------------------------------------------

#[test]
fn with_the_link_down_every_turn_is_answered_no_model() {
    let mut serve = Serve::new(false);
    assert_eq!(serve.client(7), Some(0));
    assert_eq!(serve.turn(0, 1_000), Turn::No(NO_MODEL_DOWN));
    assert_eq!(serve.deadline(), None);
    assert_eq!(serve.answer(7, 2_000), nobody());
    assert_eq!((serve.tick(u64::MAX), serve.lost(NO_MODEL_DOWN)), (None, None));
}

#[test]
fn no_answer_in_sixty_seconds_is_a_timeout_and_the_link_is_down_from_then_on() {
    let mut serve = serving(&[5, 6, 7, 8]);
    assert_eq!(serve.turn(1, 1_000), Turn::Send);
    assert_eq!(serve.turn(3, 2_000), Turn::Keep);
    assert_eq!(serve.turn(0, 3_000), Turn::Keep);
    assert_eq!(serve.tick(60_999), None);
    assert!(serve.up());
    let lost = serve.tick(61_000);
    assert_eq!(lost, Some(Lost { why: NO_MODEL_TIMEOUT, flight: Some(1), waiting: waiting(&[0, 3]) }));
    assert_eq!((serve.up(), serve.deadline()), (false, None));
    // Every client is still served, and each is told.
    assert_eq!(serve.clients().count(), 4);
    // Said once.
    assert_eq!(serve.tick(61_001), None);
    assert_eq!(serve.tick(200_000), None);
    // The answer that comes late is nobody's, and no turn goes out again.
    assert_eq!(serve.answer(6, 62_000), nobody());
    for slot in 0..4 {
        assert_eq!(serve.turn(slot, 63_000), Turn::No(NO_MODEL_DOWN));
    }
    // A client taken on later is told that the link is down.
    serve.gone(2);
    assert_eq!(serve.client(9), Some(2));
    assert!(!serve.up());
}

#[test]
fn the_time_of_a_turn_runs_out_also_when_its_client_went() {
    let mut serve = serving(&[7, 9]);
    assert_eq!(serve.turn(0, 1_000), Turn::Send);
    assert_eq!(serve.turn(1, 2_000), Turn::Keep);
    serve.gone(0);
    assert_eq!(serve.tick(61_000), Some(Lost { why: NO_MODEL_TIMEOUT, flight: None, waiting: waiting(&[1]) }));
    assert!(!serve.up());
}

#[test]
fn the_time_of_the_turn_that_went_out_second_is_its_own() {
    let mut serve = serving(&[7, 9]);
    assert_eq!(serve.turn(0, 1_000), Turn::Send);
    assert_eq!(serve.turn(1, 2_000), Turn::Keep);
    assert_eq!(serve.answer(7, 50_000), Answer { to: Some(0), next: Some(1) });
    // 61 seconds after the first went out; 11 after the second did.
    assert_eq!(serve.tick(61_000), None);
    assert_eq!(serve.tick(109_999), None);
    assert_eq!(serve.tick(110_000), Some(Lost { why: NO_MODEL_TIMEOUT, flight: Some(1), waiting: waiting(&[]) }));
}

#[test]
fn time_that_passes_while_nothing_is_out_takes_nothing_down() {
    let mut serve = serving(&[7]);
    assert_eq!(serve.tick(u64::MAX), None);
    assert_eq!(serve.turn(0, u64::MAX - 10), Turn::Send);
    // A wait that would end after the end of time ends with it.
    assert_eq!(serve.deadline(), Some(u64::MAX));
    assert_eq!(serve.answer(7, u64::MAX - 5), Answer { to: Some(0), next: None });
    assert_eq!(serve.tick(u64::MAX), None);
    assert!(serve.up());
}

#[test]
fn the_caller_can_say_that_the_link_is_down() {
    // A write to the link failed while a turn was out and one waited.
    let mut serve = serving(&[7, 9]);
    assert_eq!(serve.turn(0, 1_000), Turn::Send);
    assert_eq!(serve.turn(1, 2_000), Turn::Keep);
    assert_eq!(serve.lost(NO_MODEL_DOWN), Some(Lost { why: NO_MODEL_DOWN, flight: Some(0), waiting: waiting(&[1]) }));
    assert_eq!((serve.up(), serve.deadline()), (false, None));
    assert_eq!(serve.lost(NO_MODEL_DOWN), None);
    // With nothing out and nothing waiting, the clients are told all the same.
    let mut serve = serving(&[7]);
    assert_eq!(serve.lost(NO_MODEL_DOWN), Some(Lost { why: NO_MODEL_DOWN, flight: None, waiting: waiting(&[]) }));
}
