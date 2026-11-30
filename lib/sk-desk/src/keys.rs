//! The keyboard's bytes made into key events (docs/12 section 8.6): scan-code
//! set 1 as the controller translates it, with the `0xE0` prefix for the
//! extended keys, under the US layout (D-UI-9).
//!
//! A key that goes up is reported as the key its press was reported as, so
//! `Shift` let go before the letter does not turn the release of `A` into a
//! release of `a`. A release without a press is no event. Bytes that are no
//! key of the table are dropped.

use stillkey_abi::keys::{
    ALT, BACKSPACE, CTRL, DELETE, DOWN, END, ENTER, ESC, F1, HOME, LEFT, PAGE_DOWN, PAGE_UP, RIGHT, SHIFT, STATE_DOWN,
    STATE_REPEAT, STATE_UP, TAB, UP,
};

/// One key event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: u32,
    /// The modifiers held when the event was made.
    pub mods: u32,
    /// `STATE_DOWN`, `STATE_UP` or `STATE_REPEAT`.
    pub state: u32,
}

/// The keys with a character: the scan code of the first key of a run, and
/// the run without Shift and with it.
const RUNS: [(u8, &[u8], &[u8]); 5] = [
    (0x02, b"1234567890-=", b"!@#$%^&*()_+"),
    (0x10, b"qwertyuiop[]", b"QWERTYUIOP{}"),
    (0x1E, b"asdfghjkl;'`", b"ASDFGHJKL:\"~"),
    (0x2B, b"\\zxcvbnm,./", b"|ZXCVBNM<>?"),
    (0x39, b" ", b" "),
];

/// The modifier keys, each with a bit of its own in `Decoder::held`:
/// whether it is an extended key, its scan code, its bit, and the modifier
/// it is.
const MODIFIERS: [(bool, u8, u8, u32); 6] = [
    (false, 0x2A, 1, SHIFT),
    (false, 0x36, 2, SHIFT),
    (false, 0x1D, 4, CTRL),
    (true, 0x1D, 8, CTRL),
    (false, 0x38, 16, ALT),
    (true, 0x38, 32, ALT),
];

/// The key at a scan code, or `None` for a code the table does not know.
fn key_of(extended: bool, code: u8, shift: bool) -> Option<u32> {
    if extended {
        return Some(match code {
            0x1C => ENTER,
            0x35 => u32::from(b'/'),
            0x47 => HOME,
            0x48 => UP,
            0x49 => PAGE_UP,
            0x4B => LEFT,
            0x4D => RIGHT,
            0x4F => END,
            0x50 => DOWN,
            0x51 => PAGE_DOWN,
            0x53 => DELETE,
            _ => return None,
        });
    }
    for (first, plain, shifted) in RUNS {
        if let Some(at) = code.checked_sub(first).map(usize::from).filter(|&at| at < plain.len()) {
            return Some(u32::from(if shift { shifted[at] } else { plain[at] }));
        }
    }
    Some(match code {
        0x01 => ESC,
        0x0E => BACKSPACE,
        0x0F => TAB,
        0x1C => ENTER,
        0x3B..=0x44 => F1 + u32::from(code - 0x3B),
        0x57 => F1 + 10,
        0x58 => F1 + 11,
        _ => return None,
    })
}

/// What the bytes before this one began.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Prefix {
    None,
    /// `0xE0`: the next byte is an extended key.
    Extended,
    /// `0xE1`, which only Pause sends: this many bytes of it are still to
    /// come, and none of them is a key.
    Pause(u8),
}

/// The decoder. It keeps which modifiers are held and which keys are down.
pub struct Decoder {
    prefix: Prefix,
    /// The modifier keys that are held, by their bits in `MODIFIERS`.
    held: u8,
    /// For every key that is down, the key its press was reported as; 0 for
    /// a key that is up. The plain codes come first, then the extended.
    down: [u16; 256],
}

impl Default for Decoder {
    fn default() -> Decoder {
        Decoder::new()
    }
}

impl Decoder {
    pub const fn new() -> Decoder {
        Decoder { prefix: Prefix::None, held: 0, down: [0; 256] }
    }

    /// The modifiers that are held.
    pub fn mods(&self) -> u32 {
        MODIFIERS.iter().filter(|modifier| self.held & modifier.2 != 0).fold(0, |mods, modifier| mods | modifier.3)
    }

    /// Takes the next byte of the keyboard, and gives the key event it
    /// completes, if any.
    pub fn take(&mut self, byte: u8) -> Option<KeyEvent> {
        let extended = match core::mem::replace(&mut self.prefix, Prefix::None) {
            Prefix::Pause(left) => {
                if left > 1 {
                    self.prefix = Prefix::Pause(left - 1);
                }
                return None;
            }
            Prefix::Extended => true,
            Prefix::None => false,
        };
        match byte {
            0xE0 => self.prefix = Prefix::Extended,
            0xE1 => self.prefix = Prefix::Pause(2),
            _ => return self.key(extended, byte & 0x7F, byte & 0x80 != 0),
        }
        None
    }

    fn key(&mut self, extended: bool, code: u8, up: bool) -> Option<KeyEvent> {
        if let Some(modifier) = MODIFIERS.iter().find(|modifier| (modifier.0, modifier.1) == (extended, code)) {
            if up {
                self.held &= !modifier.2;
            } else {
                self.held |= modifier.2;
            }
            return None;
        }
        let mods = self.mods();
        let slot = usize::from(code) + if extended { 128 } else { 0 };
        if up {
            let key = core::mem::take(&mut self.down[slot]);
            return (key != 0).then_some(KeyEvent { key: u32::from(key), mods, state: STATE_UP });
        }
        if self.down[slot] != 0 {
            return Some(KeyEvent { key: u32::from(self.down[slot]), mods, state: STATE_REPEAT });
        }
        let key = key_of(extended, code, mods & SHIFT != 0)?;
        self.down[slot] = key as u16;
        Some(KeyEvent { key, mods, state: STATE_DOWN })
    }
}
