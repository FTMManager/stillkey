//! The records `diag_read` returns (docs/10 section 8.4). Every record has a
//! fixed size and little-endian fields with no padding other than what is
//! named, so a reader needs no knowledge of the kernel's own structures.

use core::fmt;

/// `kind` of `diag_read`.
pub const KIND_PROCESSES: u64 = 1;
pub const KIND_TOTALS: u64 = 2;
pub const KIND_CRASHES: u64 = 3;
pub const KIND_CRASH_REGISTERS: u64 = 4;
pub const KIND_GRANTS: u64 = 5;
pub const KIND_AUDIT_MAIN: u64 = 6;
pub const KIND_AUDIT_DENIED: u64 = 7;
pub const KIND_HANDLE_COUNTS: u64 = 8;
/// The screen (docs/12 section 8.9): one record, or none without a
/// framebuffer object.
pub const KIND_SCREEN: u64 = 9;

/// `ScreenRecord::format`: four bytes a pixel, red first or blue first.
pub const SCREEN_RGBX: u32 = 1;
pub const SCREEN_BGRX: u32 = 2;

/// `GrantRecord::state`.
pub const GRANT_ACTIVE: u32 = 1;
pub const GRANT_REVOKED: u32 = 2;
pub const GRANT_RELEASED: u32 = 3;

/// `ProcessRecord::state`.
/// `ProcessRecord::class`: the class of the program's BOOTFS.IMG entry.
pub const CLASS_APP: u32 = 1;
pub const CLASS_SYSTEM: u32 = 2;

pub const STATE_ALIVE: u32 = 1;
pub const STATE_EXITED: u32 = 2;
pub const STATE_CRASHED: u32 = 3;
pub const STATE_ENDED: u32 = 4;

/// `ProcessRecord::wait_reason`.
pub const WAIT_NONE: u32 = 0;
pub const WAIT_SLEEP: u32 = 1;
pub const WAIT_CHANNEL: u32 = 2;
pub const WAIT_PROCESS: u32 = 3;
pub const WAIT_CONSOLE: u32 = 4;
/// In `input_read`, for a key.
pub const WAIT_INPUT: u32 = 5;
/// In `link_read`, for a byte of the model link.
pub const WAIT_LINK: u32 = 6;

/// `CrashRecord::flags`, bit 0: the kernel kept the registers of the crash.
pub const CRASH_HAS_REGISTERS: u32 = 1;
/// `CrashRecord::image_offset` when the fault was outside the image.
pub const NO_IMAGE_OFFSET: u64 = u64::MAX;

/// Kind 4: eighteen values of eight bytes: `rax`, `rbx`, `rcx`, `rdx`,
/// `rsi`, `rdi`, `rbp`, `r8` to `r15`, `rip`, `rsp`, `rflags`.
pub const REGISTERS_SIZE: usize = 144;

struct Writer<const N: usize> {
    bytes: [u8; N],
    at: usize,
}

impl<const N: usize> Writer<N> {
    const fn new() -> Self {
        Writer { bytes: [0; N], at: 0 }
    }
    fn put(&mut self, field: &[u8]) {
        self.bytes[self.at..self.at + field.len()].copy_from_slice(field);
        self.at += field.len();
    }
    fn u64(&mut self, value: u64) {
        self.put(&value.to_le_bytes());
    }
    fn u32(&mut self, value: u32) {
        self.put(&value.to_le_bytes());
    }
    fn done(self) -> [u8; N] {
        assert!(self.at == N, "a record is not full");
        self.bytes
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
}

impl Reader<'_> {
    fn take<const K: usize>(&mut self) -> [u8; K] {
        let (field, rest) = self.bytes.split_at(K);
        self.bytes = rest;
        let mut out = [0; K];
        out.copy_from_slice(field);
        out
    }
    fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.take())
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take())
    }
}

/// The text of a name field: the bytes before the first zero.
pub fn name_of(name: &[u8; 16]) -> &str {
    let len = name.iter().position(|&b| b == 0).unwrap_or(name.len());
    core::str::from_utf8(&name[..len]).unwrap_or("?")
}

/// Kind 1: one process, running or ended.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ProcessRecord {
    pub pid: u64,
    pub parent: u64,
    pub start_ms: u64,
    pub cpu_ticks: u64,
    pub image_pages: u32,
    pub heap_pages: u32,
    pub stack_pages: u32,
    pub table_pages: u32,
    pub shared_pages: u32,
    pub state: u32,
    pub wait_reason: u32,
    pub class: u32,
    pub threads: u32,
    pub exit_code: u32,
    pub handles: u32,
    /// Kernel memory charged to the process (D-K-22), in KiB, rounded up.
    pub kernel_kib: u32,
    pub name: [u8; 16],
}

impl ProcessRecord {
    pub const SIZE: usize = 96;

    pub fn encode(&self) -> [u8; Self::SIZE] {
        let mut w = Writer::new();
        for value in [self.pid, self.parent, self.start_ms, self.cpu_ticks] {
            w.u64(value);
        }
        for value in [
            self.image_pages,
            self.heap_pages,
            self.stack_pages,
            self.table_pages,
            self.shared_pages,
            self.state,
            self.wait_reason,
            self.class,
            self.threads,
            self.exit_code,
            self.handles,
            self.kernel_kib,
        ] {
            w.u32(value);
        }
        w.put(&self.name);
        w.done()
    }

    pub fn decode(bytes: &[u8]) -> Option<ProcessRecord> {
        let mut r = Reader { bytes: bytes.get(..Self::SIZE)? };
        let (pid, parent, start_ms, cpu_ticks) = (r.u64(), r.u64(), r.u64(), r.u64());
        let (image_pages, heap_pages, stack_pages, table_pages, shared_pages) =
            (r.u32(), r.u32(), r.u32(), r.u32(), r.u32());
        let (state, wait_reason, class, threads, exit_code, handles, kernel_kib) =
            (r.u32(), r.u32(), r.u32(), r.u32(), r.u32(), r.u32(), r.u32());
        Some(ProcessRecord {
            pid,
            parent,
            start_ms,
            cpu_ticks,
            image_pages,
            heap_pages,
            stack_pages,
            table_pages,
            shared_pages,
            state,
            wait_reason,
            class,
            threads,
            exit_code,
            handles,
            kernel_kib,
            name: r.take(),
        })
    }
}

/// The text of a zero-padded field: the bytes before the first zero.
pub fn text_of(field: &[u8]) -> &[u8] {
    let len = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    &field[..len]
}

/// Kind 5: one grant, Active or ended (docs/11 section 8.9; docs/12 section 8.9;
/// docs/13 section 8.9).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GrantRecord {
    pub id: u64,
    /// 0 while the grant has no grantee.
    pub grantee_pid: u64,
    pub creator_pid: u64,
    pub created_ms: u64,
    /// When it was revoked, or released without a revocation; 0 while Active.
    pub ended_ms: u64,
    /// When it was revoked; 0 if it never was. A release keeps it
    /// (docs/12 section 8.9).
    pub revoked_ms: u64,
    pub state: u32,
    pub rights: u32,
    pub actor: u32,
    /// Live handles that refer to it; the control handle does not count.
    pub handles: u32,
    /// Messages the grantee sent through a grant over a channel end; 0 for
    /// a file's grant.
    pub uses: u64,
    /// The action code of `crate::action`.
    pub action: u32,
    /// The image entry of the file, or of the app a delegation names.
    pub target: u32,
    /// The action word, a space and the path or `app:` and the app's
    /// process name, zero-padded.
    pub label: [u8; 112],
}

impl GrantRecord {
    pub const SIZE: usize = 192;

    pub fn encode(&self) -> [u8; Self::SIZE] {
        let mut w = Writer::new();
        let times = [self.created_ms, self.ended_ms, self.revoked_ms];
        for value in [self.id, self.grantee_pid, self.creator_pid].into_iter().chain(times) {
            w.u64(value);
        }
        for value in [self.state, self.rights, self.actor, self.handles] {
            w.u32(value);
        }
        w.u64(self.uses);
        w.u32(self.action);
        w.u32(self.target);
        w.put(&self.label);
        w.done()
    }

    pub fn decode(bytes: &[u8]) -> Option<GrantRecord> {
        let mut r = Reader { bytes: bytes.get(..Self::SIZE)? };
        Some(GrantRecord {
            id: r.u64(),
            grantee_pid: r.u64(),
            creator_pid: r.u64(),
            created_ms: r.u64(),
            ended_ms: r.u64(),
            revoked_ms: r.u64(),
            state: r.u32(),
            rights: r.u32(),
            actor: r.u32(),
            handles: r.u32(),
            uses: r.u64(),
            action: r.u32(),
            target: r.u32(),
            label: r.take(),
        })
    }
}

/// Kinds 6 and 7: one entry of the audit log (docs/04 section 8).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuditRecord {
    pub seq: u64,
    pub time_ms: u64,
    pub pid: u64,
    /// 0: the entry concerns no grant.
    pub grant: u64,
    /// The time of the last refusal added to a `denied` entry; else `time_ms`.
    pub last_ms: u64,
    pub kind: u32,
    pub actor: u32,
    pub reason: u32,
    /// 1, or how many refusals a `denied` entry stands for.
    pub count: u32,
    pub name: [u8; 16],
    pub label_len: u32,
    /// The label as stored: not yet escaped. Empty: the entry names no file.
    pub label: [u8; 136],
}

impl AuditRecord {
    pub const SIZE: usize = 216;

    pub fn label(&self) -> &[u8] {
        &self.label[..(self.label_len as usize).min(self.label.len())]
    }

    pub fn encode(&self) -> [u8; Self::SIZE] {
        let mut w = Writer::new();
        for value in [self.seq, self.time_ms, self.pid, self.grant, self.last_ms] {
            w.u64(value);
        }
        for value in [self.kind, self.actor, self.reason, self.count] {
            w.u32(value);
        }
        w.put(&self.name);
        w.u32(self.label_len);
        w.u32(0);
        w.put(&self.label);
        w.done()
    }

    pub fn decode(bytes: &[u8]) -> Option<AuditRecord> {
        let mut r = Reader { bytes: bytes.get(..Self::SIZE)? };
        let (seq, time_ms, pid, grant, last_ms) = (r.u64(), r.u64(), r.u64(), r.u64(), r.u64());
        let (kind, actor, reason, count) = (r.u32(), r.u32(), r.u32(), r.u32());
        let name = r.take();
        let (label_len, _pad) = (r.u32(), r.u32());
        let label: [u8; 136] = r.take();
        if label_len as usize > label.len() {
            return None;
        }
        Some(AuditRecord { seq, time_ms, pid, grant, last_ms, kind, actor, reason, count, name, label_len, label })
    }
}

/// `AuditRecord::kind`. `diag_note` takes the first two.
pub const AUDIT_ASKED: u32 = 1;
pub const AUDIT_DENIED: u32 = 2;
pub const AUDIT_GRANTED: u32 = 3;
pub const AUDIT_REVOKED: u32 = 4;
pub const AUDIT_RELEASED: u32 = 5;
pub const AUDIT_CRASHED: u32 = 6;
pub const AUDIT_ENDED: u32 = 7;

/// The word of a kind in an `AUDIT` line.
pub const fn audit_kind_name(kind: u32) -> Option<&'static str> {
    Some(match kind {
        AUDIT_ASKED => "asked",
        AUDIT_DENIED => "denied",
        AUDIT_GRANTED => "granted",
        AUDIT_REVOKED => "revoked",
        AUDIT_RELEASED => "released",
        AUDIT_CRASHED => "crashed",
        AUDIT_ENDED => "ended",
        _ => return None,
    })
}

/// Text that came from a program, as it stands between the quotes of a
/// line: every byte outside 0x20 to 0x7E, the backslash and the double
/// quote as `\xNN` (docs/04 section 8).
pub struct Escaped<'a>(pub &'a [u8]);

impl fmt::Display for Escaped<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for &byte in self.0 {
            if (0x20..=0x7E).contains(&byte) && byte != b'\\' && byte != b'"' {
                f.write_str(core::str::from_utf8(&[byte]).unwrap_or("?"))?;
            } else {
                write!(f, "\\x{byte:02X}")?;
            }
        }
        Ok(())
    }
}

/// The fields of an entry as its `AUDIT` line has them, after that word:
/// `seq= t= kind= pid= name= grant= object="" actor= [reason=]`. The kernel
/// writes the line with it, and so does whoever shows the log to a person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuditFields(pub AuditRecord);

impl fmt::Display for AuditFields {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let entry = &self.0;
        let kind = audit_kind_name(entry.kind).unwrap_or("?");
        write!(f, "seq={} t={} kind={} pid={} name=", entry.seq, entry.time_ms, kind, entry.pid)?;
        match name_of(&entry.name) {
            "" => f.write_str("-")?,
            name => f.write_str(name)?,
        }
        match entry.grant {
            0 => f.write_str(" grant=-")?,
            id => write!(f, " grant={id}")?,
        }
        match entry.label() {
            [] => f.write_str(" object=\"-\"")?,
            label => write!(f, " object=\"{}\"", Escaped(label))?,
        }
        write!(f, " actor={}", crate::actor::name(entry.actor).unwrap_or("?"))?;
        match crate::reason::name(entry.reason) {
            Some("") => Ok(()),
            why => write!(f, " reason={}", why.unwrap_or("?")),
        }
    }
}

/// Kind 8: how many handles of each object type a process holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HandleCounts {
    pub pid: u64,
    /// Index `t - 1` for object type `t` of `crate::object`; the rest zero.
    pub counts: [u16; 12],
}

impl HandleCounts {
    pub const SIZE: usize = 32;

    /// The count for one object type; 0 for a type that does not exist.
    pub fn of(&self, object_type: u32) -> u16 {
        match object_type {
            1..=12 => self.counts[object_type as usize - 1],
            _ => 0,
        }
    }

    pub fn total(&self) -> u32 {
        self.counts.iter().map(|&count| count as u32).sum()
    }

    pub fn encode(&self) -> [u8; Self::SIZE] {
        let mut w = Writer::new();
        w.u64(self.pid);
        for count in self.counts {
            w.put(&count.to_le_bytes());
        }
        w.done()
    }

    pub fn decode(bytes: &[u8]) -> Option<HandleCounts> {
        let mut r = Reader { bytes: bytes.get(..Self::SIZE)? };
        let pid = r.u64();
        let mut counts = [0; 12];
        for count in &mut counts {
            *count = u16::from_le_bytes(r.take());
        }
        Some(HandleCounts { pid, counts })
    }
}

/// Kind 9: the mode of the framebuffer object.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScreenRecord {
    pub width: u32,
    pub height: u32,
    /// Bytes from one row to the next.
    pub stride: u32,
    /// `SCREEN_RGBX` or `SCREEN_BGRX`.
    pub format: u32,
    /// Bytes of the buffer: what a mapping of the object covers.
    pub size: u64,
}

impl ScreenRecord {
    pub const SIZE: usize = 24;

    pub fn encode(&self) -> [u8; Self::SIZE] {
        let mut w = Writer::new();
        w.u32(self.width);
        w.u32(self.height);
        w.u32(self.stride);
        w.u32(self.format);
        w.u64(self.size);
        w.done()
    }

    pub fn decode(bytes: &[u8]) -> Option<ScreenRecord> {
        let mut r = Reader { bytes: bytes.get(..Self::SIZE)? };
        Some(ScreenRecord { width: r.u32(), height: r.u32(), stride: r.u32(), format: r.u32(), size: r.u64() })
    }
}

/// What `file_stat` writes: the size, the place of the file's entry in the
/// image (its registry id), and the path as a person sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStat {
    pub size: u64,
    pub path_len: u32,
    pub entry: u32,
    /// `/` and the path in the image.
    pub path: [u8; 64],
}

impl FileStat {
    pub const SIZE: usize = 80;

    /// `None` when `/` and `image_path` do not fit the field.
    pub fn new(size: u64, entry: u32, image_path: &[u8]) -> Option<FileStat> {
        let mut path = [0; 64];
        if image_path.len() + 1 > path.len() {
            return None;
        }
        path[0] = b'/';
        path[1..=image_path.len()].copy_from_slice(image_path);
        Some(FileStat { size, path_len: image_path.len() as u32 + 1, entry, path })
    }

    pub fn path(&self) -> &[u8] {
        &self.path[..(self.path_len as usize).min(self.path.len())]
    }

    pub fn encode(&self) -> [u8; Self::SIZE] {
        let mut w = Writer::new();
        w.u64(self.size);
        w.u32(self.path_len);
        w.u32(self.entry);
        w.put(&self.path);
        w.done()
    }

    pub fn decode(bytes: &[u8]) -> Option<FileStat> {
        let mut r = Reader { bytes: bytes.get(..Self::SIZE)? };
        let size = r.u64();
        let (path_len, entry) = (r.u32(), r.u32());
        let path: [u8; 64] = r.take();
        if path_len as usize > path.len() {
            return None;
        }
        Some(FileStat { size, path_len, entry, path })
    }
}

/// What `permd` hands `diag_note`: the subject and what was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuditNote {
    pub pid: u64,
    pub action: u32,
    pub actor: u32,
    pub reason: u32,
    pub path_len: u32,
    pub path: [u8; 128],
}

impl AuditNote {
    pub const SIZE: usize = 152;

    /// A note for `path`, cut to the 128 bytes a label keeps.
    pub fn new(pid: u64, action: u32, actor: u32, reason: u32, path: &[u8]) -> Option<AuditNote> {
        let kept = &path[..path.len().min(crate::AUDIT_PATH_MAX)];
        let mut field = [0; 128];
        field[..kept.len()].copy_from_slice(kept);
        Some(AuditNote { pid, action, actor, reason, path_len: kept.len() as u32, path: field })
    }

    pub fn path(&self) -> &[u8] {
        &self.path[..(self.path_len as usize).min(self.path.len())]
    }

    pub fn encode(&self) -> [u8; Self::SIZE] {
        let mut w = Writer::new();
        w.u64(self.pid);
        for value in [self.action, self.actor, self.reason, self.path_len] {
            w.u32(value);
        }
        w.put(&self.path);
        w.done()
    }

    pub fn decode(bytes: &[u8]) -> Option<AuditNote> {
        let mut r = Reader { bytes: bytes.get(..Self::SIZE)? };
        let pid = r.u64();
        let (action, actor, reason, path_len) = (r.u32(), r.u32(), r.u32(), r.u32());
        let path: [u8; 128] = r.take();
        if path_len as usize > path.len() {
            return None;
        }
        Some(AuditNote { pid, action, actor, reason, path_len, path })
    }
}

/// Kind 2: the whole system.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    /// Rises by one whenever a process starts or ends or a crash is recorded.
    pub change: u64,
    pub uptime_ms: u64,
    pub total_pages: u64,
    pub free_pages: u64,
    /// Frames held by the kernel heap and by page tables of the kernel half.
    pub kernel_pages: u64,
    /// Processes that are alive.
    pub processes: u32,
    /// Crash records kept.
    pub crashes: u32,
}

impl Totals {
    pub const SIZE: usize = 48;

    pub fn encode(&self) -> [u8; Self::SIZE] {
        let mut w = Writer::new();
        for value in [self.change, self.uptime_ms, self.total_pages, self.free_pages, self.kernel_pages] {
            w.u64(value);
        }
        w.u32(self.processes);
        w.u32(self.crashes);
        w.done()
    }

    pub fn decode(bytes: &[u8]) -> Option<Totals> {
        let mut r = Reader { bytes: bytes.get(..Self::SIZE)? };
        Some(Totals {
            change: r.u64(),
            uptime_ms: r.u64(),
            total_pages: r.u64(),
            free_pages: r.u64(),
            kernel_pages: r.u64(),
            processes: r.u32(),
            crashes: r.u32(),
        })
    }
}

/// Kind 3: one crash, without registers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrashRecord {
    pub seq: u64,
    pub time_ms: u64,
    pub pid: u64,
    pub rip: u64,
    pub addr: u64,
    /// `rip` less the lowest image address, or [`NO_IMAGE_OFFSET`].
    pub image_offset: u64,
    pub error: u64,
    pub vector: u32,
    pub flags: u32,
    /// The first bytes of the SHA-256 of the program file.
    pub digest: [u8; 8],
    pub name: [u8; 16],
}

impl CrashRecord {
    pub const SIZE: usize = 88;

    pub fn encode(&self) -> [u8; Self::SIZE] {
        let mut w = Writer::new();
        for value in [self.seq, self.time_ms, self.pid, self.rip, self.addr, self.image_offset, self.error] {
            w.u64(value);
        }
        w.u32(self.vector);
        w.u32(self.flags);
        w.put(&self.digest);
        w.put(&self.name);
        w.done()
    }

    pub fn decode(bytes: &[u8]) -> Option<CrashRecord> {
        let mut r = Reader { bytes: bytes.get(..Self::SIZE)? };
        Some(CrashRecord {
            seq: r.u64(),
            time_ms: r.u64(),
            pid: r.u64(),
            rip: r.u64(),
            addr: r.u64(),
            image_offset: r.u64(),
            error: r.u64(),
            vector: r.u32(),
            flags: r.u32(),
            digest: r.take(),
            name: r.take(),
        })
    }
}
