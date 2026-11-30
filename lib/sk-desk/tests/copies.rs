//! The queue of text copies (docs/12 section 8.7).

use sk_desk::copies::{BUDGET, Copies, LINE_MAX, QUEUE, WINDOW_MS};

/// Every line the budget allows at `now`.
fn drain(copies: &mut Copies, now: u64) -> Vec<String> {
    let mut lines = Vec::new();
    while let Some(text) = copies.next(now) {
        lines.push(text.as_str().to_string());
    }
    lines
}

#[test]
fn lines_come_out_in_the_order_they_went_in() {
    let mut copies = Copies::new("SK:DESKTOP");
    assert_eq!(copies.next(0), None);
    assert_eq!(copies.wake(), None);
    for n in 0..5 {
        copies.event(format_args!("line {n}"));
    }
    assert_eq!(copies.len(), 5);
    assert_eq!(drain(&mut copies, 0), ["line 0", "line 1", "line 2", "line 3", "line 4"]);
    assert!(copies.is_empty());
    assert_eq!(copies.wake(), None);
}

#[test]
fn a_window_gives_2048_bytes_and_the_rest_follows_in_the_next() {
    let mut copies = Copies::new("SK:DESKTOP");
    let line = "x".repeat(100);
    for _ in 0..30 {
        copies.event(format_args!("{line}"));
    }
    // The first window begins with the first line: 20 lines are 2000 bytes,
    // and the 21st would pass the budget.
    assert_eq!(BUDGET, 2048);
    assert_eq!(drain(&mut copies, 250).len(), 20);
    assert_eq!(copies.len(), 10);
    assert_eq!(copies.wake(), Some(250 + WINDOW_MS));
    assert_eq!(drain(&mut copies, 250 + WINDOW_MS - 1).len(), 0);
    assert_eq!(drain(&mut copies, 250 + WINDOW_MS).len(), 10);
    assert_eq!(copies.wake(), None);

    // The windows keep their beat when nothing was written for a while: at
    // 5300 the window that began at 5250 is counted.
    for _ in 0..25 {
        copies.event(format_args!("{line}"));
    }
    assert_eq!(drain(&mut copies, 5300).len(), 20);
    assert_eq!(copies.wake(), Some(6250));
    assert_eq!(drain(&mut copies, 6249).len(), 0);
    assert_eq!(drain(&mut copies, 6250).len(), 5);
}

#[test]
fn a_line_that_exactly_fills_the_window_is_written() {
    let mut copies = Copies::new("SK:DESKTOP");
    let line = "y".repeat(LINE_MAX);
    for _ in 0..9 {
        copies.event(format_args!("{line}"));
    }
    // Eight lines of 256 bytes are the whole budget.
    assert_eq!(drain(&mut copies, 0).len(), 8);
    assert_eq!(drain(&mut copies, 999).len(), 0);
    assert_eq!(drain(&mut copies, 1000).len(), 1);
}

#[test]
fn a_state_line_is_written_only_when_it_differs_from_the_last_of_its_slot() {
    let mut copies = Copies::new("SK:DESKTOP");
    copies.state(0, format_args!("LAUNCHER sel=0"));
    copies.state(1, format_args!("BAR running=1"));
    copies.state(0, format_args!("LAUNCHER sel=0"));
    copies.state(1, format_args!("BAR running=1"));
    assert_eq!(drain(&mut copies, 0), ["LAUNCHER sel=0", "BAR running=1"]);
    // Written already, and still the same.
    copies.state(0, format_args!("LAUNCHER sel=0"));
    assert!(copies.is_empty());
    copies.state(0, format_args!("LAUNCHER sel=1"));
    copies.state(0, format_args!("LAUNCHER sel=0"));
    assert_eq!(drain(&mut copies, 0), ["LAUNCHER sel=1", "LAUNCHER sel=0"]);
    // The same text in another slot is another line.
    copies.state(2, format_args!("LAUNCHER sel=0"));
    assert_eq!(drain(&mut copies, 0), ["LAUNCHER sel=0"]);
    // An event is written every time.
    copies.event(format_args!("FRONT view=launcher"));
    copies.event(format_args!("FRONT view=launcher"));
    assert_eq!(drain(&mut copies, 0).len(), 2);
    // A slot that does not exist is compared with nothing.
    copies.state(99, format_args!("odd"));
    copies.state(99, format_args!("odd"));
    assert_eq!(drain(&mut copies, 0).len(), 2);
}

#[test]
fn forget_has_every_state_line_written_anew() {
    let mut copies = Copies::new("SK:WORKBENCH");
    copies.state(0, format_args!("HEADER grants=1"));
    copies.state(1, format_args!("VIEW pid=5"));
    assert_eq!(drain(&mut copies, 0).len(), 2);
    copies.forget();
    copies.state(0, format_args!("HEADER grants=1"));
    copies.state(1, format_args!("VIEW pid=5"));
    assert_eq!(drain(&mut copies, 0), ["HEADER grants=1", "VIEW pid=5"]);
}

#[test]
fn a_waiting_shown_line_is_replaced_by_a_newer_one_for_the_same_program() {
    let mut copies = Copies::new("SK:DESKTOP");
    copies.shown(5, 1);
    copies.event(format_args!("between"));
    copies.shown(6, 1);
    for seq in 2..=900 {
        copies.shown(5, seq);
    }
    assert_eq!(copies.len(), 3);
    assert_eq!(drain(&mut copies, 0), ["SK:DESKTOP:SHOWN pid=5 seq=900", "between", "SK:DESKTOP:SHOWN pid=6 seq=1"]);
    // One that was written is not there to replace: the next is a new line.
    copies.shown(5, 901);
    copies.shown(5, 902);
    assert_eq!(drain(&mut copies, 0), ["SK:DESKTOP:SHOWN pid=5 seq=902"]);
}

#[test]
fn a_line_that_finds_the_queue_full_is_counted_and_reported_when_there_is_room() {
    let mut copies = Copies::new("SK:DESKTOP");
    for n in 0..QUEUE + 3 {
        copies.event(format_args!("{n}"));
    }
    assert_eq!(copies.len(), QUEUE);
    assert_eq!(copies.lost(), 3);
    // A state line that found no room is not remembered as written.
    copies.state(0, format_args!("BAR"));
    assert_eq!(copies.lost(), 4);

    assert_eq!(copies.next(0).unwrap().as_str(), "0");
    assert_eq!(copies.lost(), 0);
    assert_eq!(copies.len(), QUEUE);
    let rest = drain(&mut copies, 0);
    assert_eq!(rest.len(), QUEUE);
    assert_eq!(rest[0], "1");
    assert_eq!(rest[QUEUE - 2], (QUEUE - 1).to_string());
    assert_eq!(rest[QUEUE - 1], "SK:DESKTOP:COPIES lost=4");
    copies.state(0, format_args!("BAR"));
    assert_eq!(drain(&mut copies, 0), ["BAR"]);
}

#[test]
fn the_lost_line_carries_the_name_of_its_program() {
    let mut copies = Copies::new("SK:WORKBENCH");
    for n in 0..=QUEUE {
        copies.event(format_args!("{n}"));
    }
    let lines = drain(&mut copies, 0);
    assert_eq!(lines.last().map(String::as_str), Some("SK:WORKBENCH:COPIES lost=1"));
}

#[test]
fn a_line_longer_than_256_bytes_is_cut() {
    let mut copies = Copies::new("SK:DESKTOP");
    let long = "z".repeat(LINE_MAX + 40);
    copies.event(format_args!("{long}"));
    let text = copies.next(0).unwrap();
    assert_eq!(text.len(), LINE_MAX);
    assert!(text.cut());
}

#[test]
fn a_framed_line_is_compared_without_the_number_of_its_frame() {
    let mut copies = Copies::new("SK:WORKBENCH");
    copies.framed(0, "HEADER", 1, format_args!("grants={}", 1));
    copies.framed(1, "VIEW", 1, format_args!("pid=5"));
    // The frames 2 and 3 show the same header; the view changed in frame 3.
    copies.framed(0, "HEADER", 2, format_args!("grants={}", 1));
    copies.framed(1, "VIEW", 2, format_args!("pid=5"));
    copies.framed(0, "HEADER", 3, format_args!("grants={}", 1));
    copies.framed(1, "VIEW", 3, format_args!("pid=6"));
    assert_eq!(
        drain(&mut copies, 0),
        ["SK:WORKBENCH:HEADER seq=1 grants=1", "SK:WORKBENCH:VIEW seq=1 pid=5", "SK:WORKBENCH:VIEW seq=3 pid=6"]
    );
    // Another kind in the same slot is another line, and so is the same
    // line after `forget`.
    copies.framed(0, "GRANT", 4, format_args!("grants={}", 1));
    copies.forget();
    copies.framed(0, "GRANT", 5, format_args!("grants={}", 1));
    assert_eq!(drain(&mut copies, 0), ["SK:WORKBENCH:GRANT seq=4 grants=1", "SK:WORKBENCH:GRANT seq=5 grants=1"]);
}

#[test]
fn a_slot_that_is_forgotten_has_its_line_again() {
    let mut copies = Copies::new("SK:WORKBENCH");
    copies.framed(2, "CRASH", 1, format_args!("pid=5"));
    copies.framed(3, "GRANT", 1, format_args!("grant=1"));
    copies.forget_slot(2);
    copies.forget_slot(99);
    copies.framed(2, "CRASH", 2, format_args!("pid=5"));
    copies.framed(3, "GRANT", 2, format_args!("grant=1"));
    assert_eq!(
        drain(&mut copies, 0),
        ["SK:WORKBENCH:CRASH seq=1 pid=5", "SK:WORKBENCH:GRANT seq=1 grant=1", "SK:WORKBENCH:CRASH seq=2 pid=5"]
    );
}
