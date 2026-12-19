//! The line the person types in (docs/13 section 9.5).
//!
//! The API these tests ask for, in `sk_assist::entry`:
//!
//!   Typed::{Nothing, Changed, Enter}
//!   Entry::new()                         const
//!   Entry::key(key, mods, state) -> Typed
//!   Entry::text() -> &[u8], is_empty(), clear()
//!   Entry::tail(cells) -> &str           the end of the text that a field of `cells` cells shows

use sk_assist::entry::{Entry, Typed};
use stillkey_abi::assist::TEXT_MAX;
use stillkey_abi::keys::{
    ALT, BACKSPACE, CTRL, DELETE, DOWN, ENTER, ESC, F1, F12, SHIFT, SPACE, STATE_DOWN, STATE_REPEAT, STATE_UP, TAB, UP,
};

fn typed(entry: &mut Entry, text: &str) {
    for byte in text.bytes() {
        assert_eq!(entry.key(u32::from(byte), 0, STATE_DOWN), Typed::Changed);
        assert_eq!(entry.key(u32::from(byte), 0, STATE_UP), Typed::Nothing);
    }
}

#[test]
fn a_line_begins_empty() {
    let entry = Entry::new();
    assert!(entry.is_empty());
    assert_eq!(entry.text(), b"");
    assert_eq!(entry.tail(10), "");
}

#[test]
fn a_key_with_a_character_adds_it_when_it_goes_down_or_repeats() {
    let mut entry = Box::new(Entry::new());
    typed(&mut entry, "open notes");
    assert_eq!(entry.text(), b"open notes");
    assert!(!entry.is_empty());
    assert_eq!(entry.key(u32::from(b'!'), 0, STATE_REPEAT), Typed::Changed);
    assert_eq!(entry.key(u32::from(b'!'), 0, STATE_REPEAT), Typed::Changed);
    assert_eq!(entry.text(), b"open notes!!");
    // Every character from space to `~`.
    let mut entry = Box::new(Entry::new());
    for key in SPACE..=0x7E {
        assert_eq!(entry.key(key, 0, STATE_DOWN), Typed::Changed, "key={key:#x}");
    }
    assert_eq!(entry.text().len(), 95);
    assert_eq!((entry.text()[0], entry.text()[94]), (b' ', b'~'));
}

#[test]
fn shift_is_in_the_key_already_and_a_chord_is_no_text() {
    let mut entry = Box::new(Entry::new());
    assert_eq!(entry.key(u32::from(b'A'), SHIFT, STATE_DOWN), Typed::Changed);
    assert_eq!(entry.key(u32::from(b'?'), SHIFT, STATE_DOWN), Typed::Changed);
    assert_eq!(entry.text(), b"A?");
    for mods in [CTRL, ALT, CTRL | SHIFT, ALT | SHIFT, CTRL | ALT] {
        assert_eq!(entry.key(u32::from(b'x'), mods, STATE_DOWN), Typed::Nothing, "mods={mods}");
        assert_eq!(entry.key(BACKSPACE, mods, STATE_DOWN), Typed::Nothing, "mods={mods}");
        assert_eq!(entry.key(ENTER, mods, STATE_DOWN), Typed::Nothing, "mods={mods}");
    }
    assert_eq!(entry.text(), b"A?");
}

#[test]
fn a_key_without_a_character_adds_nothing() {
    let mut entry = Box::new(Entry::new());
    typed(&mut entry, "a");
    for key in [0, 0x1F, 0x7F, 0x80, 0xFF, ESC, TAB, DELETE, UP, DOWN, F1, F12, 0x1_0041, u32::MAX] {
        for state in [STATE_DOWN, STATE_REPEAT, STATE_UP] {
            assert_eq!(entry.key(key, 0, state), Typed::Nothing, "key={key:#x} state={state}");
        }
    }
    assert_eq!(entry.text(), b"a");
    // A state that is none.
    assert_eq!(entry.key(u32::from(b'b'), 0, 3), Typed::Nothing);
    assert_eq!(entry.text(), b"a");
}

#[test]
fn backspace_takes_the_last_character_away() {
    let mut entry = Box::new(Entry::new());
    typed(&mut entry, "abc");
    assert_eq!(entry.key(BACKSPACE, 0, STATE_DOWN), Typed::Changed);
    assert_eq!(entry.key(BACKSPACE, 0, STATE_UP), Typed::Nothing);
    assert_eq!(entry.text(), b"ab");
    assert_eq!(entry.key(BACKSPACE, 0, STATE_REPEAT), Typed::Changed);
    assert_eq!(entry.key(BACKSPACE, SHIFT, STATE_DOWN), Typed::Changed);
    assert!(entry.is_empty());
    // Nothing is left to take.
    assert_eq!(entry.key(BACKSPACE, 0, STATE_DOWN), Typed::Nothing);
    assert!(entry.is_empty());
}

#[test]
fn enter_is_told_once_and_leaves_the_text() {
    let mut entry = Box::new(Entry::new());
    typed(&mut entry, "go on");
    assert_eq!(entry.key(ENTER, 0, STATE_DOWN), Typed::Enter);
    assert_eq!(entry.text(), b"go on");
    // A key that is held does not send again, and its release is nothing.
    assert_eq!(entry.key(ENTER, 0, STATE_REPEAT), Typed::Nothing);
    assert_eq!(entry.key(ENTER, 0, STATE_UP), Typed::Nothing);
    entry.clear();
    assert!(entry.is_empty());
    assert_eq!(entry.text(), b"");
    // An empty line says it too: who takes the text decides.
    assert_eq!(entry.key(ENTER, 0, STATE_DOWN), Typed::Enter);
}

#[test]
fn a_line_takes_what_a_turn_can_carry_and_no_more() {
    let mut entry = Box::new(Entry::new());
    for _ in 0..TEXT_MAX {
        assert_eq!(entry.key(u32::from(b'x'), 0, STATE_DOWN), Typed::Changed);
    }
    assert_eq!(entry.text().len(), TEXT_MAX);
    assert_eq!(entry.key(u32::from(b'y'), 0, STATE_DOWN), Typed::Nothing);
    assert_eq!(entry.text().len(), TEXT_MAX);
    assert!(entry.text().iter().all(|&byte| byte == b'x'));
    // There is room again after a character went.
    assert_eq!(entry.key(BACKSPACE, 0, STATE_DOWN), Typed::Changed);
    assert_eq!(entry.key(u32::from(b'y'), 0, STATE_DOWN), Typed::Changed);
    assert_eq!(entry.text()[TEXT_MAX - 1], b'y');
}

#[test]
fn a_field_shows_the_end_of_a_text_that_is_longer_than_it() {
    let mut entry = Box::new(Entry::new());
    typed(&mut entry, "open the welcome note");
    assert_eq!(entry.tail(40), "open the welcome note");
    assert_eq!(entry.tail(21), "open the welcome note");
    assert_eq!(entry.tail(20), "pen the welcome note");
    assert_eq!(entry.tail(4), "note");
    assert_eq!(entry.tail(1), "e");
    assert_eq!(entry.tail(0), "");
}
