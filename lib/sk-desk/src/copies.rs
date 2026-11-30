//! The text copies of what is on the screen (docs/12 section 8.7): a queue
//! of lines that is written as the output budget allows, never with a sleep.

use core::fmt::{self, Write};

use sk_ui::buf::Buf;

/// How many lines can wait.
pub const QUEUE: usize = 64;
/// The longest line; what is longer is cut.
pub const LINE_MAX: usize = 256;
/// The bytes written in one window, which is `libstill`'s budget.
pub const BUDGET: usize = 2048;
/// The length of a window in milliseconds. The first begins with the first
/// line written.
pub const WINDOW_MS: u64 = 1000;
/// How many kinds of line are compared with the last of their kind.
pub const SLOTS: usize = 16;

/// One line.
pub type Text = Buf<LINE_MAX>;

#[derive(Clone, Copy)]
struct Waiting {
    text: Text,
    /// For a `SHOWN` line the PID it is about; otherwise 0.
    shown: u64,
}

/// The queue of one program.
pub struct Copies {
    /// What the program's lines begin with, as in `SK:DESKTOP`.
    prefix: &'static str,
    queue: [Waiting; QUEUE],
    head: usize,
    len: usize,
    /// The lines that found the queue full and are not reported yet.
    lost: u32,
    /// The line of each kind that was queued last.
    last: [Text; SLOTS],
    started: bool,
    /// When the window being counted began, and the bytes written in it.
    window: u64,
    used: usize,
}

impl Copies {
    pub const fn new(prefix: &'static str) -> Copies {
        Copies {
            prefix,
            queue: [Waiting { text: Buf::new(), shown: 0 }; QUEUE],
            head: 0,
            len: 0,
            lost: 0,
            last: [Buf::new(); SLOTS],
            started: false,
            window: 0,
            used: 0,
        }
    }

    /// How many lines wait.
    pub const fn len(&self) -> usize {
        self.len
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The lines that found the queue full and are not reported yet.
    pub const fn lost(&self) -> u32 {
        self.lost
    }

    fn push(&mut self, text: Text, shown: u64) -> bool {
        if self.len == QUEUE {
            self.lost = self.lost.saturating_add(1);
            return false;
        }
        self.queue[(self.head + self.len) % QUEUE] = Waiting { text, shown };
        self.len += 1;
        true
    }

    /// A line that reports an event: it is always written.
    pub fn event(&mut self, line: fmt::Arguments<'_>) {
        let mut text = Text::new();
        let _ = text.write_fmt(line);
        self.push(text, 0);
    }

    /// A line that says how something on the screen is: it is written when
    /// it differs from the line of its `slot` that was written last. A slot
    /// beyond [`SLOTS`] is compared with nothing.
    pub fn state(&mut self, slot: usize, line: fmt::Arguments<'_>) {
        let mut text = Text::new();
        let _ = text.write_fmt(line);
        if self.last.get(slot).is_some_and(|last| *last == text) {
            return;
        }
        if self.push(text, 0)
            && let Some(last) = self.last.get_mut(slot)
        {
            *last = text;
        }
    }

    /// The `SHOWN` line of the program `pid`. One that still waits is
    /// replaced, so a program that presents without end fills nothing.
    pub fn shown(&mut self, pid: u64, seq: u32) {
        let mut text = Text::new();
        let _ = write!(text, "{}:SHOWN pid={pid} seq={seq}", self.prefix);
        for at in 0..self.len {
            let waiting = &mut self.queue[(self.head + at) % QUEUE];
            if waiting.shown == pid {
                waiting.text = text;
                return;
            }
        }
        self.push(text, pid);
    }

    /// A line of the frame that has the number `seq`:
    /// `<prefix>:<kind> seq=<seq> <rest>`. It is written when its kind and
    /// its rest differ from those of the line of its `slot` that was written
    /// last, whatever the two numbers are.
    pub fn framed(&mut self, slot: usize, kind: &str, seq: u32, rest: fmt::Arguments<'_>) {
        let mut same = Text::new();
        let _ = write!(same, "{}:{kind} {rest}", self.prefix);
        if self.last.get(slot).is_some_and(|last| *last == same) {
            return;
        }
        let mut text = Text::new();
        let _ = write!(text, "{}:{kind} seq={seq} {rest}", self.prefix);
        if self.push(text, 0)
            && let Some(last) = self.last.get_mut(slot)
        {
            *last = same;
        }
    }

    /// Forgets the last line of every kind, so that each is written anew.
    pub fn forget(&mut self) {
        self.last = [Buf::new(); SLOTS];
    }

    /// Forgets the last line of one kind: what it described left the screen,
    /// and has its line again when it returns.
    pub fn forget_slot(&mut self, slot: usize) {
        if let Some(last) = self.last.get_mut(slot) {
            *last = Buf::new();
        }
    }

    /// The next line to write at `now_ms`, when the budget of the window
    /// allows it. The caller writes it at once.
    pub fn next(&mut self, now_ms: u64) -> Option<Text> {
        if self.len == 0 {
            return None;
        }
        let text = self.queue[self.head].text;
        if !self.started {
            self.started = true;
            self.window = now_ms;
        }
        let passed = now_ms.saturating_sub(self.window);
        if passed >= WINDOW_MS {
            self.window += passed / WINDOW_MS * WINDOW_MS;
            self.used = 0;
        }
        if self.used + text.len() > BUDGET {
            return None;
        }
        self.used += text.len();
        self.head = (self.head + 1) % QUEUE;
        self.len -= 1;
        if self.lost > 0 {
            // There is room again: say how many lines found none.
            let mut line = Text::new();
            let _ = write!(line, "{}:COPIES lost={}", self.prefix, self.lost);
            self.lost = 0;
            self.push(line, 0);
        }
        Some(text)
    }

    /// When [`Copies::next`] has a line again after it gave none: the start
    /// of the next window. `None` when no line waits.
    pub fn wake(&self) -> Option<u64> {
        if self.len == 0 {
            return None;
        }
        Some(if self.started { self.window.saturating_add(WINDOW_MS) } else { 0 })
    }
}
