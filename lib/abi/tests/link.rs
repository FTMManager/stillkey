//! The frames of the model link (docs/13 section 8.4): the checksum, a round
//! trip for each kind, and a reader that finds the next whole frame in a
//! stream with noise, cut frames and broken frames in it.

use stillkey_abi::assist::{LINES_MAX, LinesBuf, TEXT_MAX, TOOLS_MAX};
use stillkey_abi::link::*;

fn lines(max: usize, rows: &[(u32, &[u8])]) -> LinesBuf {
    let mut buf = LinesBuf::new(max);
    for (action, target) in rows {
        assert!(buf.push(*action, target));
    }
    buf
}

fn encoded(frame: &Frame) -> Vec<u8> {
    let mut out = [0u8; FRAME_MAX];
    let len = frame.encode(&mut out).unwrap_or_else(|| panic!("{frame:?} does not encode"));
    out[..len].to_vec()
}

/// The one frame `stream` holds, and how many bytes the reader used.
fn only(stream: &[u8]) -> (Frame<'_>, usize) {
    match scan(stream) {
        Scan::Frame { frame, used } => (frame, used),
        Scan::More { skip } => panic!("no frame; skip={skip}"),
    }
}

fn samples() -> Vec<Vec<u8>> {
    let tools = lines(TOOLS_MAX, &[(2, b"notes"), (1, b"/docs/inject.txt")]);
    let three = lines(LINES_MAX, &[(2, b"notes"), (3, b"notes"), (4, b"notes")]);
    let typed = lines(LINES_MAX, &[(4, b"notes")]);
    let none = LinesBuf::new(LINES_MAX);
    let text = [b't'; TEXT_MAX];
    let all = [
        Frame::Hello { version: VERSION },
        Frame::Turn { client: 7, role: 1, tools: tools.lines(), text: b"open the welcome note" },
        Frame::Turn { client: u32::MAX, role: 2, tools: none.lines(), text: &text },
        Frame::HelloAck { version: VERSION },
        Frame::Text { client: 7, text: b"Done." },
        Frame::Text { client: 7, text: b"" },
        Frame::Call { client: 7, tool: 0x10, lines: three.lines(), text: b"" },
        Frame::Call { client: 7, tool: 4, lines: typed.lines(), text: &text },
        Frame::NoModel { client: 7, why: 3 },
    ];
    all.iter()
        .map(|frame| {
            let bytes = encoded(frame);
            assert_eq!(only(&bytes), (*frame, bytes.len()), "round trip of {frame:?}");
            bytes
        })
        .collect()
}

#[test]
fn the_checksum_is_the_one_of_zip() {
    assert_eq!(crc32(b""), 0);
    assert_eq!(crc32(b"a"), 0xE8B7_BE43);
    assert_eq!(crc32(b"abc"), 0x3524_41C2);
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
}

#[test]
fn every_kind_makes_the_round_trip_and_has_its_number_after_the_two_letters() {
    let kinds: Vec<u8> = samples().iter().map(|bytes| bytes[2]).collect();
    assert_eq!(kinds, [1, 2, 2, 0x81, 0x82, 0x82, 0x83, 0x83, 0x84]);
    for bytes in samples() {
        assert_eq!(&bytes[..2], b"SK");
        assert!(bytes.len() <= FRAME_MAX);
    }
}

#[test]
fn the_bytes_of_a_hello_are_the_letters_the_kind_the_length_the_version_and_the_checksum() {
    let bytes = encoded(&Frame::Hello { version: 1 });
    let mut want = vec![0x53, 0x4B, 1, 1, 0, 1];
    want.extend(crc32(&[1, 1, 0, 1]).to_le_bytes());
    assert_eq!(bytes, want);
}

#[test]
fn a_frame_cut_at_any_byte_is_no_frame_yet_and_costs_nothing() {
    for bytes in samples() {
        for len in 0..bytes.len() {
            assert_eq!(scan(&bytes[..len]), Scan::More { skip: 0 }, "cut to {len} of {}", bytes.len());
        }
    }
}

#[test]
fn noise_before_a_frame_is_passed_over_and_counted() {
    let frame = encoded(&Frame::Text { client: 7, text: b"Done." });
    for noise in [&b"\r\n"[..], b"S", b"SK", b"SKSK", b"SK\x82\xFF\xFF", b"boot text SK:KERNEL:LINK state=ready\r\n"] {
        let mut stream = noise.to_vec();
        stream.extend(&frame);
        let (found, used) = only(&stream);
        assert_eq!(found, Frame::Text { client: 7, text: b"Done." }, "after {noise:?}");
        assert_eq!(used, stream.len());
    }
    // Noise alone: all of it can go, but for a tail that could begin a frame.
    assert_eq!(scan(b"xyz"), Scan::More { skip: 3 });
    assert_eq!(scan(b"xyzS"), Scan::More { skip: 3 });
}

#[test]
fn a_frame_with_any_one_byte_changed_is_not_taken_and_the_next_one_is_found() {
    let first =
        encoded(&Frame::Call { client: 7, tool: 4, lines: lines(LINES_MAX, &[(4, b"notes")]).lines(), text: b"r" });
    let second = encoded(&Frame::NoModel { client: 9, why: 2 });
    for at in 0..first.len() {
        let mut stream = first.clone();
        stream[at] ^= 0x40;
        // A changed length can promise more bytes than the frame had: the
        // reader waits for them, so the stream goes on for long enough.
        for _ in 0..8 {
            stream.extend(&second);
        }
        let (found, used) = only(&stream);
        assert_eq!(found, Frame::NoModel { client: 9, why: 2 }, "byte {at} changed");
        assert_eq!(used, first.len() + second.len(), "byte {at} changed");
    }
}

#[test]
fn a_changed_length_that_promises_more_makes_the_reader_wait_for_those_bytes_and_no_longer() {
    let first = encoded(&Frame::Text { client: 7, text: b"abc" });
    let mut stream = first.clone();
    stream[3] ^= 0x40; // 9 bytes of payload become 73
    assert_eq!(scan(&stream), Scan::More { skip: 0 });
    stream.extend([0u8; 63]); // the frame had 18 bytes; the header now promises 82
    assert_eq!(scan(&stream), Scan::More { skip: 0 }, "one byte short of what the header promised");
    stream.push(0);
    assert!(matches!(scan(&stream), Scan::More { skip } if skip + 1 >= stream.len()), "the promise was not kept");
}

#[test]
fn a_length_above_the_limit_does_not_make_the_reader_wait() {
    // A header that promises 65,535 bytes: no stream may be held up for them.
    let mut stream = vec![0x53, 0x4B, 0x82, 0xFF, 0xFF];
    let good = encoded(&Frame::HelloAck { version: 1 });
    stream.extend(&good);
    assert_eq!(only(&stream), (Frame::HelloAck { version: 1 }, stream.len()));
    // One byte above the limit is refused the same way; the limit itself waits for its bytes.
    let over = (PAYLOAD_MAX as u16 + 1).to_le_bytes();
    assert_eq!(scan(&[0x53, 0x4B, 0x82, over[0], over[1]]), Scan::More { skip: 5 });
    let at = (PAYLOAD_MAX as u16).to_le_bytes();
    assert_eq!(scan(&[0x53, 0x4B, 0x82, at[0], at[1]]), Scan::More { skip: 0 });
}

#[test]
fn two_frames_in_a_row_are_read_one_after_the_other() {
    let first = encoded(&Frame::Text { client: 7, text: b"one" });
    let second = encoded(&Frame::Text { client: 7, text: b"two" });
    let mut stream = first.clone();
    stream.extend(&second);
    let (found, used) = only(&stream);
    assert_eq!((found, used), (Frame::Text { client: 7, text: b"one" }, first.len()));
    assert_eq!(only(&stream[used..]), (Frame::Text { client: 7, text: b"two" }, second.len()));
}

#[test]
fn a_frame_whose_checksum_holds_and_whose_payload_is_not_of_its_kind_is_passed_over() {
    // A TEXT whose text length says more than the payload has.
    let mut body = vec![0x82, 7, 0];
    body.extend([7, 0, 0, 0, 9, 0, b'x']);
    let mut stream = vec![0x53, 0x4B];
    stream.extend(&body);
    stream.extend(crc32(&body).to_le_bytes());
    // All of it can go, but for a last byte that could begin a frame.
    assert!(matches!(scan(&stream), Scan::More { skip } if skip + 1 >= stream.len()));
    // An unknown kind with a right checksum.
    let body = [0x7F, 0, 0];
    let mut stream = vec![0x53, 0x4B];
    stream.extend(body);
    stream.extend(crc32(&body).to_le_bytes());
    assert!(matches!(scan(&stream), Scan::More { skip } if skip + 1 >= stream.len()));
}

#[test]
fn a_text_or_a_list_above_its_limit_is_not_written() {
    let mut out = [0u8; FRAME_MAX];
    let long = [b't'; TEXT_MAX + 1];
    assert_eq!(Frame::Text { client: 7, text: &long }.encode(&mut out), None);
    // The longest turn fits a frame.
    let mut tools = LinesBuf::new(TOOLS_MAX);
    for _ in 0..TOOLS_MAX {
        assert!(tools.push(1, &[b'p'; 24]));
    }
    let text = [b't'; TEXT_MAX];
    let turn = Frame::Turn { client: 7, role: 2, tools: tools.lines(), text: &text };
    assert!(turn.encode(&mut out).is_some());
    // A buffer that is too small is refused, not overrun.
    let mut small = [0u8; 8];
    assert_eq!(Frame::Hello { version: 1 }.encode(&mut small), None);
}
