//! What the operator types at `shell` (docs/11 section 9): how the bytes
//! of the console become lines, and what a line asks for.

use stillkey_abi::SHELL_LINE_MAX;

/// The longest line `shell` takes.
pub const LINE_MAX: usize = SHELL_LINE_MAX as usize;

/// What a byte from the console did to the line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Typed<'a> {
    /// The line goes on.
    Nothing,
    /// The line ended; this is it. An empty line gives `Nothing`.
    Line(&'a [u8]),
    /// The line ended, and it was longer than 64 bytes: it is refused whole.
    TooLong,
}

/// The line being typed.
pub struct LineEditor {
    bytes: [u8; LINE_MAX],
    len: usize,
    /// More than `LINE_MAX` bytes came: the rest of the line is dropped.
    long: bool,
}

impl Default for LineEditor {
    fn default() -> LineEditor {
        LineEditor::new()
    }
}

impl LineEditor {
    pub const fn new() -> LineEditor {
        LineEditor { bytes: [0; LINE_MAX], len: 0, long: false }
    }

    /// Takes one byte: CR or LF ends the line, backspace and delete remove
    /// a byte, other bytes below 0x20 are ignored.
    pub fn push(&mut self, byte: u8) -> Typed<'_> {
        match byte {
            b'\r' | b'\n' => {
                let len = core::mem::take(&mut self.len);
                if core::mem::take(&mut self.long) {
                    Typed::TooLong
                } else if len == 0 {
                    Typed::Nothing
                } else {
                    Typed::Line(&self.bytes[..len])
                }
            }
            // A line that is refused stays refused.
            0x08 | 0x7F if !self.long => {
                self.len = self.len.saturating_sub(1);
                Typed::Nothing
            }
            0x00..=0x1F | 0x7F => Typed::Nothing,
            _ if self.len == LINE_MAX => {
                self.long = true;
                Typed::Nothing
            }
            _ => {
                self.bytes[self.len] = byte;
                self.len += 1;
                Typed::Nothing
            }
        }
    }
}

/// What a line asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Ps,
    Grants,
    Requests,
    /// `grant <id>` and `deny [id]`. A `deny` without an id: the request
    /// that has waited longest. A `grant` always names its request,
    /// because which one has waited longest can change while the line is
    /// typed.
    Decide {
        allow: bool,
        request: Option<u64>,
    },
    Revoke {
        grant: u64,
    },
    /// `audit [all]`: the last 20 entries of each ring, or all.
    Audit {
        all: bool,
    },
}

/// How many entries of a ring `audit` shows without `all`.
pub const AUDIT_LAST: usize = 20;

/// What the first pass of `audit` over a ring saw. The second pass prints
/// the entries of `span` and stops there: an entry that came after the
/// first pass is no part of the answer, so a program that keeps adding
/// entries cannot keep the command going.
#[derive(Clone, Copy, Debug)]
pub struct Seen {
    first: u64,
    /// The numbers of the last entries, in a ring.
    recent: [u64; AUDIT_LAST],
    count: usize,
}

impl Default for Seen {
    fn default() -> Seen {
        Seen::new()
    }
}

impl Seen {
    pub const fn new() -> Seen {
        Seen { first: 0, recent: [0; AUDIT_LAST], count: 0 }
    }

    /// An entry of the first pass, by its number, in the order read.
    pub fn note(&mut self, seq: u64) {
        if self.count == 0 {
            self.first = seq;
        }
        self.recent[self.count % AUDIT_LAST] = seq;
        self.count += 1;
    }

    /// The numbers of the first and of the last entry to print: of all
    /// that were seen, or of the last 20. `None` if none was seen.
    pub fn span(&self, all: bool) -> Option<(u64, u64)> {
        let newest = self.recent[self.count.checked_sub(1)? % AUDIT_LAST];
        // In a full ring the oldest number stands where the next would go.
        let oldest = if all || self.count <= AUDIT_LAST { self.first } else { self.recent[self.count % AUDIT_LAST] };
        Some((oldest, newest))
    }
}

/// Reads a line. The error is what `shell` tells the operator.
pub fn parse(line: &[u8]) -> Result<Command, &'static str> {
    let mut words = line.split(|&byte| byte == b' ').filter(|word| !word.is_empty());
    let name = words.next().unwrap_or(&[]);
    let (first, more) = (words.next(), words.next().is_some());
    let usage = |text: &'static str, command: Option<Command>| match command {
        Some(command) if !more => Ok(command),
        _ => Err(text),
    };
    match name {
        b"ps" => usage("usage: ps", first.is_none().then_some(Command::Ps)),
        b"grants" => usage("usage: grants", first.is_none().then_some(Command::Grants)),
        b"requests" => usage("usage: requests", first.is_none().then_some(Command::Requests)),
        b"grant" => usage("usage: grant <request id>", first.and_then(|word| decide(true, Some(word)))),
        b"deny" => usage("usage: deny [request id]", decide(false, first)),
        b"revoke" => usage("usage: revoke <grant id>", first.and_then(number).map(|grant| Command::Revoke { grant })),
        b"audit" => usage(
            "usage: audit [all]",
            match first {
                None => Some(Command::Audit { all: false }),
                Some(b"all") => Some(Command::Audit { all: true }),
                Some(_) => None,
            },
        ),
        _ => Err("unknown command"),
    }
}

/// `grant` or `deny` with the word after it, if there is one.
fn decide(allow: bool, word: Option<&[u8]>) -> Option<Command> {
    match word {
        None => Some(Command::Decide { allow, request: None }),
        Some(word) => number(word).map(|id| Command::Decide { allow, request: Some(id) }),
    }
}

/// A number as a person types an id: decimal digits and nothing else.
fn number(word: &[u8]) -> Option<u64> {
    if word.is_empty() {
        return None;
    }
    word.iter().try_fold(0u64, |value, &byte| {
        let digit = byte.checked_sub(b'0').filter(|&digit| digit <= 9)?;
        value.checked_mul(10)?.checked_add(u64::from(digit))
    })
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec::Vec;

    use super::*;

    /// What the editor makes of `bytes`: every line that ended, and a mark
    /// for each refused one.
    fn typed(editor: &mut LineEditor, bytes: &[u8]) -> Vec<Vec<u8>> {
        let mut lines = Vec::new();
        for &byte in bytes {
            match editor.push(byte) {
                Typed::Nothing => {}
                Typed::Line(line) => lines.push(line.to_vec()),
                Typed::TooLong => lines.push(b"<too long>".to_vec()),
            }
        }
        lines
    }

    #[test]
    fn a_line_ends_at_cr_or_lf_and_an_empty_one_is_nothing() {
        let mut editor = LineEditor::new();
        assert_eq!(typed(&mut editor, b"ps\rgrants\n"), [b"ps".to_vec(), b"grants".to_vec()]);
        // A terminal that sends both ends one line, not two.
        assert_eq!(typed(&mut editor, b"audit all\r\n\r\n\n"), [b"audit all".to_vec()]);
        assert!(typed(&mut editor, b"gra").is_empty());
        assert_eq!(typed(&mut editor, b"nt\r"), [b"grant".to_vec()]);
    }

    #[test]
    fn backspace_and_delete_remove_a_byte_and_stop_at_the_start() {
        let mut editor = LineEditor::new();
        assert_eq!(typed(&mut editor, b"px\x08s\r"), [b"ps".to_vec()]);
        assert_eq!(typed(&mut editor, b"denz\x7Fy 4\x7F3\r"), [b"deny 3".to_vec()]);
        assert_eq!(typed(&mut editor, b"\x08\x08\x7Fps\r"), [b"ps".to_vec()]);
        assert!(typed(&mut editor, b"x\x08\r").is_empty());
    }

    #[test]
    fn other_control_bytes_are_ignored() {
        let mut editor = LineEditor::new();
        assert_eq!(typed(&mut editor, b"\x1B[Ap\x00s\x07\t\r"), [b"[Aps".to_vec()]);
    }

    #[test]
    fn a_line_of_64_bytes_is_taken_and_one_of_65_is_refused_whole() {
        let mut editor = LineEditor::new();
        let mut line = [b'a'; LINE_MAX + 1];
        line[LINE_MAX] = b'\r';
        assert_eq!(typed(&mut editor, &line), [[b'a'; LINE_MAX].to_vec()]);
        let mut long = [b'b'; LINE_MAX + 2];
        long[LINE_MAX + 1] = b'\r';
        assert_eq!(typed(&mut editor, &long), [b"<too long>".to_vec()]);
        // Nothing of it is left, and removing bytes does not bring it back.
        assert_eq!(typed(&mut editor, b"ps\r"), [b"ps".to_vec()]);
        let mut cut = [b'c'; LINE_MAX + 4];
        cut[LINE_MAX + 1..].copy_from_slice(b"\x08\x08\r");
        assert_eq!(typed(&mut editor, &cut), [b"<too long>".to_vec()]);
    }

    #[test]
    fn the_commands_of_the_specification_are_read() {
        assert_eq!(parse(b"ps"), Ok(Command::Ps));
        assert_eq!(parse(b"grants"), Ok(Command::Grants));
        assert_eq!(parse(b"requests"), Ok(Command::Requests));
        assert_eq!(parse(b"grant 12"), Ok(Command::Decide { allow: true, request: Some(12) }));
        assert_eq!(parse(b"deny"), Ok(Command::Decide { allow: false, request: None }));
        assert_eq!(parse(b"deny 3"), Ok(Command::Decide { allow: false, request: Some(3) }));
        assert_eq!(parse(b"revoke 7"), Ok(Command::Revoke { grant: 7 }));
        assert_eq!(parse(b"audit"), Ok(Command::Audit { all: false }));
        assert_eq!(parse(b"audit all"), Ok(Command::Audit { all: true }));
        // Spaces around the words do not matter.
        assert_eq!(parse(b"  revoke   18446744073709551615 "), Ok(Command::Revoke { grant: u64::MAX }));
    }

    #[test]
    fn anything_else_is_refused_with_a_word_for_the_operator() {
        assert_eq!(parse(b"help"), Err("unknown command"));
        assert_eq!(parse(b"PS"), Err("unknown command"));
        assert_eq!(parse(b"grantx"), Err("unknown command"));
        assert_eq!(parse(b"   "), Err("unknown command"));
        assert_eq!(parse(b"ps 1"), Err("usage: ps"));
        assert_eq!(parse(b"grants all"), Err("usage: grants"));
        assert_eq!(parse(b"requests 1"), Err("usage: requests"));
        assert_eq!(parse(b"revoke"), Err("usage: revoke <grant id>"));
        assert_eq!(parse(b"revoke x"), Err("usage: revoke <grant id>"));
        assert_eq!(parse(b"revoke 1 2"), Err("usage: revoke <grant id>"));
        // A grant names its request: what waits longest can change while the line is typed.
        assert_eq!(parse(b"grant"), Err("usage: grant <request id>"));
        assert_eq!(parse(b"grant -1"), Err("usage: grant <request id>"));
        assert_eq!(parse(b"grant 1 2"), Err("usage: grant <request id>"));
        assert_eq!(parse(b"deny 0x10"), Err("usage: deny [request id]"));
        assert_eq!(parse(b"audit some"), Err("usage: audit [all]"));
        assert_eq!(parse(b"audit all now"), Err("usage: audit [all]"));
        // A number is digits and nothing else, and fits in 64 bits.
        assert_eq!(parse(b"revoke +7"), Err("usage: revoke <grant id>"));
        assert_eq!(parse(b"revoke 18446744073709551616"), Err("usage: revoke <grant id>"));
        assert_eq!(parse(b"revoke 7\xFF"), Err("usage: revoke <grant id>"));
    }

    fn seen(numbers: core::ops::RangeInclusive<u64>) -> Seen {
        let mut seen = Seen::new();
        numbers.for_each(|seq| seen.note(seq));
        seen
    }

    #[test]
    fn audit_prints_what_its_first_pass_saw() {
        assert_eq!(Seen::new().span(false), None);
        assert_eq!(Seen::new().span(true), None);
        assert_eq!(seen(5..=5).span(false), Some((5, 5)));
        assert_eq!(seen(5..=9).span(false), Some((5, 9)));
        assert_eq!(seen(5..=9).span(true), Some((5, 9)));
        // The last 20, or all; never an entry that came after the pass.
        assert_eq!(seen(1..=20).span(false), Some((1, 20)));
        assert_eq!(seen(1..=21).span(false), Some((2, 21)));
        assert_eq!(seen(5..=47).span(false), Some((28, 47)));
        assert_eq!(seen(5..=47).span(true), Some((5, 47)));
        assert_eq!(seen(300..=555).span(false), Some((536, 555)));
    }
}
