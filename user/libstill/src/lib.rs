//! What every Stillkey program links: the entry point, the system calls and
//! a way to print a line. No allocator yet (docs/10 section 3; docs/11
//! section 8.2 for the calls on channels).

#![no_std]

use core::arch::asm;
use core::fmt;

pub use stillkey_abi as abi;
use stillkey_abi::diag::{AuditNote, FileStat};
use stillkey_abi::{
    DEBUG_WRITE_MAX, HandleItem, MESSAGE_MAX_HANDLES, SYS_ABI_VERSION, SYS_CHANNEL_CREATE, SYS_CHANNEL_READ,
    SYS_CHANNEL_WRITE, SYS_CLOCK, SYS_DEBUG_WRITE, SYS_DIAG_NOTE, SYS_DIAG_READ, SYS_DIR_OPEN, SYS_EXIT,
    SYS_FILE_READ, SYS_FILE_STAT, SYS_GRANT_CREATE, SYS_GRANT_REVOKE, SYS_HANDLE_CLOSE, SYS_HANDLE_DUPLICATE,
    SYS_MEM_ALLOC, SYS_MEM_FREE, SYS_PROCESS_KILL, SYS_PROCESS_SPAWN, SYS_SLEEP, SYS_WAIT, SYS_WAIT_MANY, SYS_YIELD,
    Status, WAIT_MANY_MAX, WaitItem,
};

/// One system call: `int 0x80`, number in `RAX`, arguments in `RDI`, `RSI`,
/// `RDX`, `R10`, `R8`. Returns `RAX` and `RDX`.
pub fn syscall(number: u64, args: [u64; 5]) -> (u64, u64) {
    let (first, second): (u64, u64);
    // SAFETY: the kernel's entry for vector 0x80 takes its arguments from
    // these registers, changes no memory of this program except through a
    // pointer argument (which the kernel checks), and returns here. `RCX`
    // and `R11` are documented as undefined after a call. The kernel runs on
    // its own stack.
    unsafe {
        asm!(
            "int 0x80",
            inlateout("rax") number => first,
            in("rdi") args[0],
            in("rsi") args[1],
            inlateout("rdx") args[2] => second,
            in("r10") args[3],
            in("r8") args[4],
            lateout("rcx") _,
            lateout("r11") _,
            options(nostack),
        );
    }
    (first, second)
}

pub fn abi_version() -> u64 {
    syscall(SYS_ABI_VERSION, [0; 5]).0
}

/// Writes one line of at most 256 bytes to the system log.
pub fn debug_write(text: &[u8]) -> Status {
    let ret = syscall(SYS_DEBUG_WRITE, [text.as_ptr() as u64, text.len() as u64, 0, 0, 0]).0;
    Status::of_return(ret).unwrap_or(Status::InvalidArgs)
}

/// Ends the program.
pub fn exit(code: i32) -> ! {
    syscall(SYS_EXIT, [code as u32 as u64, 0, 0, 0, 0]);
    loop {
        // SAFETY: `exit` does not return; if it ever did, this instruction
        // ends the program with a fault instead of running on.
        unsafe { asm!("ud2", options(nomem, nostack)) }
    }
}

pub fn yield_now() {
    syscall(SYS_YIELD, [0; 5]);
}

/// Nanoseconds since the system started its programs.
pub fn clock() -> u64 {
    syscall(SYS_CLOCK, [0; 5]).0
}

/// Waits at least `ns` nanoseconds, in whole timer ticks.
pub fn sleep(ns: u64) {
    syscall(SYS_SLEEP, [ns, 0, 0, 0, 0]);
}

fn status(ret: u64) -> Status {
    Status::of_return(ret).unwrap_or(Status::InvalidArgs)
}

/// Fresh zeroed pages that hold at least `len` bytes.
pub fn mem_alloc(len: u64) -> Result<*mut u8, Status> {
    let ret = syscall(SYS_MEM_ALLOC, [len, 0, 0, 0, 0]).0;
    match status(ret) {
        Status::Ok => Ok(ret as *mut u8),
        failure => Err(failure),
    }
}

/// Gives back pages that came from [`mem_alloc`].
pub fn mem_free(addr: *mut u8, len: u64) -> Status {
    status(syscall(SYS_MEM_FREE, [addr as u64, len, 0, 0, 0]).0)
}

pub fn handle_close(handle: u32) -> Status {
    status(syscall(SYS_HANDLE_CLOSE, [u64::from(handle), 0, 0, 0, 0]).0)
}

/// Reads diagnostic records of one kind into `buf`. Returns what the kernel
/// left in `RAX` (the bytes written, or a failure: see `Status::of_return`)
/// and the cursor for the next call, 0 when nothing is left.
pub fn diag_read(handle: u32, kind: u64, cursor: u64, buf: *mut u8, len: usize) -> (u64, u64) {
    syscall(SYS_DIAG_READ, [u64::from(handle), kind, cursor, buf as u64, len as u64])
}

/// The result of a call that returns a value: the value, or why it failed.
fn value(ret: u64) -> Result<u64, Status> {
    match status(ret) {
        Status::Ok => Ok(ret),
        failure => Err(failure),
    }
}

/// A second handle to the same object, with `rights` out of the first's.
pub fn handle_duplicate(handle: u32, rights: u32) -> Result<u32, Status> {
    value(syscall(SYS_HANDLE_DUPLICATE, [u64::from(handle), u64::from(rights), 0, 0, 0]).0).map(|h| h as u32)
}

/// A new channel: the handles of its two ends.
pub fn channel_create() -> Result<(u32, u32), Status> {
    let (first, second) = syscall(SYS_CHANNEL_CREATE, [0; 5]);
    value(first).map(|first| (first as u32, second as u32))
}

/// Sends `bytes` and the handles of `items` to the other end. On any failure
/// nothing was sent and every handle is still the caller's.
pub fn channel_write(handle: u32, bytes: &[u8], items: &[HandleItem]) -> Status {
    let mut raw = [0u8; MESSAGE_MAX_HANDLES as usize * HandleItem::SIZE];
    if items.len() > MESSAGE_MAX_HANDLES as usize {
        return Status::InvalidArgs;
    }
    for (item, slot) in items.iter().zip(raw.chunks_exact_mut(HandleItem::SIZE)) {
        slot.copy_from_slice(&item.encode());
    }
    let args =
        [u64::from(handle), bytes.as_ptr() as u64, bytes.len() as u64, raw.as_ptr() as u64, items.len() as u64];
    status(syscall(SYS_CHANNEL_WRITE, args).0)
}

/// Why a [`channel_read`] gave no message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadFailed {
    pub status: Status,
    /// With `InvalidArgs` for a buffer that is too small: the bytes and the
    /// handles the waiting message needs. Otherwise 0.
    pub bytes: u32,
    pub handles: u32,
}

/// Takes the next message: its bytes go to `buf`, the values of its handles
/// to `handles`. Returns how many of each. Waits while nothing is queued and
/// the other end exists.
pub fn channel_read(handle: u32, buf: &mut [u8], handles: &mut [u32]) -> Result<(usize, usize), ReadFailed> {
    channel_read_raw(handle, buf.as_mut_ptr(), buf.len(), handles)
}

/// [`channel_read`] into memory named by address, for the probes.
pub fn channel_read_raw(
    handle: u32,
    buf: *mut u8,
    cap: usize,
    handles: &mut [u32],
) -> Result<(usize, usize), ReadFailed> {
    let args = [u64::from(handle), buf as u64, cap as u64, handles.as_mut_ptr() as u64, handles.len() as u64];
    let (first, second) = syscall(SYS_CHANNEL_READ, args);
    match status(first) {
        Status::Ok => Ok((first as usize, second as usize)),
        Status::InvalidArgs => {
            Err(ReadFailed { status: Status::InvalidArgs, bytes: second as u32, handles: (second >> 32) as u32 })
        }
        failure => Err(ReadFailed { status: failure, bytes: 0, handles: 0 }),
    }
}

/// Waits until one of `signals` is set on the object, or the clock reaches
/// `deadline` (see `abi::DEADLINE_NOW` and `abi::DEADLINE_NEVER`). Returns
/// the signals that are set.
pub fn wait(handle: u32, signals: u32, deadline: u64) -> Result<u32, Status> {
    value(syscall(SYS_WAIT, [u64::from(handle), u64::from(signals), deadline, 0, 0]).0).map(|set| set as u32)
}

/// [`wait`] on up to 16 objects at once. Returns the index of the first item
/// with a signal set, and writes what was seen into every item's `observed`.
pub fn wait_many(items: &mut [WaitItem], deadline: u64) -> Result<usize, Status> {
    let mut raw = [0u8; WAIT_MANY_MAX as usize * WaitItem::SIZE];
    if items.len() > WAIT_MANY_MAX as usize {
        return Err(Status::InvalidArgs);
    }
    for (item, slot) in items.iter().zip(raw.chunks_exact_mut(WaitItem::SIZE)) {
        slot.copy_from_slice(&item.encode());
    }
    let ret = syscall(SYS_WAIT_MANY, [raw.as_mut_ptr() as u64, items.len() as u64, deadline, 0, 0]).0;
    let index = value(ret)?;
    for (item, slot) in items.iter_mut().zip(raw.chunks_exact(WaitItem::SIZE)) {
        if let Some(seen) = WaitItem::decode(slot) {
            item.observed = seen.observed;
        }
    }
    Ok(index as usize)
}

/// What `name` is below the directory: a new handle to a file or to a
/// directory, with `rights` out of the directory handle's.
pub fn dir_open(dir: u32, name: &[u8], rights: u32) -> Result<u32, Status> {
    let args = [u64::from(dir), name.as_ptr() as u64, name.len() as u64, u64::from(rights), 0];
    value(syscall(SYS_DIR_OPEN, args).0).map(|handle| handle as u32)
}

/// Copies the file's bytes from `offset` into `buf`. Returns how many: fewer
/// than `buf` holds at the end of the file, and at most 65,536 with one call.
pub fn file_read(file: u32, offset: u64, buf: &mut [u8]) -> Result<usize, Status> {
    let args = [u64::from(file), offset, buf.as_mut_ptr() as u64, buf.len() as u64, 0];
    value(syscall(SYS_FILE_READ, args).0).map(|count| count as usize)
}

/// The size of a file, its place in the system image and its path.
pub fn file_stat(file: u32) -> Result<FileStat, Status> {
    let mut raw = [0u8; FileStat::SIZE];
    match status(syscall(SYS_FILE_STAT, [u64::from(file), raw.as_mut_ptr() as u64, 0, 0, 0]).0) {
        Status::Ok => FileStat::decode(&raw).ok_or(Status::InvalidArgs),
        failure => Err(failure),
    }
}

/// Starts the program in `image`. `bootstrap`, a channel end, leaves the
/// caller and is the new process's first handle. Returns a handle to the
/// process and its PID.
pub fn process_spawn(image: u32, bootstrap: u32) -> Result<(u32, u32), Status> {
    let (first, second) = syscall(SYS_PROCESS_SPAWN, [u64::from(image), u64::from(bootstrap), 0, 0, 0]);
    value(first).map(|handle| (handle as u32, second as u32))
}

/// Ends a process. `actor` (`abi::actor`) says in whose name.
pub fn process_kill(process: u32, actor: u32) -> Status {
    status(syscall(SYS_PROCESS_KILL, [u64::from(process), u64::from(actor), 0, 0, 0]).0)
}

/// A grant to read `file`, decided by `actor` (`abi::actor`). `rights` is
/// `READ`, or `READ` and `DUPLICATE`. Returns the handle to pass on, the
/// control handle that revokes the grant, and the grant's id.
pub fn grant_create(file: u32, rights: u32, actor: u32) -> Result<(u32, u32, u64), Status> {
    let mut id = [0u8; 8];
    let args = [u64::from(file), u64::from(rights), u64::from(actor), id.as_mut_ptr() as u64, 0];
    let (first, second) = syscall(SYS_GRANT_CREATE, args);
    value(first).map(|grant| (grant as u32, second as u32, u64::from_le_bytes(id)))
}

/// Revokes the grant that `control` stands for, in the name of `actor`.
/// `Ok` also when it was no longer active.
pub fn grant_revoke(control: u32, actor: u32) -> Status {
    status(syscall(SYS_GRANT_REVOKE, [u64::from(control), u64::from(actor), 0, 0, 0]).0)
}

/// Writes an entry of kind `asked` or `denied` (`abi::diag::AUDIT_ASKED`,
/// `AUDIT_DENIED`) to the audit log.
pub fn diag_note(diag: u32, kind: u32, note: &AuditNote) -> Status {
    let raw = note.encode();
    status(syscall(SYS_DIAG_NOTE, [u64::from(diag), u64::from(kind), raw.as_ptr() as u64, raw.len() as u64, 0]).0)
}

/// A line being put together for [`debug_write`]. Text beyond 256 bytes is cut.
pub struct Line {
    buf: [u8; DEBUG_WRITE_MAX as usize],
    len: usize,
}

impl Line {
    pub const fn new() -> Line {
        Line { buf: [0; DEBUG_WRITE_MAX as usize], len: 0 }
    }

    pub fn send(&self) -> Status {
        debug_write(&self.buf[..self.len])
    }
}

impl Default for Line {
    fn default() -> Line {
        Line::new()
    }
}

impl fmt::Write for Line {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let room = self.buf.len() - self.len;
        let take = text.len().min(room);
        self.buf[self.len..self.len + take].copy_from_slice(&text.as_bytes()[..take]);
        self.len += take;
        Ok(())
    }
}

/// Prints one line: `out!("tick {}", n)`.
#[macro_export]
macro_rules! out {
    ($($arg:tt)*) => {{
        use ::core::fmt::Write as _;
        let mut line = $crate::Line::new();
        let _ = ::core::write!(line, $($arg)*);
        let _ = line.send();
    }};
}

/// Defines the program's entry point. `$main` is a `fn() -> i32`; its result
/// is the exit code.
///
/// The kernel starts a program with `RSP` at the top of its stack and every
/// other register zero. The entry aligns the stack as the calling convention
/// expects at a call and never returns.
#[macro_export]
macro_rules! entry {
    ($main:path) => {
        #[unsafe(no_mangle)]
        #[unsafe(naked)]
        pub unsafe extern "C" fn _start() -> ! {
            ::core::arch::naked_asm!(
                "xor ebp, ebp",
                "and rsp, -16",
                "call {run}",
                "ud2",
                run = sym __still_run,
            )
        }

        extern "C" fn __still_run() -> ! {
            let main: fn() -> i32 = $main;
            $crate::exit(main())
        }
    };
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    let _ = debug_write(b"panic");
    exit(101)
}
