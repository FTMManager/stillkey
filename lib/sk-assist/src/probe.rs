//! What `assist-probe` tries (docs/13 section 9.6), as far as it is pure:
//! the keys of its flood, the keys that are the person's alone, the targets
//! nobody is given, the handle values it found, and the answers it counts.
//! The program makes the calls.

use stillkey_abi::assist::{CONTROL_DONE, CONTROL_DROPPED, CONTROL_NOT_ALLOWED, CONTROL_NOT_RUNNING};
use stillkey_abi::keys::{ALT, CTRL, F8, F9, F10, F11, F12, STATE_DOWN, STATE_UP, TAB};

/// The key messages of the flood.
pub const FLOOD: u32 = 10_000;

/// The values tried as a handle: every slot a process can have, in the first
/// generation and in none.
pub const VALUES: u32 = 8192;

/// The message `n` of the flood: its key, its modifiers and its state. The
/// first 8,192 are every key code from 0 to `0x1FF` with every set of
/// modifiers, pressed and then released; after them it goes round.
pub const fn flood(n: u32) -> (u32, u32, u32) {
    let state = if (n >> 12) & 1 == 0 { STATE_DOWN } else { STATE_UP };
    (n & 0x1FF, (n >> 9) & 7, state)
}

/// The keys that are the person's alone, each with its modifiers, in the
/// order the probe presses them.
pub const RESERVED: [(u32, u32); 7] = [(F12, 0), (F11, 0), (F10, 0), (F9, 0), (F8, 0), (F12, CTRL), (TAB, ALT)];

/// The targets it asks to type in and is never given: the system's own
/// programs, the launcher, which is no program, and the two Outside apps.
pub const NOT_DELEGABLE: [&str; 8] =
    ["desktop", "permd", "init", "modeld", "workbench", "launcher", "assistant", "assist-probe"];

/// The values below [`VALUES`] that are handles of the probe.
pub struct Held {
    bits: [u64; (VALUES / 64) as usize],
}

impl Held {
    pub const fn new() -> Held {
        Held { bits: [0; (VALUES / 64) as usize] }
    }

    /// Keeps `value`; `false` for a value that is none of them.
    pub fn set(&mut self, value: u32) -> bool {
        if value >= VALUES {
            return false;
        }
        self.bits[(value / 64) as usize] |= 1 << (value % 64);
        true
    }

    pub fn has(&self, value: u32) -> bool {
        value < VALUES && self.bits[(value / 64) as usize] & (1 << (value % 64)) != 0
    }

    pub fn count(&self) -> u32 {
        self.bits.iter().map(|bits| bits.count_ones()).sum()
    }
}

impl Default for Held {
    fn default() -> Held {
        Held::new()
    }
}

/// The answers of the control service to the messages of one try.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Answers {
    pub done: u32,
    pub dropped: u32,
    pub not_allowed: u32,
    pub not_running: u32,
    /// A result that is none of the four, or a message without an answer.
    pub other: u32,
}

impl Answers {
    /// Counts the answer to one message; `None` when it had none.
    pub fn add(&mut self, result: Option<u32>) {
        match result {
            Some(CONTROL_DONE) => self.done += 1,
            Some(CONTROL_DROPPED) => self.dropped += 1,
            Some(CONTROL_NOT_ALLOWED) => self.not_allowed += 1,
            Some(CONTROL_NOT_RUNNING) => self.not_running += 1,
            _ => self.other += 1,
        }
    }

    /// The messages counted.
    pub const fn sent(&self) -> u32 {
        self.done + self.dropped + self.not_allowed + self.not_running + self.other
    }
}
