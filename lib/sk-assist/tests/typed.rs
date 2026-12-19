//! The text of a `type` call, as the keys it is (docs/13 section 9.5).
//!
//! The API these tests ask for:
//!
//!   stillkey_abi::keys::of_name(name) -> Option<u32>   the key a name of `keys::name` stands for; a word
//!                                                      in any case, a single character as it is
//!   sk_assist::typed::Stroke { key, mods }             one key, pressed and released
//!   sk_assist::typed::strokes(text) -> Option<Strokes> `None`: the text is no text of this form, and
//!                                                      nothing of it is sent
//!   Strokes: Iterator<Item = Stroke> + Clone

use sk_assist::typed::{Stroke, strokes};
use stillkey_abi::keys::{
    self, ALT, BACKSPACE, CTRL, DELETE, DOWN, END, ENTER, ESC, F1, F8, F10, F12, HOME, LEFT, PAGE_DOWN, PAGE_UP, RIGHT,
    SHIFT, SPACE, TAB, UP,
};

fn typed(text: &[u8]) -> Option<Vec<(u32, u32)>> {
    strokes(text).map(|strokes| strokes.map(|Stroke { key, mods }| (key, mods)).collect())
}

fn plain(text: &[u8]) -> Vec<(u32, u32)> {
    text.iter().map(|&byte| (u32::from(byte), 0)).collect()
}

// ---- The names of the keys -----------------------------------------------------

#[test]
fn every_key_is_the_key_of_its_name() {
    let mut buf = [0u8; 3];
    let mut keys_with_names = 0;
    for key in 0..0x200 {
        if !keys::is_key(key) {
            continue;
        }
        keys_with_names += 1;
        let name = keys::name(key, &mut buf).to_string();
        assert_eq!(keys::of_name(name.as_bytes()), Some(key), "{name}");
    }
    // 95 characters, 13 keys with a word and 12 with a number.
    assert_eq!(keys_with_names, 120);
}

#[test]
fn a_word_is_a_key_in_any_case_and_a_character_only_as_it_is() {
    for name in ["Enter", "enter", "ENTER", "eNTER"] {
        assert_eq!(keys::of_name(name.as_bytes()), Some(ENTER), "{name}");
    }
    assert_eq!((keys::of_name(b"pageup"), keys::of_name(b"PAGEDOWN")), (Some(PAGE_UP), Some(PAGE_DOWN)));
    assert_eq!(
        (keys::of_name(b"space"), keys::of_name(b"f12"), keys::of_name(b"F8")),
        (Some(SPACE), Some(F12), Some(F8))
    );
    assert_eq!((keys::of_name(b"a"), keys::of_name(b"A")), (Some(0x61), Some(0x41)));
    assert_eq!((keys::of_name(b"+"), keys::of_name(b"{"), keys::of_name(b"~")), (Some(0x2B), Some(0x7B), Some(0x7E)));
}

#[test]
fn what_is_no_name_is_no_key() {
    let none: [&[u8]; 16] = [
        b"",
        b" ",
        b"  ",
        b"Return",
        b"Escape",
        b"Enter ",
        b" Enter",
        b"F0",
        b"F13",
        b"F1 ",
        b"F1x",
        b"F01",
        b"Ctrl",
        b"\n",
        b"\x7F",
        b"\xC3\xA9",
    ];
    for name in none {
        assert_eq!(keys::of_name(name), None, "{name:?}");
    }
}

// ---- A text ---------------------------------------------------------------------

#[test]
fn each_character_from_space_to_tilde_is_its_key() {
    assert_eq!(typed(b"hi there, 2 + 2 = 4?"), Some(plain(b"hi there, 2 + 2 = 4?")));
    // Every one of them but the opening brace, which begins a name.
    let all: Vec<u8> = (0x20..=0x7E).filter(|&byte| byte != b'{').collect();
    let keys = typed(&all).unwrap();
    assert_eq!(keys.len(), 94);
    for (&byte, &(key, mods)) in all.iter().zip(&keys) {
        assert_eq!(key, u32::from(byte));
        // A capital letter is its key with Shift, as the keyboard sends it.
        assert_eq!(mods, if byte.is_ascii_uppercase() { SHIFT } else { 0 }, "{}", byte as char);
    }
    assert_eq!(typed(b"Ab"), Some(vec![(0x41, SHIFT), (0x62, 0)]));
}

#[test]
fn an_empty_text_is_no_key_and_is_a_text() {
    assert_eq!(typed(b""), Some(vec![]));
}

#[test]
fn a_name_in_braces_is_that_key() {
    let text = b"{Enter}{Esc}{Tab}{Backspace}{Delete}{Up}{Down}{Left}{Right}{Home}{End}{PageUp}{PageDown}{Space}";
    let keys = [ENTER, ESC, TAB, BACKSPACE, DELETE, UP, DOWN, LEFT, RIGHT, HOME, END, PAGE_UP, PAGE_DOWN, SPACE];
    assert_eq!(typed(text), Some(keys.map(|key| (key, 0)).to_vec()));
    assert_eq!(typed(b"{F1}{F8}{F10}{F12}"), Some(vec![(F1, 0), (F8, 0), (F10, 0), (F12, 0)]));
    // Between other keys, and in any case.
    assert_eq!(typed(b"ok{enter}x{TAB}"), Some(vec![(0x6F, 0), (0x6B, 0), (ENTER, 0), (0x78, 0), (TAB, 0)]));
    // A single character may stand in braces too.
    assert_eq!(typed(b"{a}{Z}{+}"), Some(vec![(0x61, 0), (0x5A, SHIFT), (0x2B, 0)]));
}

#[test]
fn ctrl_alt_and_shift_stand_before_the_name() {
    assert_eq!(typed(b"{Ctrl+s}"), Some(vec![(0x73, CTRL)]));
    assert_eq!(typed(b"{Alt+F4}"), Some(vec![(F1 + 3, ALT)]));
    assert_eq!(typed(b"{Shift+Tab}"), Some(vec![(TAB, SHIFT)]));
    assert_eq!(typed(b"{Ctrl+Shift+Tab}{Shift+Ctrl+Tab}"), Some(vec![(TAB, CTRL | SHIFT); 2]));
    assert_eq!(typed(b"{Ctrl+Alt+Shift+Delete}"), Some(vec![(DELETE, CTRL | ALT | SHIFT)]));
    assert_eq!(typed(b"{ctrl+ALT+pageup}"), Some(vec![(PAGE_UP, CTRL | ALT)]));
    // A capital letter keeps its Shift; a small one gets it only when asked.
    assert_eq!(typed(b"{Ctrl+S}{Shift+a}"), Some(vec![(0x53, CTRL | SHIFT), (0x61, SHIFT)]));
    // The plus is a key like another, also after a modifier; said twice is said once.
    assert_eq!(typed(b"{Ctrl++}{Ctrl+Ctrl+x}"), Some(vec![(0x2B, CTRL), (0x78, CTRL)]));
    // So is the brace: a name ends at the first brace that closes.
    assert_eq!(typed(b"{Ctrl+{}"), Some(vec![(0x7B, CTRL)]));
}

#[test]
fn two_opening_braces_are_one_brace() {
    assert_eq!(typed(b"{{"), Some(vec![(0x7B, 0)]));
    assert_eq!(typed(b"a{{b}"), Some(plain(b"a{b}")));
    assert_eq!(typed(b"{{}{{{Enter}"), Some(vec![(0x7B, 0), (0x7D, 0), (0x7B, 0), (ENTER, 0)]));
    // A closing brace outside a name is its key.
    assert_eq!(typed(b"}x}"), Some(plain(b"}x}")));
}

#[test]
fn a_line_break_is_enter_and_a_tab_is_tab() {
    assert_eq!(typed(b"a\nb\tc"), Some(vec![(0x61, 0), (ENTER, 0), (0x62, 0), (TAB, 0), (0x63, 0)]));
}

#[test]
fn a_text_with_a_name_it_does_not_know_sends_nothing() {
    let bad: [&[u8]; 17] = [
        b"{Nope}",
        b"{Return}",
        b"{}",
        b"{",
        b"{Enter",
        b"abc{",
        b"{Enter }",
        b"{ Enter}",
        b"{Ctrl}",
        b"{Ctrl+}",
        b"{Ctrl+Nope}",
        b"{Meta+a}",
        b"{Ctrl-a}",
        b"{F0}",
        b"{F13}",
        b"{Enter}{Tab}{Nope}",
        b"{En\nter}",
    ];
    for text in bad {
        assert_eq!(typed(text), None, "{:?}", String::from_utf8_lossy(text));
    }
    // What stands before the name is not sent either.
    assert_eq!(typed(b"all of this is fine {Oops} and this"), None);
}

#[test]
fn a_byte_that_is_no_key_sends_nothing() {
    let bad: [&[u8]; 7] = [b"a\x07b", b"\r\n", b"\x00", b"\x7F", b"caf\xC3\xA9", b"\x1B[A", b"tab\x0Bhere"];
    for text in bad {
        assert_eq!(typed(text), None, "{text:?}");
    }
}

#[test]
fn the_longest_text_is_as_many_keys_as_it_has_characters() {
    let text = [b'x'; 4096];
    let keys = strokes(&text).unwrap();
    assert_eq!(keys.clone().count(), 4096);
    // The keys can be gone through again from the start: the count that is
    // reported is of the same text.
    assert!(keys.clone().eq(keys));
    let names = b"{Ctrl+Shift+PageDown}".repeat(195);
    assert!(names.len() <= 4096);
    assert_eq!(strokes(&names).unwrap().count(), 195);
}
