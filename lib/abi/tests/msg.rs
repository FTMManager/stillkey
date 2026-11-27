//! The messages of docs/11 section 8.11: a round trip for each type, the
//! exact bytes of two, and every truncation of a valid message refused.

use stillkey_abi::msg::*;

fn list(kind: u32, remaining: u32, rows: &[(u64, u64, &[u8])]) -> Vec<u8> {
    let mut out = [0u8; MAX_MESSAGE];
    let mut builder = ListBuilder::new(&mut out, kind).unwrap();
    for (id, pid, path) in rows {
        assert!(builder.push(*id, *pid, path));
    }
    let len = builder.finish(remaining);
    out[..len].to_vec()
}

fn samples() -> Vec<(Vec<u8>, u32)> {
    let long = [b'p'; MAX_PATH];
    let grants = list(T_GRANT_LIST, 2, &[(7, 5, b"/docs/welcome.txt"), (9, 5, b"/docs/large.bin")]);
    let waiting = list(T_WAITING_LIST, 0, &[(1, 8, b"/docs/none-1.txt")]);
    let empty = list(T_GRANT_LIST, 0, &[]);
    let all = [
        (Msg::Launch { scenario: 4, flags: 1, registry_id: 9 }, T_LAUNCH),
        (Msg::NewClient { pid: 5, registry_id: 3 }, T_NEW_CLIENT),
        (Msg::NewChannels, T_NEW_CHANNELS),
        (Msg::TestEvent { code: 2 }, T_TEST_EVENT),
        (Msg::TestCue { pid: 5, code: 1 }, T_TEST_CUE),
        (Msg::Ready, T_READY),
        (Msg::Request { action: 1, path: b"/docs/welcome.txt" }, T_REQUEST),
        (Msg::Request { action: 1, path: b"" }, T_REQUEST),
        (Msg::Request { action: 1, path: &long }, T_REQUEST),
        (Msg::Reply { status: 3 }, T_REPLY),
        (Msg::Ask { request_id: 1, pid: 5, registry_id: 3, action: 1, path: b"/docs/secret.txt" }, T_ASK),
        (Msg::Ask { request_id: u64::MAX, pid: 5, registry_id: 3, action: 1, path: &long }, T_ASK),
        (Msg::Answer { request_id: 1, allow: 1 }, T_ANSWER),
        (Msg::Cancel { request_id: 1 }, T_CANCEL),
        (Msg::Outcome { request_id: 1, outcome: 2 }, T_RESULT),
        (Msg::ListGrants, T_LIST_GRANTS),
        (Msg::GrantList { count: 2, remaining: 2, entries: &grants[12..] }, T_GRANT_LIST),
        (Msg::GrantList { count: 0, remaining: 0, entries: &empty[12..] }, T_GRANT_LIST),
        (Msg::ListWaiting, T_LIST_WAITING),
        (Msg::WaitingList { count: 1, remaining: 0, entries: &waiting[12..] }, T_WAITING_LIST),
        (Msg::RevokeGrant { grant_id: 12 }, T_REVOKE_GRANT),
        (Msg::RevokeResult { status: 5 }, T_REVOKE_RESULT),
    ];
    all.iter()
        .map(|(msg, kind)| {
            let mut out = [0u8; MAX_MESSAGE];
            let len = msg.encode(&mut out).unwrap_or_else(|| panic!("{msg:?} does not encode"));
            assert_eq!(Msg::decode(&out[..len]), Some(*msg), "round trip of {msg:?}");
            (out[..len].to_vec(), *kind)
        })
        .collect()
}

#[test]
fn every_type_makes_the_round_trip_and_starts_with_its_number() {
    let samples = samples();
    let mut kinds: Vec<u32> = samples.iter().map(|(_, kind)| *kind).collect();
    kinds.dedup();
    assert_eq!(kinds, [1, 2, 3, 4, 5, 9, 10, 11, 20, 21, 22, 23, 30, 31, 32, 33, 34, 35]);
    for (bytes, kind) in &samples {
        assert_eq!(u32::from_le_bytes(bytes[..4].try_into().unwrap()), *kind);
        assert!(bytes.len() <= MAX_MESSAGE);
    }
}

#[test]
fn every_truncation_and_every_extension_of_a_valid_message_is_refused() {
    for (bytes, kind) in samples() {
        for len in 0..bytes.len() {
            assert_eq!(Msg::decode(&bytes[..len]), None, "type {kind} cut to {len} of {}", bytes.len());
        }
        let mut longer = bytes.clone();
        longer.push(0);
        assert_eq!(Msg::decode(&longer), None, "type {kind} with one byte more");
    }
}

#[test]
fn the_bytes_of_a_request_and_of_an_ask_are_those_of_the_table() {
    let mut out = [0u8; MAX_MESSAGE];
    let len = Msg::Request { action: 1, path: b"/a" }.encode(&mut out).unwrap();
    assert_eq!(&out[..len], &[10, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, b'/', b'a']);

    let ask = Msg::Ask { request_id: 0x0102, pid: 5, registry_id: 3, action: 1, path: b"/b" };
    let len = ask.encode(&mut out).unwrap();
    let mut want = vec![20, 0, 0, 0, 2, 1, 0, 0, 0, 0, 0, 0, 5, 0, 0, 0, 0, 0, 0, 0];
    want.extend([3, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, b'/', b'b']);
    assert_eq!(&out[..len], &want[..]);

    let len = Msg::TestCue { pid: 0x0A0B, code: 1 }.encode(&mut out).unwrap();
    assert_eq!(&out[..len], &[5, 0, 0, 0, 0x0B, 0x0A, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
}

#[test]
fn what_does_not_fit_is_not_encoded() {
    let mut out = [0u8; MAX_MESSAGE];
    let too_long = [b'p'; MAX_PATH + 1];
    assert_eq!(Msg::Request { action: 1, path: &too_long }.encode(&mut out), None);
    assert_eq!(Msg::Ask { request_id: 1, pid: 1, registry_id: 1, action: 1, path: &too_long }.encode(&mut out), None);
    // A buffer one byte short.
    let mut small = [0u8; 15];
    assert_eq!(Msg::Launch { scenario: 1, flags: 0, registry_id: 0 }.encode(&mut small), None);
    let mut exact = [0u8; 16];
    assert_eq!(Msg::Launch { scenario: 1, flags: 0, registry_id: 0 }.encode(&mut exact), Some(16));
    // A list whose entries are not what its count says.
    let rows = list(T_GRANT_LIST, 0, &[(1, 2, b"/x")]);
    assert_eq!(Msg::GrantList { count: 2, remaining: 0, entries: &rows[12..] }.encode(&mut out), None);
    assert_eq!(Msg::GrantList { count: 0, remaining: 0, entries: &rows[12..] }.encode(&mut out), None);
    assert_eq!(Msg::GrantList { count: 1, remaining: 0, entries: &rows[12..rows.len() - 1] }.encode(&mut out), None);
}

#[test]
fn a_message_of_an_unknown_type_or_with_a_false_length_is_refused() {
    for kind in [0u32, 6, 8, 12, 19, 24, 29, 36, u32::MAX] {
        assert_eq!(Msg::decode(&kind.to_le_bytes()), None, "type {kind}");
    }
    // path_len says more, less, and far more than the bytes that follow.
    assert_eq!(Msg::decode(&[10, 0, 0, 0, 1, 0, 0, 0, 3, 0, 0, 0, b'/', b'a']), None);
    assert_eq!(Msg::decode(&[10, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, b'/', b'a']), None);
    assert_eq!(Msg::decode(&[10, 0, 0, 0, 1, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, b'/', b'a']), None);
    // A count that the entries do not match.
    let mut rows = list(T_WAITING_LIST, 0, &[(1, 2, b"/x"), (3, 4, b"/y")]);
    rows[4] = 3;
    assert_eq!(Msg::decode(&rows), None);
    rows[4] = 1;
    assert_eq!(Msg::decode(&rows), None);
    // More than 512 bytes is never a message.
    assert_eq!(Msg::decode(&[0u8; MAX_MESSAGE + 1]), None);
}

#[test]
fn a_list_is_built_entry_by_entry_and_read_back_in_order() {
    let rows: [(u64, u64, &[u8]); 3] = [(1, 5, b"/docs/welcome.txt"), (2, 5, b""), (u64::MAX, 9, b"/z")];
    let bytes = list(T_GRANT_LIST, 4, &rows);
    let Some(Msg::GrantList { count, remaining, entries: part }) = Msg::decode(&bytes) else {
        panic!("the built list does not decode");
    };
    assert_eq!((count, remaining), (3, 4));
    let got: Vec<(u64, u64, &[u8])> = entries(part).map(|e| (e.id, e.pid, e.path)).collect();
    assert_eq!(got, rows);
    // A cut entry ends the walk.
    assert_eq!(entries(&part[..part.len() - 1]).count(), 2);
    assert_eq!(entries(&[]).count(), 0);
}

#[test]
fn a_list_builder_refuses_what_does_not_fit_and_stays_as_it_was() {
    let mut out = [0u8; MAX_MESSAGE];
    assert!(ListBuilder::new(&mut out, T_REPLY).is_none());
    assert!(ListBuilder::new(&mut out[..11], T_GRANT_LIST).is_none());

    let long = [b'p'; MAX_PATH];
    let mut builder = ListBuilder::new(&mut out, T_WAITING_LIST).unwrap();
    assert!(!builder.push(1, 1, &[b'p'; MAX_PATH + 1]));
    assert!(builder.push(1, 1, &long)); // 12 + 275 = 287
    assert!(!builder.push(2, 2, &long)); // 562 would pass 512
    assert!(builder.push(2, 2, &long[..205])); // 287 + 225 = 512
    assert!(!builder.push(3, 3, b""));
    let len = builder.finish(0);
    assert_eq!(len, 512);
    let Some(Msg::WaitingList { count: 2, remaining: 0, entries: part }) = Msg::decode(&out[..len]) else {
        panic!("the full list does not decode");
    };
    assert_eq!(entries(part).map(|e| e.path.len()).collect::<Vec<_>>(), [255, 205]);

    let mut small = [0u8; 40];
    let mut builder = ListBuilder::new(&mut small, T_GRANT_LIST).unwrap();
    assert!(builder.push(1, 1, b"12345678")); // 12 + 28 = 40
    assert!(!builder.push(2, 2, b""));
    assert_eq!(builder.finish(1), 40);
}

#[test]
fn the_codes_inside_messages() {
    assert_eq!((SCENARIO_NONE, SCENARIO_M3, SCENARIO_M3_DUP, SCENARIO_M3_BROKERKILL, SCENARIO_M3_PROBER), (0, 1, 2, 3, 4));
    assert_eq!(LAUNCH_SELF_TEST, 1);
    // docs/12 section 8.5.
    assert_eq!(
        (LAUNCH_WINDOW, LAUNCH_DESKTOP, LAUNCH_CONTRAST, LAUNCH_DEBUG, LAUNCH_PROBE),
        (2, 4, 8, 16, 32)
    );
    assert_eq!(
        [
            SCENARIO_M4,
            SCENARIO_M4_TWOGRANTS,
            SCENARIO_M4_IMPOSTER,
            SCENARIO_M4_WBPROBE,
            SCENARIO_M4_DESKTOPKILL,
            SCENARIO_M4_CONTRAST,
            SCENARIO_M4_DEBUG,
            SCENARIO_M4_MODE,
        ],
        [16, 17, 18, 19, 20, 21, 22, 23]
    );
    assert_eq!((EVENT_REVOKE_WELCOME, EVENT_KILL_BROKER, EVENT_FLOOD_IN_PLACE), (1, 2, 3));
    assert_eq!((OUTCOME_GRANTED, OUTCOME_NO_FILE), (1, 2));
}
