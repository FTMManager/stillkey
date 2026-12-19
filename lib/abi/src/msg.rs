//! Messages between programs: fixed little-endian layouts, at most 512 bytes
//! each (docs/11 section 8.11, docs/12 section 8.5). The first four bytes are
//! the type; the fields follow in order with no padding. A path is a length
//! and that many bytes.
//!
//! Nothing here panics on any input: a message that is not exactly one of the
//! layouts is refused whole.

/// The longest message.
pub const MAX_MESSAGE: usize = 512;
/// The longest path inside a message.
pub const MAX_PATH: usize = 255;

pub const T_LAUNCH: u32 = 1;
pub const T_NEW_CLIENT: u32 = 2;
pub const T_NEW_CHANNELS: u32 = 3;
pub const T_TEST_EVENT: u32 = 4;
pub const T_TEST_CUE: u32 = 5;
/// The desktop's messages to and from `init` (docs/12 section 8.5).
pub const T_START: u32 = 6;
pub const T_START_FAILED: u32 = 7;
pub const T_ENTRY: u32 = 8;
/// `desktop` to `init`: the first frame is on the screen (docs/12 section
/// 8.5).
pub const T_READY: u32 = 9;
pub const T_REQUEST: u32 = 10;
pub const T_REPLY: u32 = 11;
pub const T_ASK: u32 = 20;
pub const T_ANSWER: u32 = 21;
pub const T_CANCEL: u32 = 22;
pub const T_RESULT: u32 = 23;
pub const T_LIST_GRANTS: u32 = 30;
pub const T_GRANT_LIST: u32 = 31;
pub const T_LIST_WAITING: u32 = 32;
pub const T_WAITING_LIST: u32 = 33;
pub const T_REVOKE_GRANT: u32 = 34;
pub const T_REVOKE_RESULT: u32 = 35;
/// The messages of a window channel (docs/12 section 8.5).
pub const T_CREATE_SURFACE: u32 = 40;
pub const T_SURFACE: u32 = 41;
pub const T_PRESENT: u32 = 42;
pub const T_KEY: u32 = 43;
pub const T_THEME: u32 = 44;
pub const T_LEAVE: u32 = 45;
pub const T_FRONT: u32 = 46;
pub const T_COVERED: u32 = 47;
/// The messages of the process-control channel.
pub const T_END_PROCESS: u32 = 50;
pub const T_END_RESULT: u32 = 51;

/// `Surface.format`: four bytes a pixel, red first; the stride is the
/// width times 4.
pub const SURFACE_RGBX: u32 = 1;

/// `Launch.scenario`: what the test run asks of the program.
pub const SCENARIO_NONE: u32 = 0;
pub const SCENARIO_M3: u32 = 1;
pub const SCENARIO_M3_DUP: u32 = 2;
pub const SCENARIO_M3_BROKERKILL: u32 = 3;
pub const SCENARIO_M3_PROBER: u32 = 4;
pub const SCENARIO_M3_BROKERLOOP: u32 = 5;
/// The scenarios of the desktop (docs/12 section 8.5).
pub const SCENARIO_M4: u32 = 16;
pub const SCENARIO_M4_TWOGRANTS: u32 = 17;
pub const SCENARIO_M4_IMPOSTER: u32 = 18;
pub const SCENARIO_M4_WBPROBE: u32 = 19;
pub const SCENARIO_M4_DESKTOPKILL: u32 = 20;
pub const SCENARIO_M4_CONTRAST: u32 = 21;
pub const SCENARIO_M4_DEBUG: u32 = 22;
pub const SCENARIO_M4_MODE: u32 = 23;
/// The scenarios of the assistant (docs/13 section 4).
pub const SCENARIO_M4_ASSIST: u32 = 24;
pub const SCENARIO_M4_ASSIST_HOSTILE: u32 = 25;
pub const SCENARIO_M4_ASSIST_NOLINK: u32 = 26;
pub const SCENARIO_M4_LINK: u32 = 27;
pub const SCENARIO_M4_CHGRANT: u32 = 28;

/// `Launch.flags`: run the self-test before the main work.
pub const LAUNCH_SELF_TEST: u32 = 1;
/// A window channel follows the request channel in the handles.
pub const LAUNCH_WINDOW: u32 = 2;
/// For `permd`: answers come from the desktop's prompt (D-S-11).
pub const LAUNCH_DESKTOP: u32 = 4;
/// `ui.contrast=high` was given.
pub const LAUNCH_CONTRAST: u32 = 8;
/// `debug=registers` was given.
pub const LAUNCH_DEBUG: u32 = 16;
/// For the Workbench: run the probe.
pub const LAUNCH_PROBE: u32 = 32;
/// A model channel follows the request channel in the handles.
pub const LAUNCH_MODEL: u32 = 64;

/// `TestEvent.code` and `TestCue.code`.
pub const EVENT_REVOKE_WELCOME: u32 = 1;
pub const EVENT_KILL_BROKER: u32 = 2;
pub const EVENT_FLOOD_IN_PLACE: u32 = 3;
/// From `assist-probe` under `m4-assist-hostile`: `init` ends `modeld`.
pub const EVENT_KILL_MODELD: u32 = 4;

/// `Outcome.outcome`.
pub const OUTCOME_GRANTED: u32 = 1;
pub const OUTCOME_NO_FILE: u32 = 2;

/// Type, count, remaining: what a list message has before its entries.
const LIST_HEADER: usize = 12;
/// Id, process, path length: what an entry has before its path.
const ENTRY_HEADER: usize = 20;

/// One message. `path` and `entries` borrow from the bytes decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Msg<'a> {
    Launch { scenario: u32, flags: u32, registry_id: u32 },
    NewClient { pid: u64, registry_id: u32 },
    NewChannels,
    TestEvent { code: u32 },
    TestCue { pid: u64, code: u32 },
    /// `desktop` asks `init` to start the program of a registry id.
    Start { registry_id: u32 },
    StartFailed { registry_id: u32, status: u32 },
    /// The program of `registry_id` is row `row` of the launcher registry.
    Entry { registry_id: u32, row: u32 },
    Ready,
    Request { action: u32, path: &'a [u8] },
    Reply { status: u32 },
    Ask { request_id: u64, pid: u64, registry_id: u32, action: u32, path: &'a [u8] },
    Answer { request_id: u64, allow: u32 },
    Cancel { request_id: u64 },
    Outcome { request_id: u64, outcome: u32 },
    ListGrants,
    /// `count` entries are in this message; `remaining` follow in later ones.
    GrantList { count: u32, remaining: u32, entries: &'a [u8] },
    ListWaiting,
    WaitingList { count: u32, remaining: u32, entries: &'a [u8] },
    RevokeGrant { grant_id: u64 },
    RevokeResult { status: u32 },
    CreateSurface,
    /// Comes with one handle, the surface. All fields 0 and no handle:
    /// there is no surface.
    Surface { width: u32, height: u32, stride: u32, format: u32, contrast: u32 },
    /// The rectangle that changed, and the program's own number for it.
    Present { x: u32, y: u32, width: u32, height: u32, seq: u32 },
    Key { key: u32, mods: u32, state: u32, flags: u32 },
    Theme { contrast: u32 },
    Leave,
    /// The program that was in front when the Workbench was put there; 0
    /// for none.
    Front { pid: u64 },
    Covered,
    EndProcess { pid: u64 },
    EndResult { pid: u64, status: u32 },
}

impl<'a> Msg<'a> {
    /// Writes the message at the start of `out` and gives its length; `None`
    /// when it does not fit `out` or 512 bytes, a path is too long, or a
    /// list's entries are not exactly what its count says.
    pub fn encode(&self, out: &mut [u8]) -> Option<usize> {
        let mut w = Writer { out, at: 0 };
        match *self {
            Msg::Launch { scenario, flags, registry_id } => {
                w.u32(T_LAUNCH)?;
                w.u32(scenario)?;
                w.u32(flags)?;
                w.u32(registry_id)?;
            }
            Msg::NewClient { pid, registry_id } => {
                w.u32(T_NEW_CLIENT)?;
                w.u64(pid)?;
                w.u32(registry_id)?;
            }
            Msg::NewChannels => w.u32(T_NEW_CHANNELS)?,
            Msg::TestEvent { code } => {
                w.u32(T_TEST_EVENT)?;
                w.u32(code)?;
            }
            Msg::TestCue { pid, code } => {
                w.u32(T_TEST_CUE)?;
                w.u64(pid)?;
                w.u32(code)?;
            }
            Msg::Start { registry_id } => {
                w.u32(T_START)?;
                w.u32(registry_id)?;
            }
            Msg::StartFailed { registry_id, status } => {
                w.u32(T_START_FAILED)?;
                w.u32(registry_id)?;
                w.u32(status)?;
            }
            Msg::Entry { registry_id, row } => {
                w.u32(T_ENTRY)?;
                w.u32(registry_id)?;
                w.u32(row)?;
            }
            Msg::Ready => w.u32(T_READY)?,
            Msg::Request { action, path } => {
                w.u32(T_REQUEST)?;
                w.u32(action)?;
                w.path(path)?;
            }
            Msg::Reply { status } => {
                w.u32(T_REPLY)?;
                w.u32(status)?;
            }
            Msg::Ask { request_id, pid, registry_id, action, path } => {
                w.u32(T_ASK)?;
                w.u64(request_id)?;
                w.u64(pid)?;
                w.u32(registry_id)?;
                w.u32(action)?;
                w.path(path)?;
            }
            Msg::Answer { request_id, allow } => {
                w.u32(T_ANSWER)?;
                w.u64(request_id)?;
                w.u32(allow)?;
            }
            Msg::Cancel { request_id } => {
                w.u32(T_CANCEL)?;
                w.u64(request_id)?;
            }
            Msg::Outcome { request_id, outcome } => {
                w.u32(T_RESULT)?;
                w.u64(request_id)?;
                w.u32(outcome)?;
            }
            Msg::ListGrants => w.u32(T_LIST_GRANTS)?,
            Msg::GrantList { count, remaining, entries } => w.list(T_GRANT_LIST, count, remaining, entries)?,
            Msg::ListWaiting => w.u32(T_LIST_WAITING)?,
            Msg::WaitingList { count, remaining, entries } => w.list(T_WAITING_LIST, count, remaining, entries)?,
            Msg::RevokeGrant { grant_id } => {
                w.u32(T_REVOKE_GRANT)?;
                w.u64(grant_id)?;
            }
            Msg::RevokeResult { status } => {
                w.u32(T_REVOKE_RESULT)?;
                w.u32(status)?;
            }
            Msg::CreateSurface => w.u32(T_CREATE_SURFACE)?,
            Msg::Surface { width, height, stride, format, contrast } => {
                w.u32(T_SURFACE)?;
                w.all(&[width, height, stride, format, contrast])?;
            }
            Msg::Present { x, y, width, height, seq } => {
                w.u32(T_PRESENT)?;
                w.all(&[x, y, width, height, seq])?;
            }
            Msg::Key { key, mods, state, flags } => {
                w.u32(T_KEY)?;
                w.all(&[key, mods, state, flags])?;
            }
            Msg::Theme { contrast } => {
                w.u32(T_THEME)?;
                w.u32(contrast)?;
            }
            Msg::Leave => w.u32(T_LEAVE)?,
            Msg::Front { pid } => {
                w.u32(T_FRONT)?;
                w.u64(pid)?;
            }
            Msg::Covered => w.u32(T_COVERED)?,
            Msg::EndProcess { pid } => {
                w.u32(T_END_PROCESS)?;
                w.u64(pid)?;
            }
            Msg::EndResult { pid, status } => {
                w.u32(T_END_RESULT)?;
                w.u64(pid)?;
                w.u32(status)?;
            }
        }
        Some(w.at)
    }

    /// Reads one message that is exactly `bytes`; `None` for anything else:
    /// an unknown type, a byte too few or too many, a path length above 255,
    /// a list whose entries are not what its count says.
    pub fn decode(bytes: &'a [u8]) -> Option<Msg<'a>> {
        if bytes.len() > MAX_MESSAGE {
            return None;
        }
        let mut r = Reader { bytes };
        let msg = match r.u32()? {
            T_LAUNCH => Msg::Launch { scenario: r.u32()?, flags: r.u32()?, registry_id: r.u32()? },
            T_NEW_CLIENT => Msg::NewClient { pid: r.u64()?, registry_id: r.u32()? },
            T_NEW_CHANNELS => Msg::NewChannels,
            T_TEST_EVENT => Msg::TestEvent { code: r.u32()? },
            T_TEST_CUE => Msg::TestCue { pid: r.u64()?, code: r.u32()? },
            T_START => Msg::Start { registry_id: r.u32()? },
            T_START_FAILED => Msg::StartFailed { registry_id: r.u32()?, status: r.u32()? },
            T_ENTRY => Msg::Entry { registry_id: r.u32()?, row: r.u32()? },
            T_READY => Msg::Ready,
            T_REQUEST => Msg::Request { action: r.u32()?, path: r.path()? },
            T_REPLY => Msg::Reply { status: r.u32()? },
            T_ASK => Msg::Ask {
                request_id: r.u64()?,
                pid: r.u64()?,
                registry_id: r.u32()?,
                action: r.u32()?,
                path: r.path()?,
            },
            T_ANSWER => Msg::Answer { request_id: r.u64()?, allow: r.u32()? },
            T_CANCEL => Msg::Cancel { request_id: r.u64()? },
            T_RESULT => Msg::Outcome { request_id: r.u64()?, outcome: r.u32()? },
            T_LIST_GRANTS => Msg::ListGrants,
            T_GRANT_LIST => {
                let (count, remaining, entries) = r.list()?;
                Msg::GrantList { count, remaining, entries }
            }
            T_LIST_WAITING => Msg::ListWaiting,
            T_WAITING_LIST => {
                let (count, remaining, entries) = r.list()?;
                Msg::WaitingList { count, remaining, entries }
            }
            T_REVOKE_GRANT => Msg::RevokeGrant { grant_id: r.u64()? },
            T_REVOKE_RESULT => Msg::RevokeResult { status: r.u32()? },
            T_CREATE_SURFACE => Msg::CreateSurface,
            T_SURFACE => Msg::Surface {
                width: r.u32()?,
                height: r.u32()?,
                stride: r.u32()?,
                format: r.u32()?,
                contrast: r.u32()?,
            },
            T_PRESENT => Msg::Present { x: r.u32()?, y: r.u32()?, width: r.u32()?, height: r.u32()?, seq: r.u32()? },
            T_KEY => Msg::Key { key: r.u32()?, mods: r.u32()?, state: r.u32()?, flags: r.u32()? },
            T_THEME => Msg::Theme { contrast: r.u32()? },
            T_LEAVE => Msg::Leave,
            T_FRONT => Msg::Front { pid: r.u64()? },
            T_COVERED => Msg::Covered,
            T_END_PROCESS => Msg::EndProcess { pid: r.u64()? },
            T_END_RESULT => Msg::EndResult { pid: r.u64()?, status: r.u32()? },
            _ => return None,
        };
        r.end()?;
        Some(msg)
    }
}

/// One entry of a grant list or a waiting list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ListEntry<'a> {
    pub id: u64,
    pub pid: u64,
    pub path: &'a [u8],
}

/// Walks the entries part of a list message.
pub fn entries(bytes: &[u8]) -> Entries<'_> {
    Entries { bytes }
}

/// The entries of a list, in order. The walk ends at the end of the bytes or
/// at the first entry that is cut short or has a path longer than 255.
pub struct Entries<'a> {
    bytes: &'a [u8],
}

impl<'a> Iterator for Entries<'a> {
    type Item = ListEntry<'a>;

    fn next(&mut self) -> Option<ListEntry<'a>> {
        let mut r = Reader { bytes: self.bytes };
        let entry = (|| Some(ListEntry { id: r.u64()?, pid: r.u64()?, path: r.path()? }))();
        self.bytes = if entry.is_some() { r.bytes } else { &[] };
        entry
    }
}

/// Whether `bytes` is exactly `count` whole entries.
fn whole_entries(bytes: &[u8], count: u32) -> Option<()> {
    let mut walk = entries(bytes);
    for _ in 0..count {
        walk.next()?;
    }
    if walk.bytes.is_empty() { Some(()) } else { None }
}

/// Builds a list message in place, entry by entry.
pub struct ListBuilder<'a> {
    out: &'a mut [u8],
    at: usize,
    count: u32,
}

impl<'a> ListBuilder<'a> {
    /// Starts a list of `kind` (`T_GRANT_LIST` or `T_WAITING_LIST`) in `out`,
    /// which must hold at least the 12 bytes before the entries.
    pub fn new(out: &'a mut [u8], kind: u32) -> Option<ListBuilder<'a>> {
        if kind != T_GRANT_LIST && kind != T_WAITING_LIST {
            return None;
        }
        let header = out.get_mut(..LIST_HEADER)?;
        header.fill(0);
        header[..4].copy_from_slice(&kind.to_le_bytes());
        Some(ListBuilder { out, at: LIST_HEADER, count: 0 })
    }

    /// Appends one entry. `false`, and nothing changes, when the path is
    /// longer than 255 or the message would pass the buffer or 512 bytes.
    pub fn push(&mut self, id: u64, pid: u64, path: &[u8]) -> bool {
        if path.len() > MAX_PATH {
            return false;
        }
        let end = self.at + ENTRY_HEADER + path.len();
        if end > MAX_MESSAGE {
            return false;
        }
        let Some(room) = self.out.get_mut(self.at..end) else {
            return false;
        };
        room[..8].copy_from_slice(&id.to_le_bytes());
        room[8..16].copy_from_slice(&pid.to_le_bytes());
        room[16..ENTRY_HEADER].copy_from_slice(&(path.len() as u32).to_le_bytes());
        room[ENTRY_HEADER..].copy_from_slice(path);
        self.at = end;
        self.count += 1;
        true
    }

    /// Writes the count and `remaining`, and gives the message's length.
    pub fn finish(self, remaining: u32) -> usize {
        self.out[4..8].copy_from_slice(&self.count.to_le_bytes());
        self.out[8..LIST_HEADER].copy_from_slice(&remaining.to_le_bytes());
        self.at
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

    fn path(&mut self) -> Option<&'a [u8]> {
        let len = self.u32()? as usize;
        if len > MAX_PATH {
            return None;
        }
        self.take(len)
    }

    /// Count, remaining, and all that follows, which must be `count` entries.
    fn list(&mut self) -> Option<(u32, u32, &'a [u8])> {
        let count = self.u32()?;
        let remaining = self.u32()?;
        let entries = self.take(self.bytes.len())?;
        whole_entries(entries, count)?;
        Some((count, remaining, entries))
    }

    fn end(&self) -> Option<()> {
        if self.bytes.is_empty() { Some(()) } else { None }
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
        if end > MAX_MESSAGE {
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

    /// Several `u32` fields, in order.
    fn all(&mut self, values: &[u32]) -> Option<()> {
        values.iter().try_for_each(|&value| self.u32(value))
    }

    fn path(&mut self, path: &[u8]) -> Option<()> {
        if path.len() > MAX_PATH {
            return None;
        }
        self.u32(path.len() as u32)?;
        self.put(path)
    }

    fn list(&mut self, kind: u32, count: u32, remaining: u32, entries: &[u8]) -> Option<()> {
        whole_entries(entries, count)?;
        self.u32(kind)?;
        self.u32(count)?;
        self.u32(remaining)?;
        self.put(entries)
    }
}
