//! A line of text of a fixed greatest length, for programs without a heap.

use core::fmt;

/// Text of at most `N` bytes. What does not fit is left out from the first
/// character that does not fit on, and [`Buf::cut`] says so; a character is
/// never kept in part.
#[derive(Clone, Copy)]
pub struct Buf<const N: usize> {
    bytes: [u8; N],
    len: usize,
    cut: bool,
}

impl<const N: usize> Buf<N> {
    pub const fn new() -> Buf<N> {
        Buf { bytes: [0; N], len: 0, cut: false }
    }

    /// The text so far.
    pub fn as_str(&self) -> &str {
        // Only whole characters were ever copied in.
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or_default()
    }

    /// The length of the text in bytes.
    pub const fn len(&self) -> usize {
        self.len
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Whether something was left out.
    pub const fn cut(&self) -> bool {
        self.cut
    }

    pub fn clear(&mut self) {
        self.len = 0;
        self.cut = false;
    }

    /// Adds `ch`; `false` when it did not fit.
    pub fn push(&mut self, ch: char) -> bool {
        let mut utf8 = [0u8; 4];
        self.push_str(ch.encode_utf8(&mut utf8))
    }

    /// Adds as many whole characters of `text` as fit; `false` when some
    /// did not.
    pub fn push_str(&mut self, text: &str) -> bool {
        if self.cut {
            return false;
        }
        let room = N - self.len;
        let mut take = text.len().min(room);
        while !text.is_char_boundary(take) {
            take -= 1;
        }
        self.bytes[self.len..self.len + take].copy_from_slice(&text.as_bytes()[..take]);
        self.len += take;
        self.cut = take < text.len();
        !self.cut
    }

    /// Takes the last character off.
    pub fn pop(&mut self) -> Option<char> {
        let last = self.as_str().chars().next_back()?;
        self.len -= last.len_utf8();
        self.cut = false;
        Some(last)
    }
}

impl<const N: usize> Default for Buf<N> {
    fn default() -> Buf<N> {
        Buf::new()
    }
}

impl<const N: usize> fmt::Write for Buf<N> {
    /// Never fails: text that does not fit is left out, as with
    /// [`Buf::push_str`].
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.push_str(text);
        Ok(())
    }
}

impl<const N: usize> fmt::Debug for Buf<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl<const N: usize> PartialEq for Buf<N> {
    fn eq(&self, other: &Buf<N>) -> bool {
        self.as_str() == other.as_str()
    }
}

impl<const N: usize> Eq for Buf<N> {}
