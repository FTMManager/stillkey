//! The conversation as the Assistant's surface shows it (docs/13 section
//! 9.5): each row in as many lines as it takes, and of all those lines the
//! last that the surface has room for, the newest at the bottom. What the
//! window draws and what its outline says are both made from this.

use sk_ui::outline::{Kind as Control, Outline};

use crate::talk::{Kind, Rows, Talk};

/// The bytes of the first cell of `bytes`: a whole character, or one byte
/// that is none. 0 for no bytes.
pub fn cell(bytes: &[u8]) -> usize {
    let len = match bytes.first() {
        None => return 0,
        Some(0xC2..=0xDF) => 2,
        Some(0xE0..=0xEF) => 3,
        Some(0xF0..=0xF4) => 4,
        Some(_) => return 1,
    };
    match bytes.get(..len).map(core::str::from_utf8) {
        Some(Ok(_)) => len,
        _ => 1,
    }
}

/// The lines of a text, from the first.
#[derive(Clone, Debug)]
pub struct Wrap<'a> {
    /// What no line has yet; `None` after the last line.
    rest: Option<&'a [u8]>,
    cells: usize,
}

impl<'a> Wrap<'a> {
    /// What follows a line: nothing more when no byte is left.
    fn then(&mut self, line: &'a [u8], after: &'a [u8]) -> Option<&'a [u8]> {
        self.rest = if after.is_empty() { None } else { Some(after) };
        Some(line)
    }
}

impl<'a> Iterator for Wrap<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        let rest = self.rest?;
        // Where the next cell begins, the cells before it, and the last
        // space among them that does not begin the line.
        let (mut end, mut count, mut space) = (0, 0, None);
        loop {
            match rest.get(end) {
                None => {
                    self.rest = None;
                    return Some(rest);
                }
                Some(b'\n') => return self.then(&rest[..end], &rest[end + 1..]),
                Some(b'\r') if rest.get(end + 1) == Some(&b'\n') => return self.then(&rest[..end], &rest[end + 2..]),
                // The line is full and the text goes on: it breaks at the
                // space that follows, at its last space, or at the cell.
                Some(b' ') if count == self.cells => return self.then(&rest[..end], &rest[end + 1..]),
                Some(_) if count == self.cells => {
                    return match space {
                        Some(at) => self.then(&rest[..at], &rest[at + 1..]),
                        None => self.then(&rest[..end], &rest[end..]),
                    };
                }
                Some(&byte) => {
                    if byte == b' ' && end > 0 {
                        space = Some(end);
                    }
                    end += cell(&rest[end..]);
                    count += 1;
                }
            }
        }
    }
}

/// The lines `text` takes on a surface of `cells` cells: it breaks at its
/// line breaks, and a line that is longer breaks at its last space, or at
/// the cell where it has none. A line break at the end adds no line; a text
/// with nothing in it is one line. A surface without a cell is taken to
/// have one.
pub fn wrap(text: &[u8], cells: usize) -> Wrap<'_> {
    Wrap { rest: Some(text), cells: cells.max(1) }
}

/// One line of the conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shown<'a> {
    pub kind: Kind,
    /// Whether it is the first line of its row.
    pub first: bool,
    pub text: &'a [u8],
}

/// The lines that are shown, from the top.
#[derive(Clone)]
pub struct Page<'a> {
    rows: Rows<'a>,
    cells: usize,
    /// The lines of the first row that have no room.
    skip: usize,
    /// The row whose lines are being given, and whether its first is due.
    now: Option<(Kind, bool, Wrap<'a>)>,
}

impl<'a> Iterator for Page<'a> {
    type Item = Shown<'a>;

    fn next(&mut self) -> Option<Shown<'a>> {
        loop {
            if let Some((kind, first, lines)) = &mut self.now
                && let Some(text) = lines.next()
            {
                let shown = Shown { kind: *kind, first: core::mem::take(first), text };
                if self.skip == 0 {
                    return Some(shown);
                }
                self.skip -= 1;
                continue;
            }
            let row = self.rows.next()?;
            self.now = Some((row.kind, true, wrap(row.text, self.cells)));
        }
    }
}

/// The last `room` lines of the conversation on a surface of `cells`
/// cells, or all of them when there are fewer.
pub fn page(talk: &Talk, cells: usize, room: usize) -> Page<'_> {
    // From the newest row back: the rows whose lines fill the room.
    let (mut lines, mut shown) = (0, 0);
    for row in talk.rows().rev() {
        if lines >= room {
            break;
        }
        lines += wrap(row.text, cells).count();
        shown += 1;
    }
    let mut rows = talk.rows();
    for _ in shown..talk.len() {
        rows.next();
    }
    Page { rows, cells, skip: lines.saturating_sub(room), now: None }
}

/// The word an outline has for the lines of a row.
const fn word(kind: Kind) -> &'static [u8] {
    match kind {
        Kind::You => b"You",
        Kind::Model => b"Model",
        Kind::Done => b"Done",
        Kind::Note => b"Note",
    }
}

/// Writes the outline (docs/13 section 8.8) of the surface that shows
/// `page(talk, cells, room)` and gives its length: the heading, a text that
/// says so while the assistant is at work (`busy`), a text for each line
/// shown that has something in it, and the field, which has the focus when
/// there is a `model` to type to. When that is longer than an outline may
/// be, the oldest lines are left out, as many as it takes: the newest lines
/// and the field are what a reader needs.
pub fn outline(talk: &Talk, cells: usize, room: usize, model: bool, busy: bool, out: &mut [u8]) -> usize {
    let lines = page(talk, cells, room).count();
    let mut left_out = 0;
    loop {
        let mut outline = Outline::new(&mut *out);
        let mut whole = outline.add(Control::Heading, b"Assistant", b"", false);
        if busy {
            whole &= outline.add(Control::Text, b"Status", b"Working", false);
        }
        for shown in page(talk, cells, room).skip(left_out).filter(|shown| !shown.text.is_empty()) {
            whole &= outline.add(Control::Text, word(shown.kind), shown.text, false);
        }
        whole &= outline.add(Control::Field, b"Message", b"", model);
        let len = outline.finish();
        // With no line left to leave out, the outline says that it is cut.
        if whole || left_out >= lines {
            return len;
        }
        left_out += 1;
    }
}
