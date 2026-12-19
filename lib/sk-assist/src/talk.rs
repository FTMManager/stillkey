//! The rows of the Assistant's conversation (docs/13 section 9.5): what the
//! person typed, what the model said, and one row for each thing done. The
//! store has a fixed size; when a row does not fit, the oldest rows go, and
//! the newest is always whole.

/// Rows kept.
pub const TALK_ROWS: usize = 64;
/// Bytes of text kept: what four of the longest texts need.
pub const TALK_BYTES: usize = 16_384;
/// The longest text of one row: the longest a turn carries.
const ROW_MAX: usize = stillkey_abi::assist::TEXT_MAX;

/// Whose row it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A text of the person.
    You,
    /// A text of the model.
    Model,
    /// One thing the Assistant did.
    Done,
    /// What the Assistant says of itself: no model, no answer, stopped.
    Note,
}

/// One row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row<'a> {
    pub kind: Kind,
    pub text: &'a [u8],
}

/// The conversation. The texts stand one after the other at the front of
/// `bytes`, the oldest first.
pub struct Talk {
    bytes: [u8; TALK_BYTES],
    kinds: [Kind; TALK_ROWS],
    lens: [u16; TALK_ROWS],
    rows: usize,
    used: usize,
}

impl Talk {
    pub const fn new() -> Talk {
        Talk { bytes: [0; TALK_BYTES], kinds: [Kind::Note; TALK_ROWS], lens: [0; TALK_ROWS], rows: 0, used: 0 }
    }

    pub fn len(&self) -> usize {
        self.rows
    }

    pub fn is_empty(&self) -> bool {
        self.rows == 0
    }

    /// Adds a row at the end. As many of the oldest rows go as it needs,
    /// and no more. A text longer than a turn can carry keeps its start.
    pub fn push(&mut self, kind: Kind, text: &[u8]) {
        let text = &text[..text.len().min(ROW_MAX)];
        let (mut gone, mut freed) = (0, 0);
        while self.rows - gone == TALK_ROWS || self.used - freed + text.len() > TALK_BYTES {
            freed += usize::from(self.lens[gone]);
            gone += 1;
        }
        if gone > 0 {
            self.bytes.copy_within(freed..self.used, 0);
            self.kinds.copy_within(gone..self.rows, 0);
            self.lens.copy_within(gone..self.rows, 0);
            self.rows -= gone;
            self.used -= freed;
        }
        self.bytes[self.used..self.used + text.len()].copy_from_slice(text);
        self.kinds[self.rows] = kind;
        self.lens[self.rows] = text.len() as u16;
        self.rows += 1;
        self.used += text.len();
    }

    /// The rows, the oldest first.
    pub fn rows(&self) -> Rows<'_> {
        Rows { talk: self, front: 0, back: self.rows, start: 0, end: self.used }
    }
}

impl Default for Talk {
    fn default() -> Talk {
        Talk::new()
    }
}

/// The rows of a conversation from either end.
#[derive(Clone)]
pub struct Rows<'a> {
    talk: &'a Talk,
    /// The rows not yet given are `front..back`; their bytes `start..end`.
    front: usize,
    back: usize,
    start: usize,
    end: usize,
}

impl<'a> Iterator for Rows<'a> {
    type Item = Row<'a>;

    fn next(&mut self) -> Option<Row<'a>> {
        if self.front == self.back {
            return None;
        }
        let len = usize::from(self.talk.lens[self.front]);
        let row = Row { kind: self.talk.kinds[self.front], text: &self.talk.bytes[self.start..self.start + len] };
        self.front += 1;
        self.start += len;
        Some(row)
    }
}

impl DoubleEndedIterator for Rows<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        if self.front == self.back {
            return None;
        }
        self.back -= 1;
        let len = usize::from(self.talk.lens[self.back]);
        self.end -= len;
        Some(Row { kind: self.talk.kinds[self.back], text: &self.talk.bytes[self.end..self.end + len] })
    }
}
