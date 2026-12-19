//! The frames of the model link (docs/13 section 8.4), the same code in
//! `modeld` and in the bridge on the host. A frame is
//!
//! ```text
//! 53 4B | kind (1) | length (2, little-endian) | payload | CRC-32 (4, little-endian)
//! ```
//!
//! and the CRC is the IEEE one, over kind, length and payload. A reader that
//! finds no `53 4B`, a length above the limit, a wrong CRC or a payload that
//! is not of its kind drops one byte and looks again, so a broken frame
//! costs that frame and not the stream.
//!
//! Nothing here panics on any input.

use crate::assist::{LINES_MAX, Lines, TEXT_MAX, TOOLS_MAX};

/// The version both sides say in `HELLO` and `HELLO_ACK`.
pub const VERSION: u8 = 1;
/// The two bytes a frame begins with: `SK`.
pub const MAGIC: [u8; 2] = [0x53, 0x4B];
/// The longest payload.
pub const PAYLOAD_MAX: usize = 4608;
/// Magic, kind and length.
pub const HEADER: usize = 5;
/// The longest frame.
pub const FRAME_MAX: usize = HEADER + PAYLOAD_MAX + 4;

pub const KIND_HELLO: u8 = 1;
pub const KIND_TURN: u8 = 2;
pub const KIND_HELLO_ACK: u8 = 0x81;
pub const KIND_TEXT: u8 = 0x82;
pub const KIND_CALL: u8 = 0x83;
pub const KIND_NO_MODEL: u8 = 0x84;

const fn crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut n = 0;
    while n < 256 {
        let mut value = n as u32;
        let mut bit = 0;
        while bit < 8 {
            value = if value & 1 == 1 { 0xEDB8_8320 ^ (value >> 1) } else { value >> 1 };
            bit += 1;
        }
        table[n] = value;
        n += 1;
    }
    table
}

static CRC_TABLE: [u32; 256] = crc_table();

/// The CRC-32 of zip and of Ethernet.
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc = CRC_TABLE[((crc ^ byte as u32) & 0xFF) as usize] ^ (crc >> 8);
    }
    !crc
}

/// One frame. Lists and texts borrow from the bytes read. `role`, `tool`
/// and `why` are one byte each on the link; their codes are those of
/// `crate::assist`, and the reader takes whatever byte stands there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame<'a> {
    Hello { version: u8 },
    Turn { client: u32, role: u32, tools: Lines<'a>, text: &'a [u8] },
    HelloAck { version: u8 },
    Text { client: u32, text: &'a [u8] },
    Call { client: u32, tool: u32, lines: Lines<'a>, text: &'a [u8] },
    NoModel { client: u32, why: u32 },
}

impl<'a> Frame<'a> {
    pub const fn kind(&self) -> u8 {
        match self {
            Frame::Hello { .. } => KIND_HELLO,
            Frame::Turn { .. } => KIND_TURN,
            Frame::HelloAck { .. } => KIND_HELLO_ACK,
            Frame::Text { .. } => KIND_TEXT,
            Frame::Call { .. } => KIND_CALL,
            Frame::NoModel { .. } => KIND_NO_MODEL,
        }
    }

    /// Writes the whole frame at the start of `out` and gives its length;
    /// `None` when it does not fit `out`, a text is longer than `TEXT_MAX`,
    /// a list has more lines than its place takes, or a code is no byte.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut w = Writer { out, at: HEADER };
        match *self {
            Frame::Hello { version } | Frame::HelloAck { version } => w.put(&[version])?,
            Frame::Turn { client, role, tools, text } => {
                w.put(&client.to_le_bytes())?;
                w.byte(role)?;
                w.lines(tools, TOOLS_MAX)?;
                w.text(text)?;
            }
            Frame::Text { client, text } => {
                w.put(&client.to_le_bytes())?;
                w.text(text)?;
            }
            Frame::Call { client, tool, lines, text } => {
                w.put(&client.to_le_bytes())?;
                w.byte(tool)?;
                w.lines(lines, LINES_MAX)?;
                w.text(text)?;
            }
            Frame::NoModel { client, why } => {
                w.put(&client.to_le_bytes())?;
                w.byte(why)?;
            }
        }
        let end = w.at;
        let payload = end - HEADER;
        if payload > PAYLOAD_MAX {
            return None;
        }
        let out = w.out;
        out[..2].copy_from_slice(&MAGIC);
        out[2] = self.kind();
        out[3..HEADER].copy_from_slice(&(payload as u16).to_le_bytes());
        let crc = crc32(&out[2..end]);
        out.get_mut(end..end + 4)?.copy_from_slice(&crc.to_le_bytes());
        Some(end + 4)
    }

    /// The frame of `kind` whose payload is exactly `payload`.
    fn parse(kind: u8, payload: &'a [u8]) -> Option<Frame<'a>> {
        let mut r = Reader { bytes: payload };
        let frame = match kind {
            KIND_HELLO => Frame::Hello { version: r.byte()? as u8 },
            KIND_TURN => Frame::Turn { client: r.u32()?, role: r.byte()?, tools: r.lines(TOOLS_MAX)?, text: r.text()? },
            KIND_HELLO_ACK => Frame::HelloAck { version: r.byte()? as u8 },
            KIND_TEXT => Frame::Text { client: r.u32()?, text: r.text()? },
            KIND_CALL => Frame::Call { client: r.u32()?, tool: r.byte()?, lines: r.lines(LINES_MAX)?, text: r.text()? },
            KIND_NO_MODEL => Frame::NoModel { client: r.u32()?, why: r.byte()? },
            _ => return None,
        };
        if r.bytes.is_empty() { Some(frame) } else { None }
    }
}

/// What a reader found at the front of a stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scan<'a> {
    /// A whole frame; `used` bytes of the stream are done with, the frame
    /// and whatever stood before it.
    Frame { frame: Frame<'a>, used: usize },
    /// No whole frame yet. The first `skip` bytes can never be part of one
    /// and can go; the rest may be the beginning of a frame.
    More { skip: usize },
}

/// Looks for the next whole frame in `stream`.
pub fn scan(stream: &[u8]) -> Scan<'_> {
    let mut from = 0;
    loop {
        let Some(found) = stream[from..].iter().position(|&byte| byte == MAGIC[0]) else {
            return Scan::More { skip: stream.len() };
        };
        let at = from + found;
        let rest = &stream[at..];
        if rest.len() < 2 {
            return Scan::More { skip: at };
        }
        if rest[1] != MAGIC[1] {
            from = at + 1;
            continue;
        }
        if rest.len() < HEADER {
            return Scan::More { skip: at };
        }
        let payload = u16::from_le_bytes([rest[3], rest[4]]) as usize;
        if payload > PAYLOAD_MAX {
            from = at + 1;
            continue;
        }
        let end = HEADER + payload;
        if rest.len() < end + 4 {
            return Scan::More { skip: at };
        }
        let stored = u32::from_le_bytes([rest[end], rest[end + 1], rest[end + 2], rest[end + 3]]);
        if crc32(&rest[2..end]) == stored
            && let Some(frame) = Frame::parse(rest[2], &rest[HEADER..end])
        {
            return Scan::Frame { frame, used: at + end + 4 };
        }
        from = at + 1;
    }
}

/// Reads fields from the front of a payload.
struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let field = self.bytes.get(..len)?;
        self.bytes = &self.bytes[len..];
        Some(field)
    }

    fn byte(&mut self) -> Option<u32> {
        Some(self.take(1)?[0] as u32)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    /// The number of lines, and the lines.
    fn lines(&mut self, max: usize) -> Option<Lines<'a>> {
        let count = self.byte()?;
        let (lines, rest) = Lines::split(count, self.bytes, max)?;
        self.bytes = rest;
        Some(lines)
    }

    fn text(&mut self) -> Option<&'a [u8]> {
        let len = u16::from_le_bytes(self.take(2)?.try_into().ok()?) as usize;
        if len > TEXT_MAX {
            return None;
        }
        self.take(len)
    }
}

/// Writes the fields of a payload.
struct Writer<'a> {
    out: &'a mut [u8],
    at: usize,
}

impl Writer<'_> {
    fn put(&mut self, field: &[u8]) -> Option<()> {
        let end = self.at.checked_add(field.len())?;
        self.out.get_mut(self.at..end)?.copy_from_slice(field);
        self.at = end;
        Some(())
    }

    fn byte(&mut self, value: u32) -> Option<()> {
        self.put(&[u8::try_from(value).ok()?])
    }

    fn lines(&mut self, lines: Lines<'_>, max: usize) -> Option<()> {
        if lines.count() as usize > max {
            return None;
        }
        self.byte(lines.count())?;
        self.put(lines.bytes())
    }

    fn text(&mut self, text: &[u8]) -> Option<()> {
        if text.len() > TEXT_MAX {
            return None;
        }
        self.put(&(text.len() as u16).to_le_bytes())?;
        self.put(text)
    }
}
