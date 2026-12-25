//! The outline of a surface (docs/13 section 8.8): the text a program
//! publishes of what its surface shows, one control a line,
//!
//! ```text
//! <kind> "<label>" "<value>"[ focus]
//! ```
//!
//! A quote, a backslash and every byte outside printable ASCII are written
//! `\xNN`, so that no label and no value can end its own quotes or begin a
//! line. A field never has its value written: what a person types is in no
//! outline. A text that had to leave something out ends with the line `cut`.

/// The longest outline.
pub const OUTLINE_MAX: usize = 4096;

/// The line that ends an outline which left something out.
const CUT: &[u8] = b"cut\n";
/// What follows the value of the control that has the focus.
const FOCUS: &[u8] = b" focus";
const HEX: &[u8; 16] = b"0123456789ABCDEF";

/// What a control is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Heading,
    Text,
    Field,
    Button,
    Item,
}

impl Kind {
    pub const ALL: [Kind; 5] = [Kind::Heading, Kind::Text, Kind::Field, Kind::Button, Kind::Item];

    /// The word a line begins with.
    pub const fn word(self) -> &'static str {
        match self {
            Kind::Heading => "heading",
            Kind::Text => "text",
            Kind::Field => "field",
            Kind::Button => "button",
            Kind::Item => "item",
        }
    }
}

/// Whether a byte is written as it is.
const fn plain(byte: u8) -> bool {
    matches!(byte, 0x20..=0x7E) && byte != b'"' && byte != b'\\'
}

/// The bytes a label or a value takes between its quotes.
fn written(bytes: &[u8]) -> usize {
    bytes.iter().fold(0, |sum: usize, &byte| sum.saturating_add(if plain(byte) { 1 } else { 4 }))
}

/// Builds an outline in a buffer of the caller.
#[derive(Debug)]
pub struct Outline<'a> {
    out: &'a mut [u8],
    len: usize,
    /// A control did not fit: nothing more is taken.
    cut: bool,
}

impl<'a> Outline<'a> {
    /// An outline with no control, in the first `OUTLINE_MAX` bytes of `out`.
    pub fn new(out: &'a mut [u8]) -> Outline<'a> {
        let room = out.len().min(OUTLINE_MAX);
        Outline { out: &mut out[..room], len: 0, cut: false }
    }

    /// Adds a control. `false` when its line does not fit with the room the
    /// line `cut` needs: the outline is cut there and takes nothing more,
    /// not even a line that would fit.
    pub fn add(&mut self, kind: Kind, label: &[u8], value: &[u8], focus: bool) -> bool {
        let value: &[u8] = if kind == Kind::Field { &[] } else { value };
        // The word, a space, two texts in quotes with a space between, the
        // focus and the line end.
        let frame = kind.word().len() + 6 + if focus { FOCUS.len() } else { 0 } + 1;
        let line = written(label).saturating_add(written(value)).saturating_add(frame);
        if self.cut || line > self.out.len().saturating_sub(self.len + CUT.len()) {
            self.cut = true;
            return false;
        }
        self.put(kind.word().as_bytes());
        self.put(b" ");
        self.quoted(label);
        self.put(b" ");
        self.quoted(value);
        if focus {
            self.put(FOCUS);
        }
        self.put(b"\n");
        true
    }

    /// Ends the text, with the line `cut` when a control was left out, and
    /// gives its length.
    pub fn finish(mut self) -> usize {
        if self.cut && CUT.len() <= self.out.len() - self.len {
            self.put(CUT);
        }
        self.len
    }

    /// Writes bytes for which `add` or `finish` found the room.
    fn put(&mut self, bytes: &[u8]) {
        self.out[self.len..self.len + bytes.len()].copy_from_slice(bytes);
        self.len += bytes.len();
    }

    fn quoted(&mut self, bytes: &[u8]) {
        self.put(b"\"");
        for &byte in bytes {
            if plain(byte) {
                self.put(&[byte]);
            } else {
                self.put(&[b'\\', b'x', HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 15)]]);
            }
        }
        self.put(b"\"");
    }
}

/// Takes a text in quotes from the front of `line`. Gives what follows it
/// and whether anything stood between the quotes.
fn unquoted(line: &[u8]) -> Option<(&[u8], bool)> {
    let mut rest = line.strip_prefix(b"\"")?;
    let mut any = false;
    loop {
        rest = match rest {
            [b'"', after @ ..] => return Some((after, any)),
            [b'\\', b'x', high, low, after @ ..] if HEX.contains(high) && HEX.contains(low) => after,
            [byte, after @ ..] if plain(*byte) => after,
            _ => return None,
        };
        any = true;
    }
}

/// Whether one line, without its line end, is a control.
fn control(line: &[u8]) -> bool {
    let Some((kind, rest)) =
        Kind::ALL.iter().find_map(|kind| Some((*kind, line.strip_prefix(kind.word().as_bytes())?)))
    else {
        return false;
    };
    let Some((rest, _)) = rest.strip_prefix(b" ").and_then(unquoted) else {
        return false;
    };
    let Some((rest, value)) = rest.strip_prefix(b" ").and_then(unquoted) else {
        return false;
    };
    (rest.is_empty() || rest == FOCUS) && !(kind == Kind::Field && value)
}

/// Whether `text` is an outline: at most `OUTLINE_MAX` bytes, every line a
/// control and ended, no field with a value, and the line `cut` nowhere but
/// at the end. A program can publish anything; `desktop` keeps only this.
pub fn valid(text: &[u8]) -> bool {
    if text.len() > OUTLINE_MAX {
        return false;
    }
    let Some(lines) = text.strip_suffix(b"\n") else {
        return text.is_empty();
    };
    let lines = lines.strip_suffix(&CUT[..CUT.len() - 1]).map_or(Some(lines), |before| match before {
        [] => None,
        [controls @ .., b'\n'] => Some(controls),
        // `cut` is the end of a longer line.
        _ => Some(lines),
    });
    lines.is_none_or(|lines| lines.split(|&byte| byte == b'\n').all(control))
}

/// The newest outline of each of `N` programs, in memory the caller gave.
pub struct Kept<'a, const N: usize> {
    text: &'a mut [u8],
    len: [usize; N],
}

impl<'a, const N: usize> Kept<'a, N> {
    /// `None` when the memory has less than `OUTLINE_MAX` bytes for each
    /// program.
    pub fn new(text: &'a mut [u8]) -> Option<Kept<'a, N>> {
        (text.len() >= N * OUTLINE_MAX).then_some(Kept { text, len: [0; N] })
    }

    /// Keeps `text` for the program at `place`. A text that is no outline
    /// ([`valid`]) is dropped, and the one before stays.
    pub fn keep(&mut self, place: usize, text: &[u8]) {
        if valid(text) {
            self.text[place * OUTLINE_MAX..][..text.len()].copy_from_slice(text);
            self.len[place] = text.len();
        }
    }

    /// The outline of the program at `place`: empty when it sent none.
    pub fn of(&self, place: usize) -> &[u8] {
        &self.text[place * OUTLINE_MAX..][..self.len[place]]
    }

    /// The program at `place` is gone.
    pub fn forget(&mut self, place: usize) {
        self.len[place] = 0;
    }
}
