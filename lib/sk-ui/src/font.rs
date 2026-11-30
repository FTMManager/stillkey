//! Text (docs/05 section 2.2): one monospaced face, Spleen 2.2.0, in three
//! cell sizes. Every character takes one cell.

use crate::fonts::{BODY, EXTRA, HEADING, TITLE};

/// A size of text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    /// 8 by 16: body text.
    Body,
    /// 12 by 24: headings.
    Heading,
    /// 16 by 32: titles.
    Title,
}

impl Size {
    /// The width of a cell.
    pub const fn width(self) -> u32 {
        match self {
            Size::Body => 8,
            Size::Heading => 12,
            Size::Title => 16,
        }
    }

    /// The height of a cell.
    pub const fn height(self) -> u32 {
        match self {
            Size::Body => 16,
            Size::Heading => 24,
            Size::Title => 32,
        }
    }

    /// The width of `text` in this size.
    pub fn of(self, text: &str) -> u32 {
        let cells = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
        cells.saturating_mul(self.width())
    }
}

/// The glyphs of the bytes 0x20 to 0x7E come first in a table.
const ASCII: usize = 0x7F - 0x20;

/// Where the glyph of `ch` is in a table; `None` for a character without
/// one.
fn index(ch: char) -> Option<usize> {
    match ch {
        ' '..='~' => Some(ch as usize - 0x20),
        _ => EXTRA.iter().position(|&extra| extra == ch).map(|at| ASCII + at),
    }
}

/// Whether the face has a glyph for `ch`.
pub fn has(ch: char) -> bool {
    index(ch).is_some()
}

/// The glyph of `ch` in `size`, a row of bits for each row of the cell with
/// the left pixel in bit 15; the glyph of `?` for a character without one.
pub fn glyph(size: Size, ch: char) -> &'static [u16] {
    let at = index(ch).unwrap_or('?' as usize - 0x20);
    match size {
        Size::Body => &BODY[at],
        Size::Heading => &HEADING[at],
        Size::Title => &TITLE[at],
    }
}
