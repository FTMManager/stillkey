//! The key codes of docs/12 section 8.6 and the launcher registry of its
//! section 5.

use stillkey_abi::keys::*;
use stillkey_abi::launcher::{self, REGISTRY};

#[test]
fn the_codes_are_those_of_the_table() {
    assert_eq!([ENTER, ESC, TAB, BACKSPACE, DELETE], [0x100, 0x101, 0x102, 0x103, 0x104]);
    assert_eq!([UP, DOWN, LEFT, RIGHT], [0x110, 0x111, 0x112, 0x113]);
    assert_eq!([HOME, END, PAGE_UP, PAGE_DOWN], [0x114, 0x115, 0x116, 0x117]);
    assert_eq!([F1, F8, F9, F10, F11, F12], [0x120, 0x127, 0x128, 0x129, 0x12A, 0x12B]);
    assert_eq!(SPACE, 0x20);
    assert_eq!([SHIFT, CTRL, ALT], [1, 2, 4]);
    assert_eq!([STATE_UP, STATE_DOWN, STATE_REPEAT], [0, 1, 2]);
    assert_eq!(FLAG_INJECTED, 1);
}

#[test]
fn a_key_is_a_printable_character_or_a_code_of_the_table() {
    for key in 0x20..=0x7E {
        assert!(is_key(key), "{key:#x}");
    }
    for key in [ENTER, ESC, TAB, BACKSPACE, DELETE, UP, DOWN, LEFT, RIGHT, HOME, END, PAGE_UP, PAGE_DOWN, F1, F12] {
        assert!(is_key(key), "{key:#x}");
    }
    for key in [0, 0x1F, 0x7F, 0x80, 0xFF, 0x105, 0x10F, 0x118, 0x11F, 0x12C, u32::MAX] {
        assert!(!is_key(key), "{key:#x}");
    }
}

#[test]
fn a_letter_is_its_key_with_or_without_shift() {
    assert!(is_letter(u32::from(b'r'), b'r'));
    assert!(is_letter(u32::from(b'R'), b'r'));
    assert!(!is_letter(u32::from(b'k'), b'r'));
    assert!(!is_letter(ENTER, b'r'));
}

#[test]
fn every_key_has_a_name_without_a_space() {
    let mut buf = [0u8; 3];
    let cases: [(u32, &str); 14] = [
        (u32::from(b'a'), "a"),
        (u32::from(b'A'), "A"),
        (u32::from(b'2'), "2"),
        (u32::from(b'/'), "/"),
        (u32::from(b'~'), "~"),
        (SPACE, "Space"),
        (ENTER, "Enter"),
        (RIGHT, "Right"),
        (PAGE_DOWN, "PageDown"),
        (F1, "F1"),
        (F9, "F9"),
        (F10, "F10"),
        (F12, "F12"),
        (BACKSPACE, "Backspace"),
    ];
    for (key, want) in cases {
        assert_eq!(name(key, &mut buf), want, "{key:#x}");
    }
    for key in [0, 0x1F, 0x7F, 0x105, 0x118, 0x12C, u32::MAX] {
        assert_eq!(name(key, &mut buf), "?", "{key:#x}");
    }
    for key in (0x20..=0x7E).chain(0x100..=0x12B) {
        if is_key(key) {
            let text = name(key, &mut buf);
            let unnamed = text == "?" && key != u32::from(b'?');
            assert!(!text.is_empty() && !text.contains(' ') && !unnamed, "{key:#x} is {text:?}");
        }
    }
}

#[test]
fn the_registry_is_the_seven_rows_of_the_specification() {
    let names: Vec<&str> = REGISTRY.iter().map(|row| row.name).collect();
    assert_eq!(names, ["Notes", "Ticker", "Faulter", "Workbench", "Imposter", "Assistant", "Assist probe"]);
    let listed: Vec<bool> = REGISTRY.iter().map(|row| row.listed).collect();
    assert_eq!(listed, [true, true, true, true, false, true, false]);
    let system: Vec<bool> = REGISTRY.iter().map(|row| row.system).collect();
    assert_eq!(system, [false, false, false, true, false, false, false]);
    let about: Vec<&str> = REGISTRY.iter().map(|row| row.about).take(4).collect();
    assert_eq!(
        about,
        ["Shows one text file", "Counts once a second", "Crashes on purpose", "See what apps do and reach"]
    );
    assert_eq!(
        [launcher::NOTES, launcher::TICKER, launcher::FAULTER, launcher::WORKBENCH, launcher::IMPOSTER],
        [0, 1, 2, 3, 4]
    );
    for (index, row) in REGISTRY.iter().enumerate() {
        // A process name stands in lines of text, between spaces.
        assert!(!row.process.is_empty() && !row.process.contains(' '), "{}", row.process);
        assert_eq!(row.image, format!("bin/{}", row.process));
        assert!(!row.requests.is_empty());
        assert_eq!(launcher::row_of_image(row.image.as_bytes()), Some(index as u32));
        assert_eq!(launcher::row(index as u32), Some(row));
    }
    assert_eq!(launcher::row(7), None);
    assert_eq!(launcher::row_of_image(b"bin/shell"), None);
    assert_eq!(launcher::row_of_image(b""), None);
}

#[test]
fn what_the_desktop_may_ask_for_is_listed_and_of_class_app() {
    let startable: Vec<bool> = (0..8).map(launcher::startable).collect();
    assert_eq!(startable, [true, true, true, false, false, true, false, false]);
    assert!(!launcher::startable(u32::MAX));
}
