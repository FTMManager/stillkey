//! The messages of the assistant (docs/13 section 8.3): types 60 to 79, with
//! fixed little-endian layouts like those of `crate::msg`. The first four
//! bytes are the type; the fields follow in order with no padding.
//!
//! A *line* is an action code and a target: the process name of an app for
//! `start`, `see`, `type` and `end`, a path for `read`. A list of lines is
//! written as its count, the length of what follows, and for each line one
//! byte of action, one byte of target length and the target.
//!
//! Nothing here panics on any input: a message that is not exactly one of
//! the layouts is refused whole.

/// Room for the longest message of the three kinds that carry a text.
pub const LARGE_MESSAGE: usize = 4864;
/// The longest outline, text of a turn or text of a reply.
pub const TEXT_MAX: usize = 4096;
/// Lines in one request.
pub const LINES_MAX: usize = 8;
/// Lines in a turn's list of the tools held.
pub const TOOLS_MAX: usize = 16;
/// The targets of one list together.
pub const TARGETS_MAX: usize = 384;
/// The longest target of one line.
pub const TARGET_MAX: usize = 255;
/// Grant ids in one `Take`.
pub const TAKE_MAX: usize = 16;

pub const T_REQUEST_LIST: u32 = 60;
pub const T_REPLY_LIST: u32 = 61;
pub const T_GIVEN: u32 = 62;
pub const T_ASK_LIST: u32 = 63;
pub const T_ANSWER_LIST: u32 = 64;
pub const T_GIVE: u32 = 65;
pub const T_TAKE: u32 = 66;
pub const T_HANDS_OFF: u32 = 67;
pub const T_HANDS_OFF_DONE: u32 = 68;
pub const T_CONTROL_START: u32 = 70;
pub const T_CONTROL_OUTLINE: u32 = 71;
pub const T_CONTROL_KEY: u32 = 72;
pub const T_CONTROL_END: u32 = 73;
pub const T_CONTROL_REPLY: u32 = 74;
pub const T_OUTLINE: u32 = 75;
pub const T_MODEL_TURN: u32 = 76;
pub const T_MODEL_REPLY: u32 = 77;
pub const T_NO_MODEL: u32 = 78;
pub const T_MODEL_STATE: u32 = 79;

/// `ControlReply.result` (docs/13 section 8.5).
pub const CONTROL_DONE: u32 = 0;
pub const CONTROL_DROPPED: u32 = 1;
pub const CONTROL_NOT_ALLOWED: u32 = 2;
pub const CONTROL_NOT_RUNNING: u32 = 3;

/// `ModelTurn.role`: what is new in the turn.
pub const ROLE_USER: u32 = 1;
pub const ROLE_RESULT: u32 = 2;

pub const fn role_name(role: u32) -> Option<&'static str> {
    match role {
        ROLE_USER => Some("user"),
        ROLE_RESULT => Some("result"),
        _ => None,
    }
}

/// `ModelReply.tool`: a text, `ask`, or the code of an action.
pub const TOOL_TEXT: u32 = 0;
pub const TOOL_ASK: u32 = 0x10;

/// `NoModel.why`.
pub const NO_MODEL_DOWN: u32 = 1;
pub const NO_MODEL_TIMEOUT: u32 = 2;
pub const NO_MODEL_REFUSED: u32 = 3;
pub const NO_MODEL_BUSY: u32 = 4;

pub const fn no_model_name(why: u32) -> Option<&'static str> {
    match why {
        NO_MODEL_DOWN => Some("down"),
        NO_MODEL_TIMEOUT => Some("timeout"),
        NO_MODEL_REFUSED => Some("refused"),
        NO_MODEL_BUSY => Some("busy"),
        _ => None,
    }
}

/// One line of a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line<'a> {
    pub action: u32,
    pub target: &'a [u8],
}

/// A list of lines as it travels: whole lines, at most `TOOLS_MAX` of them,
/// whose targets together are at most `TARGETS_MAX` bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lines<'a> {
    count: u32,
    bytes: &'a [u8],
}

impl<'a> Lines<'a> {
    /// The list of no line.
    pub const EMPTY: Lines<'static> = Lines { count: 0, bytes: &[] };

    /// The list of `count` lines at the front of `bytes`, and what follows
    /// it. `None` when the lines are cut short, are more than `max`, or name
    /// more than `TARGETS_MAX` bytes of targets.
    pub fn split(count: u32, bytes: &'a [u8], max: usize) -> Option<(Lines<'a>, &'a [u8])> {
        if count as usize > max || max > TOOLS_MAX {
            return None;
        }
        let mut at = 0usize;
        let mut targets = 0usize;
        for _ in 0..count {
            let len = *bytes.get(at + 1)? as usize;
            at += 2 + len;
            targets += len;
        }
        if at > bytes.len() || targets > TARGETS_MAX {
            return None;
        }
        Some((Lines { count, bytes: &bytes[..at] }, &bytes[at..]))
    }

    /// The list that is exactly `bytes`.
    pub fn parse(count: u32, bytes: &'a [u8], max: usize) -> Option<Lines<'a>> {
        match Lines::split(count, bytes, max)? {
            (lines, []) => Some(lines),
            _ => None,
        }
    }

    pub fn count(&self) -> u32 {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// The lines as they travel, without their count.
    pub fn bytes(&self) -> &'a [u8] {
        self.bytes
    }

    pub fn iter(&self) -> LineIter<'a> {
        LineIter { left: self.count, bytes: self.bytes }
    }

    pub fn get(&self, index: usize) -> Option<Line<'a>> {
        self.iter().nth(index)
    }
}

/// The lines of a list, in order.
#[derive(Clone, Debug)]
pub struct LineIter<'a> {
    left: u32,
    bytes: &'a [u8],
}

impl<'a> Iterator for LineIter<'a> {
    type Item = Line<'a>;

    fn next(&mut self) -> Option<Line<'a>> {
        if self.left == 0 {
            return None;
        }
        let action = *self.bytes.first()? as u32;
        let len = *self.bytes.get(1)? as usize;
        let target = self.bytes.get(2..2 + len)?;
        self.bytes = &self.bytes[2 + len..];
        self.left -= 1;
        Some(Line { action, target })
    }
}

/// A list that is built line by line.
#[derive(Clone, Copy, Debug)]
pub struct LinesBuf {
    bytes: [u8; 2 * TOOLS_MAX + TARGETS_MAX],
    len: usize,
    count: u32,
    max: u32,
    targets: usize,
}

impl LinesBuf {
    /// An empty list that takes `max` lines, and never more than `TOOLS_MAX`.
    pub const fn new(max: usize) -> LinesBuf {
        let max = if max > TOOLS_MAX { TOOLS_MAX } else { max };
        LinesBuf { bytes: [0; 2 * TOOLS_MAX + TARGETS_MAX], len: 0, count: 0, max: max as u32, targets: 0 }
    }

    /// Appends one line. `false`, and nothing changes, when the list is
    /// full, the action is no byte, the target is longer than 255 bytes, or
    /// the targets together would pass `TARGETS_MAX`.
    pub fn push(&mut self, action: u32, target: &[u8]) -> bool {
        if self.count >= self.max
            || action > u8::MAX as u32
            || target.len() > TARGET_MAX
            || self.targets + target.len() > TARGETS_MAX
        {
            return false;
        }
        let end = self.len + 2 + target.len();
        self.bytes[self.len] = action as u8;
        self.bytes[self.len + 1] = target.len() as u8;
        self.bytes[self.len + 2..end].copy_from_slice(target);
        self.len = end;
        self.count += 1;
        self.targets += target.len();
        true
    }

    pub fn clear(&mut self) {
        self.len = 0;
        self.count = 0;
        self.targets = 0;
    }

    pub fn lines(&self) -> Lines<'_> {
        Lines { count: self.count, bytes: &self.bytes[..self.len] }
    }
}

/// One message of types 60 to 79. Lists and texts borrow from the bytes
/// decoded. Handles travel beside a message and are not in it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Assist<'a> {
    /// An app asks `permd` for several things at once.
    RequestList {
        lines: Lines<'a>,
    },
    /// A status for each line asked, in their order; `count` of them.
    ReplyList {
        count: u32,
        statuses: [u32; LINES_MAX],
    },
    /// Lines the person granted on the access sheet; nobody asked.
    Given {
        lines: Lines<'a>,
    },
    AskList {
        request_id: u64,
        pid: u64,
        registry_id: u32,
        outside: u32,
        lines: Lines<'a>,
    },
    /// A bit for each line allowed, and one for each line allowed that the
    /// desktop cannot serve.
    AnswerList {
        request_id: u64,
        allow: u32,
        unserved: u32,
    },
    Give {
        pid: u64,
        lines: Lines<'a>,
    },
    /// Grant ids whose tick was removed; `count` of them.
    Take {
        count: u32,
        ids: [u64; TAKE_MAX],
    },
    HandsOff,
    HandsOffDone {
        revoked: u32,
    },
    ControlStart,
    ControlOutline,
    ControlKey {
        key: u32,
        mods: u32,
        state: u32,
    },
    ControlEnd,
    ControlReply {
        result: u32,
    },
    Outline {
        text: &'a [u8],
    },
    ModelTurn {
        role: u32,
        tools: Lines<'a>,
        text: &'a [u8],
    },
    ModelReply {
        tool: u32,
        lines: Lines<'a>,
        text: &'a [u8],
    },
    NoModel {
        why: u32,
    },
    ModelState {
        up: u32,
    },
}

impl<'a> Assist<'a> {
    /// The type a message begins with.
    pub const fn kind(&self) -> u32 {
        match self {
            Assist::RequestList { .. } => T_REQUEST_LIST,
            Assist::ReplyList { .. } => T_REPLY_LIST,
            Assist::Given { .. } => T_GIVEN,
            Assist::AskList { .. } => T_ASK_LIST,
            Assist::AnswerList { .. } => T_ANSWER_LIST,
            Assist::Give { .. } => T_GIVE,
            Assist::Take { .. } => T_TAKE,
            Assist::HandsOff => T_HANDS_OFF,
            Assist::HandsOffDone { .. } => T_HANDS_OFF_DONE,
            Assist::ControlStart => T_CONTROL_START,
            Assist::ControlOutline => T_CONTROL_OUTLINE,
            Assist::ControlKey { .. } => T_CONTROL_KEY,
            Assist::ControlEnd => T_CONTROL_END,
            Assist::ControlReply { .. } => T_CONTROL_REPLY,
            Assist::Outline { .. } => T_OUTLINE,
            Assist::ModelTurn { .. } => T_MODEL_TURN,
            Assist::ModelReply { .. } => T_MODEL_REPLY,
            Assist::NoModel { .. } => T_NO_MODEL,
            Assist::ModelState { .. } => T_MODEL_STATE,
        }
    }

    /// Writes the message at the start of `out` and gives its length; `None`
    /// when it does not fit `out`, a text is longer than `TEXT_MAX`, a list
    /// has more lines than its place takes, or a count passes its array.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut w = Writer { out, at: 0 };
        w.u32(self.kind())?;
        match *self {
            Assist::RequestList { lines } | Assist::Given { lines } => w.lines(lines, LINES_MAX)?,
            Assist::ReplyList { count, statuses } => {
                w.u32(count)?;
                for status in statuses.get(..count as usize)? {
                    w.u32(*status)?;
                }
            }
            Assist::AskList { request_id, pid, registry_id, outside, lines } => {
                w.u64(request_id)?;
                w.u64(pid)?;
                w.u32(registry_id)?;
                w.u32(outside)?;
                w.lines(lines, LINES_MAX)?;
            }
            Assist::AnswerList { request_id, allow, unserved } => {
                w.u64(request_id)?;
                w.u32(allow)?;
                w.u32(unserved)?;
            }
            Assist::Give { pid, lines } => {
                w.u64(pid)?;
                w.lines(lines, LINES_MAX)?;
            }
            Assist::Take { count, ids } => {
                w.u32(count)?;
                for id in ids.get(..count as usize)? {
                    w.u64(*id)?;
                }
            }
            Assist::HandsOff | Assist::ControlStart | Assist::ControlOutline | Assist::ControlEnd => {}
            Assist::HandsOffDone { revoked } => w.u32(revoked)?,
            Assist::ControlKey { key, mods, state } => {
                w.u32(key)?;
                w.u32(mods)?;
                w.u32(state)?;
            }
            Assist::ControlReply { result } => w.u32(result)?,
            Assist::Outline { text } => w.text(text)?,
            Assist::ModelTurn { role, tools, text } => {
                w.u32(role)?;
                w.lines(tools, TOOLS_MAX)?;
                w.text(text)?;
            }
            Assist::ModelReply { tool, lines, text } => {
                w.u32(tool)?;
                w.lines(lines, LINES_MAX)?;
                w.text(text)?;
            }
            Assist::NoModel { why } => w.u32(why)?,
            Assist::ModelState { up } => w.u32(up)?,
        }
        Some(w.at)
    }

    /// Reads one message that is exactly `bytes`; `None` for anything else.
    pub fn decode(bytes: &'a [u8]) -> Option<Assist<'a>> {
        if bytes.len() > LARGE_MESSAGE {
            return None;
        }
        let mut r = Reader { bytes };
        let msg = match r.u32()? {
            T_REQUEST_LIST => Assist::RequestList { lines: r.lines(LINES_MAX)? },
            T_REPLY_LIST => {
                let count = r.u32()?;
                let mut statuses = [0; LINES_MAX];
                for status in statuses.get_mut(..count as usize)? {
                    *status = r.u32()?;
                }
                Assist::ReplyList { count, statuses }
            }
            T_GIVEN => Assist::Given { lines: r.lines(LINES_MAX)? },
            T_ASK_LIST => Assist::AskList {
                request_id: r.u64()?,
                pid: r.u64()?,
                registry_id: r.u32()?,
                outside: r.u32()?,
                lines: r.lines(LINES_MAX)?,
            },
            T_ANSWER_LIST => Assist::AnswerList { request_id: r.u64()?, allow: r.u32()?, unserved: r.u32()? },
            T_GIVE => Assist::Give { pid: r.u64()?, lines: r.lines(LINES_MAX)? },
            T_TAKE => {
                let count = r.u32()?;
                let mut ids = [0; TAKE_MAX];
                for id in ids.get_mut(..count as usize)? {
                    *id = r.u64()?;
                }
                Assist::Take { count, ids }
            }
            T_HANDS_OFF => Assist::HandsOff,
            T_HANDS_OFF_DONE => Assist::HandsOffDone { revoked: r.u32()? },
            T_CONTROL_START => Assist::ControlStart,
            T_CONTROL_OUTLINE => Assist::ControlOutline,
            T_CONTROL_KEY => Assist::ControlKey { key: r.u32()?, mods: r.u32()?, state: r.u32()? },
            T_CONTROL_END => Assist::ControlEnd,
            T_CONTROL_REPLY => Assist::ControlReply { result: r.u32()? },
            T_OUTLINE => Assist::Outline { text: r.text()? },
            T_MODEL_TURN => Assist::ModelTurn { role: r.u32()?, tools: r.lines(TOOLS_MAX)?, text: r.text()? },
            T_MODEL_REPLY => Assist::ModelReply { tool: r.u32()?, lines: r.lines(LINES_MAX)?, text: r.text()? },
            T_NO_MODEL => Assist::NoModel { why: r.u32()? },
            T_MODEL_STATE => Assist::ModelState { up: r.u32()? },
            _ => return None,
        };
        if r.bytes.is_empty() { Some(msg) } else { None }
    }
}

/// Reads fields from the front of a byte string.
struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let field = self.bytes.get(..len)?;
        self.bytes = &self.bytes[len..];
        Some(field)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    /// A count, the length of the lines, and the lines.
    fn lines(&mut self, max: usize) -> Option<Lines<'a>> {
        let count = self.u32()?;
        let len = self.u32()? as usize;
        Lines::parse(count, self.take(len)?, max)
    }

    fn text(&mut self) -> Option<&'a [u8]> {
        let len = self.u32()? as usize;
        if len > TEXT_MAX {
            return None;
        }
        self.take(len)
    }
}

/// Writes fields to the front of a buffer and counts them.
struct Writer<'a> {
    out: &'a mut [u8],
    at: usize,
}

impl Writer<'_> {
    fn put(&mut self, field: &[u8]) -> Option<()> {
        let end = self.at.checked_add(field.len())?;
        if end > LARGE_MESSAGE {
            return None;
        }
        self.out.get_mut(self.at..end)?.copy_from_slice(field);
        self.at = end;
        Some(())
    }

    fn u32(&mut self, value: u32) -> Option<()> {
        self.put(&value.to_le_bytes())
    }

    fn u64(&mut self, value: u64) -> Option<()> {
        self.put(&value.to_le_bytes())
    }

    fn lines(&mut self, lines: Lines<'_>, max: usize) -> Option<()> {
        if lines.count() as usize > max {
            return None;
        }
        self.u32(lines.count())?;
        self.u32(lines.bytes().len() as u32)?;
        self.put(lines.bytes())
    }

    fn text(&mut self, text: &[u8]) -> Option<()> {
        if text.len() > TEXT_MAX {
            return None;
        }
        self.u32(text.len() as u32)?;
        self.put(text)
    }
}
