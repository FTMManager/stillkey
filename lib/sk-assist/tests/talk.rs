//! The rows of the assistant's conversation (docs/13 section 9.5): what the
//! person typed, what the model said, and one row for each thing done. They
//! are kept in a store of a fixed size, the newest always whole.
//!
//! The API these tests ask for:
//!
//!   sk_assist::talk::{TALK_ROWS, TALK_BYTES}
//!   Kind::{You, Model, Done, Note}
//!   Row { kind, text: &[u8] }
//!   Talk::new() (const), .push(kind, text), .len(), .is_empty()
//!   Talk::rows() -> impl DoubleEndedIterator<Item = Row<'_>>      the oldest first

use sk_assist::talk::{Kind, Row, TALK_BYTES, TALK_ROWS, Talk};
use stillkey_abi::assist::TEXT_MAX;

fn rows(talk: &Talk) -> Vec<(Kind, Vec<u8>)> {
    talk.rows().map(|Row { kind, text }| (kind, text.to_vec())).collect()
}

#[test]
fn the_store_holds_what_four_of_the_longest_texts_need() {
    assert_eq!((TALK_ROWS, TALK_BYTES), (64, 16_384));
    assert_eq!(TALK_BYTES, 4 * TEXT_MAX);
}

#[test]
fn a_conversation_begins_with_no_row() {
    let talk = Talk::new();
    assert!(talk.is_empty());
    assert_eq!((talk.len(), talk.rows().count()), (0, 0));
}

#[test]
fn the_rows_come_back_in_the_order_they_were_added() {
    let mut talk = Talk::new();
    talk.push(Kind::You, b"open the welcome note");
    talk.push(Kind::Done, b"Asked for 3 things: 2 allowed");
    talk.push(Kind::Done, b"Started Notes");
    talk.push(Kind::Model, b"Done. It says hello.");
    talk.push(Kind::Note, b"No model is connected");
    assert!(!talk.is_empty());
    assert_eq!(talk.len(), 5);
    let want = [
        (Kind::You, b"open the welcome note".to_vec()),
        (Kind::Done, b"Asked for 3 things: 2 allowed".to_vec()),
        (Kind::Done, b"Started Notes".to_vec()),
        (Kind::Model, b"Done. It says hello.".to_vec()),
        (Kind::Note, b"No model is connected".to_vec()),
    ];
    assert_eq!(rows(&talk), want);
    // The surface is drawn from the bottom: the newest row first.
    let newest: Vec<Kind> = talk.rows().rev().map(|row| row.kind).collect();
    assert_eq!(newest, [Kind::Note, Kind::Model, Kind::Done, Kind::Done, Kind::You]);
}

#[test]
fn a_row_may_have_no_text_and_any_bytes() {
    let mut talk = Talk::new();
    talk.push(Kind::Model, b"");
    talk.push(Kind::Model, b"line one\nline two \xFF\x00");
    assert_eq!(rows(&talk), [(Kind::Model, vec![]), (Kind::Model, b"line one\nline two \xFF\x00".to_vec())]);
}

#[test]
fn the_oldest_row_goes_when_there_are_sixty_four() {
    let mut talk = Talk::new();
    for i in 0..TALK_ROWS {
        talk.push(Kind::You, format!("row {i}").as_bytes());
    }
    assert_eq!(talk.len(), 64);
    assert_eq!(rows(&talk)[0].1, b"row 0");
    talk.push(Kind::Done, b"row 64");
    assert_eq!(talk.len(), 64);
    let kept = rows(&talk);
    assert_eq!(
        (kept[0].1.as_slice(), kept[62].1.as_slice(), &kept[63]),
        (&b"row 1"[..], &b"row 63"[..], &(Kind::Done, b"row 64".to_vec()))
    );
    for i in 65..200 {
        talk.push(Kind::You, format!("row {i}").as_bytes());
    }
    let kept = rows(&talk);
    assert_eq!((kept.len(), kept[0].1.as_slice(), kept[63].1.as_slice()), (64, &b"row 136"[..], &b"row 199"[..]));
}

#[test]
fn the_oldest_rows_go_when_the_bytes_are_full_and_no_more_of_them_than_must() {
    let mut talk = Talk::new();
    for letter in [b'a', b'b', b'c', b'd'] {
        talk.push(Kind::Model, &[letter; TEXT_MAX]);
    }
    assert_eq!(talk.len(), 4);
    // One byte more than fits: the oldest long text goes, the three others stay.
    talk.push(Kind::You, b"x");
    let kept = rows(&talk);
    assert_eq!(kept.len(), 4);
    assert_eq!((kept[0].1[0], kept[0].1.len(), kept[2].1[0]), (b'b', TEXT_MAX, b'd'));
    assert_eq!(kept[3], (Kind::You, b"x".to_vec()));
    // The room that row left is used before another row goes.
    talk.push(Kind::Done, &[b'y'; TEXT_MAX - 1]);
    assert_eq!(talk.len(), 5);
    talk.push(Kind::Done, b"z");
    assert_eq!((talk.len(), rows(&talk)[0].1[0]), (5, b'c'));
    // A longest text after many short ones: as many of the oldest go as it needs.
    let mut talk = Talk::new();
    for i in 0..60 {
        talk.push(Kind::You, &[b'0' + (i % 10) as u8; 256]);
    }
    talk.push(Kind::Model, &[b'm'; TEXT_MAX]);
    let kept = rows(&talk);
    let bytes: usize = kept.iter().map(|(_, text)| text.len()).sum();
    assert_eq!((kept.len(), bytes), (49, 48 * 256 + TEXT_MAX));
    assert_eq!(kept[48], (Kind::Model, vec![b'm'; TEXT_MAX]));
    // The rows that stayed are the newest, whole and unchanged.
    for (at, (kind, text)) in kept[..48].iter().enumerate() {
        assert_eq!((*kind, text.as_slice()), (Kind::You, &[b'0' + ((12 + at) % 10) as u8; 256][..]), "row {at}");
    }
}

#[test]
fn a_text_longer_than_a_turn_can_carry_keeps_its_start() {
    let mut talk = Talk::new();
    let mut long = vec![b's'; TEXT_MAX];
    long.extend(b"tail");
    talk.push(Kind::Model, &long);
    assert_eq!(rows(&talk), [(Kind::Model, vec![b's'; TEXT_MAX])]);
}
