//! The scan-code decoder (docs/12 sections 8.6 and 8.8).

use sk_desk::keys::{Decoder, KeyEvent};
use stillkey_abi::keys::*;

fn feed(decoder: &mut Decoder, bytes: &[u8]) -> Vec<KeyEvent> {
    bytes.iter().filter_map(|&byte| decoder.take(byte)).collect()
}

fn events(bytes: &[u8]) -> Vec<KeyEvent> {
    feed(&mut Decoder::new(), bytes)
}

fn down(key: u32, mods: u32) -> KeyEvent {
    KeyEvent { key, mods, state: STATE_DOWN }
}

fn up(key: u32, mods: u32) -> KeyEvent {
    KeyEvent { key, mods, state: STATE_UP }
}

fn repeat(key: u32, mods: u32) -> KeyEvent {
    KeyEvent { key, mods, state: STATE_REPEAT }
}

fn ch(c: u8) -> u32 {
    u32::from(c)
}

#[test]
fn a_key_with_a_character_is_that_character_down_and_up() {
    assert_eq!(events(&[0x1E, 0x9E]), [down(ch(b'a'), 0), up(ch(b'a'), 0)]);
    assert_eq!(events(&[0x39, 0xB9]), [down(SPACE, 0), up(SPACE, 0)]);
}

#[test]
fn the_rows_of_the_us_layout_without_and_with_shift() {
    let rows: [(u8, &[u8], &[u8]); 4] = [
        (0x02, b"1234567890-=", b"!@#$%^&*()_+"),
        (0x10, b"qwertyuiop[]", b"QWERTYUIOP{}"),
        (0x1E, b"asdfghjkl;'`", b"ASDFGHJKL:\"~"),
        (0x2B, b"\\zxcvbnm,./", b"|ZXCVBNM<>?"),
    ];
    for (first, plain, shifted) in rows {
        for (at, (&p, &s)) in plain.iter().zip(shifted).enumerate() {
            let code = first + at as u8;
            assert_eq!(events(&[code]), [down(ch(p), 0)], "code {code:#x}");
            assert_eq!(events(&[0x2A, code]), [down(ch(s), SHIFT)], "code {code:#x} with Shift");
        }
    }
}

#[test]
fn the_keys_without_a_character() {
    let plain: [(u8, u32); 9] = [
        (0x01, ESC),
        (0x0E, BACKSPACE),
        (0x0F, TAB),
        (0x1C, ENTER),
        (0x3B, F1),
        (0x42, F8),
        (0x44, F10),
        (0x57, F11),
        (0x58, F12),
    ];
    for (code, key) in plain {
        assert_eq!(events(&[code, code | 0x80]), [down(key, 0), up(key, 0)], "code {code:#x}");
    }
    // Shift changes no key that has no character.
    assert_eq!(events(&[0x2A, 0x0F]), [down(TAB, SHIFT)]);
}

#[test]
fn the_extended_keys_come_with_their_prefix() {
    let extended: [(u8, u32); 11] = [
        (0x48, UP),
        (0x50, DOWN),
        (0x4B, LEFT),
        (0x4D, RIGHT),
        (0x47, HOME),
        (0x4F, END),
        (0x49, PAGE_UP),
        (0x51, PAGE_DOWN),
        (0x53, DELETE),
        (0x1C, ENTER),
        (0x35, ch(b'/')),
    ];
    for (code, key) in extended {
        assert_eq!(events(&[0xE0, code, 0xE0, code | 0x80]), [down(key, 0), up(key, 0)], "code E0 {code:#x}");
    }
    // Without the prefix those codes are the number pad, which is no key
    // here; with it, a code the table does not know is none either.
    for code in [0x47, 0x48, 0x49, 0x4B, 0x4D, 0x4F, 0x50, 0x51, 0x52, 0x53] {
        assert_eq!(events(&[code, code | 0x80]), [], "code {code:#x}");
    }
    assert_eq!(events(&[0xE0, 0x52, 0xE0, 0xD2, 0xE0, 0x5B, 0xE0, 0x1E]), []);
    // The prefix holds for one byte.
    assert_eq!(events(&[0xE0, 0x48, 0x1E]), [down(UP, 0), down(ch(b'a'), 0)]);
    // An extended key and the plain key of the same code are two keys.
    assert_eq!(events(&[0x1C, 0xE0, 0x1C, 0x9C]), [down(ENTER, 0), down(ENTER, 0), up(ENTER, 0)]);
}

#[test]
fn both_shifts_hold_the_modifier_until_the_last_is_let_go() {
    let mut decoder = Decoder::new();
    assert_eq!(feed(&mut decoder, &[0x2A, 0x36, 0xAA, 0x1E, 0x9E]), [down(ch(b'A'), SHIFT), up(ch(b'A'), SHIFT)]);
    assert_eq!(decoder.mods(), SHIFT);
    assert_eq!(feed(&mut decoder, &[0xB6, 0x1E]), [down(ch(b'a'), 0)]);
    assert_eq!(decoder.mods(), 0);
    // A modifier is no key event of its own, held or let go, left or right.
    assert_eq!(events(&[0x2A, 0xAA, 0x36, 0xB6, 0x1D, 0x9D, 0x38, 0xB8, 0xE0, 0x1D, 0xE0, 0x9D, 0xE0, 0x38]), []);
}

#[test]
fn ctrl_and_alt_on_either_side() {
    assert_eq!(events(&[0x1D, 0x58]), [down(F12, CTRL)]);
    assert_eq!(events(&[0xE0, 0x1D, 0x58]), [down(F12, CTRL)]);
    assert_eq!(events(&[0x38, 0x0F]), [down(TAB, ALT)]);
    assert_eq!(events(&[0xE0, 0x38, 0x0F, 0xE0, 0xB8, 0x8F]), [down(TAB, ALT), up(TAB, 0)]);
    // The right Ctrl let go does not let go of the left.
    assert_eq!(events(&[0x1D, 0xE0, 0x1D, 0xE0, 0x9D, 0x1E]), [down(ch(b'a'), CTRL)]);
}

#[test]
fn ctrl_shift_x_is_the_capital_with_both_modifiers() {
    let both = CTRL | SHIFT;
    assert_eq!(events(&[0x1D, 0x2A, 0x2D, 0xAD]), [down(ch(b'X'), both), up(ch(b'X'), both)]);
}

#[test]
fn a_key_held_is_a_repeat_and_keeps_the_key_of_its_press() {
    assert_eq!(
        events(&[0x1E, 0x1E, 0x1E, 0x9E]),
        [down(ch(b'a'), 0), repeat(ch(b'a'), 0), repeat(ch(b'a'), 0), up(ch(b'a'), 0)]
    );
    assert_eq!(events(&[0xE0, 0x50, 0xE0, 0x50]), [down(DOWN, 0), repeat(DOWN, 0)]);
    // Shift pressed while the key is held: the repeat and the release are
    // still of the key that was pressed, with the modifiers of their moment.
    assert_eq!(events(&[0x1E, 0x2A, 0x1E, 0x9E]), [down(ch(b'a'), 0), repeat(ch(b'a'), SHIFT), up(ch(b'a'), SHIFT)]);
    // Shift let go before the letter.
    assert_eq!(events(&[0x2A, 0x1E, 0xAA, 0x9E]), [down(ch(b'A'), SHIFT), up(ch(b'A'), 0)]);
    // After its release a key is new again.
    assert_eq!(events(&[0x1E, 0x9E, 0x1E]), [down(ch(b'a'), 0), up(ch(b'a'), 0), down(ch(b'a'), 0)]);
}

#[test]
fn an_up_without_a_down_is_no_event() {
    assert_eq!(events(&[0x9E]), []);
    assert_eq!(events(&[0xE0, 0xC8]), []);
    assert_eq!(events(&[0x1E, 0x9E, 0x9E]), [down(ch(b'a'), 0), up(ch(b'a'), 0)]);
    // The release of the plain Enter does not release the extended one.
    assert_eq!(events(&[0xE0, 0x1C, 0x9C, 0xE0, 0x9C]), [down(ENTER, 0), up(ENTER, 0)]);
}

#[test]
fn an_unknown_byte_is_dropped_and_changes_nothing() {
    for byte in [0x00, 0x37, 0x3A, 0x45, 0x46, 0x54, 0x59, 0x7F, 0xAA, 0xEE, 0xFA, 0xFC, 0xFE, 0xFF] {
        let mut decoder = Decoder::new();
        assert_eq!(feed(&mut decoder, &[byte, byte]), [], "byte {byte:#x}");
        assert_eq!(decoder.mods(), 0, "byte {byte:#x}");
        assert_eq!(feed(&mut decoder, &[0x1E]), [down(ch(b'a'), 0)], "after byte {byte:#x}");
    }
}

#[test]
fn the_made_up_shifts_are_dropped_and_are_no_shift() {
    // What some keyboards send around an arrow key.
    assert_eq!(events(&[0xE0, 0x2A, 0xE0, 0x48, 0xE0, 0xC8, 0xE0, 0xAA]), [down(UP, 0), up(UP, 0)]);
    assert_eq!(events(&[0xE0, 0x36, 0x1E]), [down(ch(b'a'), 0)]);
    assert_eq!(events(&[0xE0, 0xB6, 0xE0, 0xAA, 0x1E]), [down(ch(b'a'), 0)]);
    // A made-up release does not let go of a Shift that is held.
    assert_eq!(events(&[0x2A, 0xE0, 0xAA, 0x1E]), [down(ch(b'A'), SHIFT)]);
    assert_eq!(events(&[0x36, 0xE0, 0xB6, 0x1E]), [down(ch(b'A'), SHIFT)]);
}

#[test]
fn the_pause_sequence_is_dropped_whole() {
    let pause = [0xE1, 0x1D, 0x45, 0xE1, 0x9D, 0xC5];
    let mut decoder = Decoder::new();
    assert_eq!(feed(&mut decoder, &pause), []);
    // Its `1D` is not Ctrl.
    assert_eq!(decoder.mods(), 0);
    assert_eq!(feed(&mut decoder, &[0x1E]), [down(ch(b'a'), 0)]);
    // In the middle of other keys, and with Ctrl really held.
    let mut bytes = vec![0x1D];
    bytes.extend(pause);
    bytes.push(0x2D);
    assert_eq!(events(&bytes), [down(ch(b'x'), CTRL)]);
}

#[test]
fn every_event_is_a_key_of_the_table_whatever_the_bytes() {
    // Every pair and a third byte: nothing panics, and nothing that is not a
    // key comes out.
    for first in 0..=255u8 {
        for second in 0..=255u8 {
            let mut decoder = Decoder::new();
            for event in feed(&mut decoder, &[first, second, 0x1E, first, second]) {
                assert!(is_key(event.key), "{first:#x} {second:#x} gave key {:#x}", event.key);
                assert!(event.mods <= (SHIFT | CTRL | ALT) && event.state <= STATE_REPEAT);
            }
        }
    }
}
