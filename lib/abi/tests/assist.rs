//! The messages of stage 4b (docs/13 section 8.3): a round trip for each
//! type, the exact bytes of some, every truncation refused, and the limits
//! of a list of lines.

use stillkey_abi::assist::*;
use stillkey_abi::msg::MAX_MESSAGE;

fn lines(max: usize, rows: &[(u32, &[u8])]) -> LinesBuf {
    let mut buf = LinesBuf::new(max);
    for (action, target) in rows {
        assert!(buf.push(*action, target), "line {action} {target:?} does not fit");
    }
    buf
}

fn encoded(msg: &Assist) -> Vec<u8> {
    let mut out = [0u8; LARGE_MESSAGE];
    let len = msg.encode(&mut out).unwrap_or_else(|| panic!("{msg:?} does not encode"));
    assert_eq!(Assist::decode(&out[..len]), Some(*msg), "round trip of {msg:?}");
    out[..len].to_vec()
}

fn samples() -> Vec<(Vec<u8>, u32)> {
    let three = lines(LINES_MAX, &[(2, b"notes"), (3, b"notes"), (4, b"notes")]);
    let one = lines(LINES_MAX, &[(1, b"/docs/welcome.txt")]);
    let typed = lines(LINES_MAX, &[(4, b"notes")]);
    let none = LinesBuf::new(LINES_MAX);
    let tools = lines(TOOLS_MAX, &[(2, b"notes"), (1, b"/docs/inject.txt")]);
    let text = [b't'; TEXT_MAX];
    let mut statuses = [0u32; LINES_MAX];
    statuses[1] = 3;
    let mut ids = [0u64; TAKE_MAX];
    ids[0] = 7;
    ids[1] = u64::MAX;
    let all = [
        (Assist::RequestList { lines: three.lines() }, T_REQUEST_LIST),
        (Assist::RequestList { lines: none.lines() }, T_REQUEST_LIST),
        (Assist::ReplyList { count: 3, statuses }, T_REPLY_LIST),
        (Assist::Given { lines: one.lines() }, T_GIVEN),
        (Assist::AskList { request_id: 9, pid: 7, registry_id: 5, outside: 1, lines: three.lines() }, T_ASK_LIST),
        (Assist::AnswerList { request_id: 9, allow: 0b011, unserved: 0b010 }, T_ANSWER_LIST),
        (Assist::Give { pid: 7, lines: three.lines() }, T_GIVE),
        (Assist::Take { count: 2, ids }, T_TAKE),
        (Assist::HandsOff, T_HANDS_OFF),
        (Assist::HandsOffDone { revoked: 3 }, T_HANDS_OFF_DONE),
        (Assist::ControlStart, T_CONTROL_START),
        (Assist::ControlOutline, T_CONTROL_OUTLINE),
        (Assist::ControlKey { key: 0x113, mods: 1, state: 1 }, T_CONTROL_KEY),
        (Assist::ControlEnd, T_CONTROL_END),
        (Assist::ControlReply { result: CONTROL_DROPPED }, T_CONTROL_REPLY),
        (Assist::Outline { text: b"heading \"Notes\" \"\"\n" }, T_OUTLINE),
        (Assist::Outline { text: &text }, T_OUTLINE),
        (Assist::Outline { text: b"" }, T_OUTLINE),
        (Assist::ModelTurn { role: ROLE_USER, tools: tools.lines(), text: b"open the welcome note" }, T_MODEL_TURN),
        (Assist::ModelTurn { role: ROLE_RESULT, tools: none.lines(), text: &text }, T_MODEL_TURN),
        (Assist::ModelReply { tool: TOOL_TEXT, lines: none.lines(), text: b"Done." }, T_MODEL_REPLY),
        (Assist::ModelReply { tool: TOOL_ASK, lines: three.lines(), text: b"" }, T_MODEL_REPLY),
        (Assist::ModelReply { tool: 4, lines: typed.lines(), text: &text }, T_MODEL_REPLY),
        (Assist::NoModel { why: NO_MODEL_TIMEOUT }, T_NO_MODEL),
        (Assist::ModelState { up: 1 }, T_MODEL_STATE),
    ];
    all.iter().map(|(msg, kind)| (encoded(msg), *kind)).collect()
}

#[test]
fn every_type_makes_the_round_trip_and_starts_with_its_number() {
    let samples = samples();
    let mut kinds: Vec<u32> = samples.iter().map(|(_, kind)| *kind).collect();
    kinds.dedup();
    assert_eq!(kinds, [60, 61, 62, 63, 64, 65, 66, 67, 68, 70, 71, 72, 73, 74, 75, 76, 77, 78, 79]);
    for (bytes, kind) in &samples {
        assert_eq!(u32::from_le_bytes(bytes[..4].try_into().unwrap()), *kind);
        assert!(bytes.len() <= LARGE_MESSAGE);
    }
}

#[test]
fn every_truncation_and_every_extension_of_a_valid_message_is_refused() {
    for (bytes, kind) in samples() {
        for len in 0..bytes.len() {
            assert_eq!(Assist::decode(&bytes[..len]), None, "type {kind} cut to {len} of {}", bytes.len());
        }
        let mut longer = bytes.clone();
        longer.push(0);
        assert_eq!(Assist::decode(&longer), None, "type {kind} with one byte more");
    }
}

#[test]
fn only_the_three_kinds_with_a_text_pass_512_bytes() {
    for (bytes, kind) in samples() {
        let large = matches!(kind, T_OUTLINE | T_MODEL_TURN | T_MODEL_REPLY);
        assert!(large || bytes.len() <= MAX_MESSAGE, "type {kind} has {} bytes", bytes.len());
    }
    // The longest of each kind with a text fits the large buffer.
    let text = [b't'; TEXT_MAX];
    let mut tools = LinesBuf::new(TOOLS_MAX);
    for i in 0..TOOLS_MAX {
        assert!(tools.push(1, &[b'p'; TARGETS_MAX / TOOLS_MAX][..]), "tool {i}");
    }
    let turn = Assist::ModelTurn { role: ROLE_RESULT, tools: tools.lines(), text: &text };
    assert!(encoded(&turn).len() <= LARGE_MESSAGE);
    let mut eight = LinesBuf::new(LINES_MAX);
    for _ in 0..LINES_MAX {
        assert!(eight.push(1, &[b'p'; TARGETS_MAX / LINES_MAX][..]));
    }
    let reply = Assist::ModelReply { tool: TOOL_ASK, lines: eight.lines(), text: &text };
    assert!(encoded(&reply).len() <= LARGE_MESSAGE);
    // And the longest request of eight lines fits an ordinary message.
    let ask = Assist::AskList { request_id: u64::MAX, pid: u64::MAX, registry_id: 5, outside: 1, lines: eight.lines() };
    assert!(encoded(&ask).len() <= MAX_MESSAGE);
}

#[test]
fn the_bytes_of_a_request_list_and_of_a_control_key_are_those_of_the_table() {
    let two = lines(LINES_MAX, &[(2, b"notes"), (1, b"/a")]);
    let bytes = encoded(&Assist::RequestList { lines: two.lines() });
    let mut want = vec![60, 0, 0, 0, 2, 0, 0, 0, 11, 0, 0, 0];
    want.extend([2, 5]);
    want.extend(b"notes");
    want.extend([1, 2]);
    want.extend(b"/a");
    assert_eq!(bytes, want);

    let bytes = encoded(&Assist::ControlKey { key: 0x113, mods: 3, state: 1 });
    assert_eq!(bytes, [72, 0, 0, 0, 0x13, 1, 0, 0, 3, 0, 0, 0, 1, 0, 0, 0]);

    let bytes = encoded(&Assist::AnswerList { request_id: 0x0102, allow: 5, unserved: 4 });
    assert_eq!(bytes, [64, 0, 0, 0, 2, 1, 0, 0, 0, 0, 0, 0, 5, 0, 0, 0, 4, 0, 0, 0]);
}

#[test]
fn a_list_takes_its_number_of_lines_and_its_bytes_of_targets_and_no_more() {
    let mut buf = LinesBuf::new(LINES_MAX);
    for i in 0..LINES_MAX {
        assert!(buf.push(2, b"notes"), "line {i}");
    }
    assert!(!buf.push(2, b"notes"), "a ninth line");
    assert_eq!(buf.lines().count(), LINES_MAX as u32);

    let mut buf = LinesBuf::new(LINES_MAX);
    assert!(buf.push(1, &[b'p'; 255]));
    assert!(buf.push(1, &[b'p'; TARGETS_MAX - 255]));
    assert!(!buf.push(1, b"p"), "one byte above the targets a request may name");
    assert!(buf.push(2, b""), "an empty target costs nothing of the 384");
    assert!(!LinesBuf::new(LINES_MAX).push(1, &[b'p'; 256]), "a target of 256 bytes");
    assert!(!LinesBuf::new(LINES_MAX).push(256, b"notes"), "an action that is no byte");
    assert!(LinesBuf::new(LINES_MAX).push(255, b"notes"), "the last action that is a byte");
}

#[test]
fn the_lines_come_back_in_order_with_their_actions_and_targets() {
    let buf = lines(LINES_MAX, &[(2, b"notes"), (3, b"ticker"), (1, b"/docs/welcome.txt")]);
    let got: Vec<(u32, Vec<u8>)> = buf.lines().iter().map(|line| (line.action, line.target.to_vec())).collect();
    assert_eq!(got, [(2, b"notes".to_vec()), (3, b"ticker".to_vec()), (1, b"/docs/welcome.txt".to_vec())]);
    assert_eq!(buf.lines().get(1).map(|line| line.target), Some(&b"ticker"[..]));
    assert_eq!(buf.lines().get(3), None);
    assert!(!buf.lines().is_empty() && LinesBuf::new(LINES_MAX).lines().is_empty());
}

#[test]
fn a_message_whose_list_is_not_what_its_count_says_is_refused() {
    let two = lines(LINES_MAX, &[(2, b"notes"), (3, b"notes")]);
    let good = encoded(&Assist::RequestList { lines: two.lines() });
    // One line more than there is.
    let mut bad = good.clone();
    bad[4] = 3;
    assert_eq!(Assist::decode(&bad), None);
    // One line fewer: bytes are left over.
    let mut bad = good.clone();
    bad[4] = 1;
    assert_eq!(Assist::decode(&bad), None);
    // A count above eight, whatever follows.
    let mut nine = vec![60, 0, 0, 0, 9, 0, 0, 0, 18, 0, 0, 0];
    for _ in 0..9 {
        nine.extend([2, 0]);
    }
    assert_eq!(Assist::decode(&nine), None);
    // A length of the lines that is not the rest of the message.
    let mut bad = good.clone();
    bad[8] += 1;
    assert_eq!(Assist::decode(&bad), None);
}

#[test]
fn a_text_above_4096_bytes_is_neither_written_nor_read() {
    let long = [b't'; TEXT_MAX + 1];
    let mut out = [0u8; LARGE_MESSAGE];
    assert_eq!(Assist::Outline { text: &long }.encode(&mut out), None);
    let mut bytes = vec![75, 0, 0, 0];
    bytes.extend(((TEXT_MAX + 1) as u32).to_le_bytes());
    bytes.extend(long);
    assert_eq!(Assist::decode(&bytes), None);
}

#[test]
fn a_take_names_at_most_sixteen_grants_and_a_reply_list_at_most_eight_lines() {
    let mut out = [0u8; LARGE_MESSAGE];
    assert_eq!(Assist::Take { count: 17, ids: [1; TAKE_MAX] }.encode(&mut out), None);
    assert_eq!(Assist::ReplyList { count: 9, statuses: [0; LINES_MAX] }.encode(&mut out), None);
    // What is past the count does not travel: it comes back as zero.
    let len = Assist::Take { count: 1, ids: [5; TAKE_MAX] }.encode(&mut out).unwrap();
    let mut ids = [0u64; TAKE_MAX];
    ids[0] = 5;
    assert_eq!(Assist::decode(&out[..len]), Some(Assist::Take { count: 1, ids }));
}

#[test]
fn no_message_of_an_earlier_stage_reads_as_one_of_these_and_none_of_these_as_one_of_theirs() {
    use stillkey_abi::msg::Msg;
    for (bytes, kind) in samples() {
        if bytes.len() <= MAX_MESSAGE {
            assert_eq!(Msg::decode(&bytes), None, "type {kind}");
        }
    }
    let mut out = [0u8; MAX_MESSAGE];
    let len = Msg::Reply { status: 3 }.encode(&mut out).unwrap();
    assert_eq!(Assist::decode(&out[..len]), None);
}
