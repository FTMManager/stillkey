//! The line the person types in (docs/13 section 9.5): what the keys of the
//! window make of it. Its text goes to the model when `Enter` is pressed and
//! nowhere else: no line of the log has it, and no outline.

use stillkey_abi::assist::TEXT_MAX;
use stillkey_abi::keys::{ALT, BACKSPACE, CTRL, ENTER, SPACE, STATE_DOWN, STATE_REPEAT};

/// What a key did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typed {
    Nothing,
    /// The text is another.
    Changed,
    /// `Enter` went down: the text is to be sent, and is still there.
    Enter,
}

/// The text of the line: at most what a turn can carry.
#[derive(Debug)]
pub struct Entry {
    bytes: [u8; TEXT_MAX],
    len: usize,
}

impl Entry {
    pub const fn new() -> Entry {
        Entry { bytes: [0; TEXT_MAX], len: 0 }
    }

    pub fn text(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }

    /// A key event of the window, in the words of `abi::keys`. A key with a
    /// character adds it and `Backspace` takes the last away, when the key
    /// goes down and each time it repeats; `Enter` is told when it goes
    /// down. A chord with `Ctrl` or `Alt` is no text.
    pub fn key(&mut self, key: u32, mods: u32, state: u32) -> Typed {
        if mods & (CTRL | ALT) != 0 || !matches!(state, STATE_DOWN | STATE_REPEAT) {
            return Typed::Nothing;
        }
        match key {
            ENTER if state == STATE_DOWN => Typed::Enter,
            BACKSPACE if self.len > 0 => {
                self.len -= 1;
                Typed::Changed
            }
            SPACE..=0x7E if self.len < TEXT_MAX => {
                // The pattern says that the key is one byte.
                self.bytes[self.len] = key as u8;
                self.len += 1;
                Typed::Changed
            }
            _ => Typed::Nothing,
        }
    }

    /// What a field of `cells` cells shows: the end of the text.
    pub fn tail(&self, cells: usize) -> &str {
        let text = self.text();
        // Every byte is a character from space to `~`.
        core::str::from_utf8(&text[text.len().saturating_sub(cells)..]).unwrap_or("")
    }
}

impl Default for Entry {
    fn default() -> Entry {
        Entry::new()
    }
}
