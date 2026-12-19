//! The system-call interface shared by the kernel and by ring-3 programs
//! (docs/03 section 5.5, docs/10 section 4). Numbers only: no code runs here.
//!
//! A call is `int 0x80` with the number in `RAX` and arguments in `RDI`,
//! `RSI`, `RDX`, `R10`, `R8`, `R9`. The result is in `RAX`: zero or a
//! positive value, or the negated [`Status`] code. A second result, where a
//! call has one, is in `RDX`.

#![no_std]
#![forbid(unsafe_code)]

/// The interface of stage 4b: calls 0 to 30 (docs/13 section 4).
pub const ABI_VERSION: u64 = 5;

pub const SYS_ABI_VERSION: u64 = 0;
pub const SYS_DEBUG_WRITE: u64 = 1;
pub const SYS_EXIT: u64 = 2;
pub const SYS_YIELD: u64 = 3;
pub const SYS_SLEEP: u64 = 4;
pub const SYS_CLOCK: u64 = 5;
pub const SYS_MEM_ALLOC: u64 = 6;
pub const SYS_MEM_FREE: u64 = 7;
pub const SYS_HANDLE_CLOSE: u64 = 8;
pub const SYS_DIAG_READ: u64 = 9;
pub const SYS_HANDLE_DUPLICATE: u64 = 10;
pub const SYS_CHANNEL_CREATE: u64 = 11;
pub const SYS_CHANNEL_WRITE: u64 = 12;
pub const SYS_CHANNEL_READ: u64 = 13;
pub const SYS_WAIT: u64 = 14;
pub const SYS_DIR_OPEN: u64 = 15;
pub const SYS_FILE_READ: u64 = 16;
pub const SYS_FILE_STAT: u64 = 17;
pub const SYS_GRANT_CREATE: u64 = 18;
pub const SYS_GRANT_REVOKE: u64 = 19;
pub const SYS_PROCESS_SPAWN: u64 = 20;
pub const SYS_PROCESS_KILL: u64 = 21;
pub const SYS_DIAG_NOTE: u64 = 22;
pub const SYS_MEMORY_CREATE: u64 = 23;
pub const SYS_MEMORY_MAP: u64 = 24;
pub const SYS_INPUT_READ: u64 = 25;
pub const SYS_WAIT_MANY: u64 = 26;
pub const SYS_CONSOLE_READ: u64 = 27;
pub const SYS_MEMORY_UNMAP: u64 = 28;
pub const SYS_LINK_READ: u64 = 29;
pub const SYS_LINK_WRITE: u64 = 30;

/// Status codes (docs/04 section 3). A failing call returns `-(code)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Status {
    Ok = 0,
    BadHandle = 1,
    WrongType = 2,
    AccessDenied = 3,
    Revoked = 4,
    NotFound = 5,
    InvalidArgs = 6,
    NoMemory = 7,
    PeerClosed = 8,
    TimedOut = 9,
}

impl Status {
    pub const ALL: [Status; 10] = [
        Status::Ok,
        Status::BadHandle,
        Status::WrongType,
        Status::AccessDenied,
        Status::Revoked,
        Status::NotFound,
        Status::InvalidArgs,
        Status::NoMemory,
        Status::PeerClosed,
        Status::TimedOut,
    ];

    /// The name tests and programs print.
    pub const fn name(self) -> &'static str {
        match self {
            Status::Ok => "OK",
            Status::BadHandle => "BAD_HANDLE",
            Status::WrongType => "WRONG_TYPE",
            Status::AccessDenied => "ACCESS_DENIED",
            Status::Revoked => "REVOKED",
            Status::NotFound => "NOT_FOUND",
            Status::InvalidArgs => "INVALID_ARGS",
            Status::NoMemory => "NO_MEMORY",
            Status::PeerClosed => "PEER_CLOSED",
            Status::TimedOut => "TIMED_OUT",
        }
    }

    /// The status a code in a message stands for.
    pub const fn of_code(code: u32) -> Option<Status> {
        if (code as usize) < Status::ALL.len() { Some(Status::ALL[code as usize]) } else { None }
    }

    /// The value a failing call leaves in `RAX`.
    pub const fn as_return(self) -> u64 {
        (-(self as i64)) as u64
    }

    /// The status a returned `RAX` stands for: `Ok` for zero and for every
    /// positive value, `None` for a negative value that is no status code.
    pub const fn of_return(rax: u64) -> Option<Status> {
        let value = rax as i64;
        if value >= 0 {
            return Some(Status::Ok);
        }
        let mut i = 1;
        while i < Status::ALL.len() {
            if value == -(Status::ALL[i] as i64) {
                return Some(Status::ALL[i]);
            }
            i += 1;
        }
        None
    }
}

pub mod assist;
pub mod diag;
pub mod keys;
pub mod launcher;
pub mod link;
pub mod msg;
pub mod path;

/// Rights on a handle (docs/04 section 3).
pub mod rights {
    pub const READ: u32 = 1 << 0;
    pub const WRITE: u32 = 1 << 1;
    pub const MAP: u32 = 1 << 2;
    pub const LOOKUP: u32 = 1 << 3;
    pub const GRANT: u32 = 1 << 4;
    pub const EXECUTE: u32 = 1 << 5;
    pub const DUPLICATE: u32 = 1 << 6;
    pub const TRANSFER: u32 = 1 << 7;
    pub const INSPECT: u32 = 1 << 8;
    pub const INSPECT_REGISTERS: u32 = 1 << 9;
    pub const REVOKE: u32 = 1 << 10;
    pub const KILL: u32 = 1 << 11;
}

/// A program's bootstrap handle: slot 0, generation 1 (D-K-25).
pub const FIRST_HANDLE: u32 = 0x1000;

/// The value of the handle in `slot` with `generation` (docs/11 section 8.1):
/// the slot in bits 0-11, the generation, never 0, in bits 12-31.
pub const fn handle_value(slot: u32, generation: u32) -> Option<u32> {
    if slot >= 1 << 12 || generation == 0 || generation >= 1 << 20 {
        return None;
    }
    Some(generation << 12 | slot)
}

pub const fn handle_slot(value: u32) -> u32 {
    value & 0xFFF
}

pub const fn handle_generation(value: u32) -> u32 {
    value >> 12
}

/// Object types, in the order of the table in docs/11 section 8.1. A
/// `diag::HandleCounts` holds its count for type `t` at index `t - 1`.
pub mod object {
    pub const CHANNEL: u32 = 1;
    pub const DIR: u32 = 2;
    pub const FILE: u32 = 3;
    pub const GRANT: u32 = 4;
    pub const GRANT_CONTROL: u32 = 5;
    pub const PROCESS: u32 = 6;
    pub const DIAG: u32 = 7;
    pub const CONSOLE: u32 = 8;
    pub const MEMORY: u32 = 9;
    pub const INPUT: u32 = 10;
    pub const LINK: u32 = 11;
}

/// What `wait` and `wait_many` report (docs/11 section 8.4).
pub mod signals {
    pub const READABLE: u32 = 1;
    pub const PEER_CLOSED: u32 = 2;
    pub const EXITED: u32 = 4;
}

/// Deadlines are nanoseconds on the scale of `clock()`.
pub const DEADLINE_NOW: u64 = 0;
pub const DEADLINE_NEVER: u64 = u64::MAX;

pub const MESSAGE_MAX_BYTES: u64 = 65_536;
pub const MESSAGE_MAX_HANDLES: u64 = 16;
pub const QUEUE_MAX_MESSAGES: u64 = 64;
pub const QUEUE_MAX_BYTES: u64 = 262_144;
pub const FILE_READ_MAX: u64 = 65_536;
pub const WAIT_MANY_MAX: u64 = 32;
/// Slots in one page of a handle table.
pub const HANDLE_PAGE_SLOTS: u32 = 256;

/// What kernel memory costs a process, in bytes against its limit (D-K-22).
pub const CHARGE_TABLE_PAGE: u64 = 4096;
pub const CHARGE_CHANNEL: u64 = 512;
pub const CHARGE_GRANT: u64 = 256;
pub const CHARGE_MESSAGE_BASE: u64 = 64;
pub const CHARGE_MESSAGE_HANDLE: u64 = 24;

/// A `Memory` object costs its maker this for the object and this for
/// each page: the page, and its place in the list of frames (docs/12
/// section 4).
pub const CHARGE_MEMORY: u64 = 256;
pub const CHARGE_MEMORY_PAGE: u64 = 4096 + 8;

/// What a `Memory` object of `pages` pages costs its maker.
pub const fn memory_charge(pages: u64) -> u64 {
    CHARGE_MEMORY + CHARGE_MEMORY_PAGE * pages
}

/// What a queued message of `len` bytes with `handles` handles costs its sender.
pub const fn message_charge(len: u64, handles: u64) -> u64 {
    CHARGE_MESSAGE_BASE + len + CHARGE_MESSAGE_HANDLE * handles
}

pub const AUDIT_MAIN_ENTRIES: usize = 256;
pub const AUDIT_DENIED_ENTRIES: usize = 64;
/// New `denied` entries one process can cause in a second (D-S-6).
pub const DENIED_PER_SECOND: u32 = 8;
/// Bytes of a path kept in an audit label.
pub const AUDIT_PATH_MAX: usize = 128;
/// Requests `permd` takes from one app in a second (D-S-7).
pub const REQUESTS_PER_SECOND: u32 = 8;
/// Grant records the kernel keeps (D-K-28).
pub const GRANT_RECORDS: usize = 256;
pub const PERMD_RESTARTS_MAX: u32 = 5;
/// How often `init` starts `modeld` again in one boot (D-A-10).
pub const MODELD_RESTARTS_MAX: u32 = 5;

pub const CONSOLE_RING: usize = 256;
pub const SHELL_LINE_MAX: usize = 64;
/// The 8259 master mask with the timer and COM1 open; COM1 is IRQ 4.
pub const PIC_MASTER_MASK: u8 = pic_master_mask(false, false);
pub const CONSOLE_IRQ: u8 = 4;
pub const CONSOLE_VECTOR: u8 = 0x24;

/// The keyboard (docs/12 section 4): its ring of scan-code bytes, its line
/// of the 8259, and the master mask when the controller answered and that
/// line is open too.
pub const INPUT_RING: usize = 256;
pub const INPUT_IRQ: u8 = 1;
pub const INPUT_VECTOR: u8 = 0x21;
pub const PIC_MASTER_MASK_KEYBOARD: u8 = pic_master_mask(true, false);

/// The model link (docs/13 section 4): the second serial port, its line
/// of the 8259, its vector, its ring of received bytes, and the most one
/// `link_write` sends.
pub const LINK_PORT: u16 = 0x2F8;
pub const LINK_IRQ: u8 = 3;
pub const LINK_VECTOR: u8 = 0x23;
pub const LINK_RING: usize = 4096;
pub const LINK_WRITE_MAX: u64 = 256;

/// The 8259 master mask: the timer and the console are open, and the
/// line of each device that answered.
pub const fn pic_master_mask(keyboard: bool, link: bool) -> u8 {
    let mut mask = !(1u8 | 1 << CONSOLE_IRQ);
    if keyboard {
        mask &= !(1 << INPUT_IRQ);
    }
    if link {
        mask &= !(1 << LINK_IRQ);
    }
    mask
}

/// Who decided or caused an audit entry (docs/04 section 8).
pub mod actor {
    pub const PROMPT: u32 = 1;
    pub const SHELL: u32 = 2;
    pub const WORKBENCH: u32 = 3;
    pub const INIT: u32 = 4;
    pub const PERMD: u32 = 5;
    pub const KERNEL: u32 = 6;
    /// Hands-off: the person's `F10` (docs/13 section 8.6).
    pub const DESKTOP: u32 = 7;
    /// An app ended through an End delegation.
    pub const ASSISTANT: u32 = 8;
    pub const POLICY_M3: u32 = 16;
    pub const POLICY_M3_DUP: u32 = 17;
    pub const POLICY_M3_PROBER: u32 = 18;
    pub const POLICY_M3_BROKERKILL: u32 = 19;

    pub const fn name(code: u32) -> Option<&'static str> {
        Some(match code {
            PROMPT => "prompt",
            SHELL => "shell",
            WORKBENCH => "workbench",
            INIT => "init",
            PERMD => "permd",
            KERNEL => "kernel",
            DESKTOP => "desktop",
            ASSISTANT => "assistant",
            POLICY_M3 => "policy:m3",
            POLICY_M3_DUP => "policy:m3-dup",
            POLICY_M3_PROBER => "policy:m3-prober",
            POLICY_M3_BROKERKILL => "policy:m3-brokerkill",
            _ => return None,
        })
    }

    pub const fn is_policy(code: u32) -> bool {
        code >= POLICY_M3 && code <= POLICY_M3_BROKERKILL
    }

    /// In whose name `process_kill` ends a process (docs/13 section 8.2).
    pub const fn ends(code: u32) -> bool {
        matches!(code, INIT | SHELL | WORKBENCH | ASSISTANT)
    }

    /// In whose name `grant_revoke` revokes a grant.
    pub const fn revokes(code: u32) -> bool {
        matches!(code, PROMPT | SHELL | WORKBENCH | DESKTOP) || is_policy(code)
    }

    /// The reason the entry of a revocation in this name carries: the
    /// desktop revokes for the person's hands-off, and nobody else says why.
    pub const fn revoke_reason(code: u32) -> u32 {
        if code == DESKTOP { super::reason::HANDS_OFF } else { super::reason::NONE }
    }
}

/// What a request or a grant is for.
pub mod action {
    pub const READ: u32 = 1;
    /// The four things a delegation over an app allows (docs/13 section 4).
    pub const START: u32 = 2;
    pub const SEE: u32 = 3;
    pub const TYPE: u32 = 4;
    pub const END: u32 = 5;

    pub const fn name(code: u32) -> Option<&'static str> {
        match code {
            READ => Some("read"),
            START => Some("start"),
            SEE => Some("see"),
            TYPE => Some("type"),
            END => Some("end"),
            _ => None,
        }
    }

    /// The code of an action word, written exactly as `name` gives it.
    pub fn of_name(word: &[u8]) -> Option<u32> {
        (READ..=END).find(|&code| name(code).is_some_and(|name| name.as_bytes() == word))
    }

    /// Whether the target of the action is an app: `read` is over a file.
    pub const fn over_app(code: u32) -> bool {
        code >= START && code <= END
    }

    /// The fifth argument of `grant_create` for a channel end (docs/13
    /// section 8.2): the action in bits 0 to 7, and in bits 32 to 63 the
    /// image entry of the program it is over.
    pub const fn what(code: u32, entry: u32) -> u64 {
        (code & 0xFF) as u64 | (entry as u64) << 32
    }

    /// The action and the entry of a `what`: `None` unless the action is one
    /// over an app and the bits between the two are clear.
    pub const fn of_what(what: u64) -> Option<(u32, u32)> {
        let code = (what & 0xFF) as u32;
        if what & 0xFFFF_FF00 != 0 || !over_app(code) {
            return None;
        }
        Some((code, (what >> 32) as u32))
    }
}

/// Why, where the actor alone does not explain an audit entry.
pub mod reason {
    pub const NONE: u32 = 0;
    pub const BROKER_EXIT: u32 = 1;
    pub const REQUESTER_EXIT: u32 = 2;
    pub const BUSY: u32 = 3;
    pub const BAD_PATH: u32 = 4;
    pub const NO_FILE: u32 = 5;
    pub const CONTROL_CLOSED: u32 = 6;
    pub const HANDS_OFF: u32 = 7;
    pub const NOT_DELEGABLE: u32 = 8;

    /// The word in the line; empty for `NONE`, which prints no `reason=`.
    pub const fn name(code: u32) -> Option<&'static str> {
        Some(match code {
            NONE => "",
            BROKER_EXIT => "broker-exit",
            REQUESTER_EXIT => "requester-exit",
            BUSY => "busy",
            BAD_PATH => "bad-path",
            NO_FILE => "no-file",
            CONTROL_CLOSED => "control-closed",
            HANDS_OFF => "hands-off",
            NOT_DELEGABLE => "not-delegable",
            _ => return None,
        })
    }
}

/// One handle sent with `channel_write`: the handle and the rights it
/// arrives with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HandleItem {
    pub handle: u32,
    pub rights: u32,
}

impl HandleItem {
    pub const SIZE: usize = 8;

    pub fn encode(&self) -> [u8; Self::SIZE] {
        let mut out = [0; Self::SIZE];
        out[..4].copy_from_slice(&self.handle.to_le_bytes());
        out[4..].copy_from_slice(&self.rights.to_le_bytes());
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<HandleItem> {
        let bytes: &[u8; Self::SIZE] = bytes.try_into().ok()?;
        Some(HandleItem { handle: word(bytes, 0), rights: word(bytes, 4) })
    }
}

/// One item of `wait_many`: the kernel writes `observed`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WaitItem {
    pub handle: u32,
    pub signals: u32,
    pub observed: u32,
}

impl WaitItem {
    pub const SIZE: usize = 16;
    /// Where `observed` lies in an item.
    pub const OBSERVED_AT: usize = 8;

    pub fn encode(&self) -> [u8; Self::SIZE] {
        let mut out = [0; Self::SIZE];
        out[..4].copy_from_slice(&self.handle.to_le_bytes());
        out[4..8].copy_from_slice(&self.signals.to_le_bytes());
        out[8..12].copy_from_slice(&self.observed.to_le_bytes());
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<WaitItem> {
        let bytes: &[u8; Self::SIZE] = bytes.try_into().ok()?;
        Some(WaitItem { handle: word(bytes, 0), signals: word(bytes, 4), observed: word(bytes, 8) })
    }
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// The fixed values the `notes` self-test tries as handles besides its sweep
/// (docs/11 section 9). A host test shows none is a value `notes` can hold.
pub mod guess {
    pub const SEED: u64 = 0x5374_696C_6C6B_6579;
    pub const COUNT: usize = 4096;
    /// The first three values, pinned by a test.
    pub const FIRST_THREE: [u32; 3] = [158_383_741, 1_546_217_870, 768_487_550];

    /// xorshift64*: the next value, from the high half of the product.
    pub fn next(state: &mut u64) -> u32 {
        let mut x = *state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        *state = x;
        (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32) as u32
    }
}

pub const PAGE_SIZE: u64 = 4096;
/// Longest text one `debug_write` takes.
pub const DEBUG_WRITE_MAX: u64 = 256;
/// Bytes of `debug_write` text a process may have printed per second.
pub const DEBUG_BUDGET_PER_SECOND: u64 = 4096;
pub const MEM_ALLOC_MAX: u64 = 1 << 20;
/// The largest `Memory` object a program can make.
pub const MEMORY_MAX: u64 = 16 << 20;
/// What `memory_create` backs between two timer ticks (D-K-30).
pub const MEMORY_STEP: u64 = 1 << 20;
/// Mappings one process can have (D-K-31).
pub const MAPPINGS_MAX: usize = 32;
/// `memory_map` flags: 1 maps read-only, 3 for reading and writing.
pub const MAP_READ: u64 = 1;
pub const MAP_WRITE: u64 = 2;
/// A framebuffer above this is not handed to a program (D-K-35).
pub const FRAMEBUFFER_MAX: u64 = 64 << 20;
pub const DIAG_READ_MAX: u64 = 4096;

/// User address layout (D-K-14). The image lies in
/// `USER_IMAGE_FIRST..USER_IMAGE_END`, `mem_alloc` areas start at
/// `USER_HEAP_BASE`, and the stack ends at `USER_STACK_TOP`.
pub const USER_IMAGE_FIRST: u64 = 0x40_0000;
pub const USER_IMAGE_END: u64 = 0x8000_0000;
pub const USER_HEAP_BASE: u64 = 0x1_0000_0000;
pub const USER_STACK_TOP: u64 = 0x0000_7FFF_FFFF_F000;
/// Mapping `slot` of a process starts at `USER_SHARED_BASE + slot *
/// USER_SHARED_SLOT`. The largest thing mapped is `FRAMEBUFFER_MAX`, so
/// the upper half of every slot is never mapped.
pub const USER_SHARED_BASE: u64 = 0x2_0000_0000;
pub const USER_SHARED_SLOT: u64 = 128 << 20;
pub const USER_STACK_SIZE: u64 = 64 << 10;

/// Memory limit of an App process whose table entry says 0 (D-K-6).
pub const DEFAULT_MEM_LIMIT: u64 = 16 << 20;
pub const MAX_HANDLES_APP: u32 = 256;
pub const MAX_HANDLES_SYSTEM: u32 = 4096;

/// Nanoseconds per timer tick: the clock's step when the TSC is not invariant.
pub const TICK_NS: u64 = 10_000_000;
