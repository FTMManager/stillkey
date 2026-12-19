//! Key events (docs/12 section 8.6): what `desktop` makes of the keyboard's
//! bytes and sends a program in a `Key` message. A key is its ASCII character
//! under the US layout, with Shift applied, for the keys that have one, or
//! one of the codes below.

pub const SPACE: u32 = 0x20;
pub const ENTER: u32 = 0x100;
pub const ESC: u32 = 0x101;
pub const TAB: u32 = 0x102;
pub const BACKSPACE: u32 = 0x103;
pub const DELETE: u32 = 0x104;
pub const UP: u32 = 0x110;
pub const DOWN: u32 = 0x111;
pub const LEFT: u32 = 0x112;
pub const RIGHT: u32 = 0x113;
pub const HOME: u32 = 0x114;
pub const END: u32 = 0x115;
pub const PAGE_UP: u32 = 0x116;
pub const PAGE_DOWN: u32 = 0x117;
/// `F1`; the eleven after it follow, so `F12` is `F1 + 11`.
pub const F1: u32 = 0x120;
pub const F8: u32 = 0x127;
pub const F9: u32 = 0x128;
pub const F10: u32 = 0x129;
pub const F11: u32 = 0x12A;
pub const F12: u32 = 0x12B;

/// The modifiers of a key event, as bits.
pub const SHIFT: u32 = 1;
pub const CTRL: u32 = 2;
pub const ALT: u32 = 4;

/// The state of a key event: the key went up, went down, or is held and the
/// keyboard sent it again.
pub const STATE_UP: u32 = 0;
pub const STATE_DOWN: u32 = 1;
pub const STATE_REPEAT: u32 = 2;

/// `Key.flags`, bit 0: kept for "injected" in stage 4b. Always clear in
/// stage 4a.
pub const FLAG_INJECTED: u32 = 1;

/// The keys without a character, and what a line of text calls them.
const NAMED: [(u32, &str); 13] = [
    (ENTER, "Enter"),
    (ESC, "Esc"),
    (TAB, "Tab"),
    (BACKSPACE, "Backspace"),
    (DELETE, "Delete"),
    (UP, "Up"),
    (DOWN, "Down"),
    (LEFT, "Left"),
    (RIGHT, "Right"),
    (HOME, "Home"),
    (END, "End"),
    (PAGE_UP, "PageUp"),
    (PAGE_DOWN, "PageDown"),
];

/// Whether `key` is a key at all: a printable ASCII character or one of the
/// codes above.
pub fn is_key(key: u32) -> bool {
    matches!(key, 0x20..=0x7E | F1..=F12) || NAMED.iter().any(|&(code, _)| code == key)
}

/// Whether `key` is the letter `lower`, with or without Shift: a command
/// written as a letter is that key either way.
pub fn is_letter(key: u32, lower: u8) -> bool {
    key == u32::from(lower) || key == u32::from(lower.to_ascii_uppercase())
}

/// What a line of text calls `key`: the character itself, `Space`, a name of
/// the table, `F1` to `F12`, and `?` for what is no key. `buf` holds the
/// name where it is not a fixed word.
pub fn name(key: u32, buf: &mut [u8; 3]) -> &str {
    if let Some(&(_, word)) = NAMED.iter().find(|&&(code, _)| code == key) {
        return word;
    }
    let len = match key {
        SPACE => return "Space",
        0x21..=0x7E => {
            buf[0] = key as u8;
            1
        }
        F1..=F12 => {
            let number = (key - F1 + 1) as u8;
            buf[0] = b'F';
            if number < 10 {
                buf[1] = b'0' + number;
                2
            } else {
                buf[1] = b'1';
                buf[2] = b'0' + number - 10;
                3
            }
        }
        _ => return "?",
    };
    core::str::from_utf8(&buf[..len]).unwrap_or("?")
}

/// The key that `name` calls, the other way round: a single character from
/// `!` to `~` as it is, and `Space`, a name of the table or `F1` to `F12` in
/// any case. `None` for what is no name of a key.
pub fn of_name(name: &[u8]) -> Option<u32> {
    if let [byte @ 0x21..=0x7E] = name {
        return Some(u32::from(*byte));
    }
    if name.eq_ignore_ascii_case(b"Space") {
        return Some(SPACE);
    }
    if let Some(&(code, _)) = NAMED.iter().find(|&&(_, word)| name.eq_ignore_ascii_case(word.as_bytes())) {
        return Some(code);
    }
    // `F` and a number from 1 to 12, written without a zero before it.
    let number = match name {
        [b'F' | b'f', digit @ b'1'..=b'9'] => u32::from(digit - b'0'),
        [b'F' | b'f', b'1', digit @ b'0'..=b'2'] => 10 + u32::from(digit - b'0'),
        _ => return None,
    };
    Some(F1 + number - 1)
}
