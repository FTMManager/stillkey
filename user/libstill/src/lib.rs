//! What every Stillkey program links: the entry point, the system calls,
//! the messages programs send each other and a way to print a line. No
//! allocator yet (docs/10 section 3; docs/11 sections 8.2 and 9).

#![no_std]

use core::arch::asm;
use core::cell::UnsafeCell;
use core::fmt;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

pub mod window;

pub use stillkey_abi as abi;
use stillkey_abi::assist::{Assist, LARGE_MESSAGE};
use stillkey_abi::diag::{AuditNote, FileStat};
use stillkey_abi::msg::{MAX_MESSAGE, Msg};
use stillkey_abi::{
    DEBUG_BUDGET_PER_SECOND, DEBUG_WRITE_MAX, HandleItem, MAP_READ, MAP_WRITE, MESSAGE_MAX_HANDLES, SYS_ABI_VERSION,
    SYS_CHANNEL_CREATE, SYS_CHANNEL_READ, SYS_CHANNEL_WRITE, SYS_CLOCK, SYS_CONSOLE_READ, SYS_DEBUG_WRITE,
    SYS_DIAG_NOTE, SYS_DIAG_READ, SYS_DIR_OPEN, SYS_EXIT, SYS_FILE_READ, SYS_FILE_STAT, SYS_GRANT_CREATE,
    SYS_GRANT_REVOKE, SYS_HANDLE_CLOSE, SYS_HANDLE_DUPLICATE, SYS_INPUT_READ, SYS_LINK_READ, SYS_LINK_WRITE,
    SYS_MEM_ALLOC, SYS_MEM_FREE, SYS_MEMORY_CREATE, SYS_MEMORY_MAP, SYS_MEMORY_UNMAP, SYS_PROCESS_KILL,
    SYS_PROCESS_SPAWN, SYS_SLEEP, SYS_WAIT, SYS_WAIT_MANY, SYS_YIELD, Status, WAIT_MANY_MAX, WaitItem,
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

/// [`wait`] on up to 32 objects at once. Returns the index of the first item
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

/// A grant over `target`, decided by `actor` (`abi::actor`). Over a file it
/// is to read it: `rights` is `READ`, or `READ` and `DUPLICATE`, and `what`
/// is 0. Over a channel end, which then leaves the caller's table, `rights`
/// is `READ` and `WRITE` and `what` is `abi::action::what` of an action and
/// the image entry of an app (docs/13 section 8.2). Returns the handle to
/// pass on, the control handle that revokes the grant, and the grant's id.
pub fn grant_create(target: u32, rights: u32, actor: u32, what: u64) -> Result<(u32, u32, u64), Status> {
    let mut id = [0u8; 8];
    let args = [u64::from(target), u64::from(rights), u64::from(actor), id.as_mut_ptr() as u64, what];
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

/// Takes the bytes that were typed on the serial console and that nobody
/// has read yet: at most `buf.len()` of them, and at most 256 with one
/// call. Waits while there is none.
pub fn console_read(console: u32, buf: &mut [u8]) -> Result<usize, Status> {
    let args = [u64::from(console), buf.as_mut_ptr() as u64, buf.len() as u64, 0, 0];
    value(syscall(SYS_CONSOLE_READ, args).0).map(|count| count as usize)
}

/// Takes the scan-code bytes of the keyboard that nobody has read yet: at
/// most `buf.len()` of them, and at most 256 with one call. Waits while
/// there is none.
pub fn input_read(input: u32, buf: &mut [u8]) -> Result<usize, Status> {
    let args = [u64::from(input), buf.as_mut_ptr() as u64, buf.len() as u64, 0, 0];
    value(syscall(SYS_INPUT_READ, args).0).map(|count| count as usize)
}

/// Takes the bytes the model link has brought that nobody has read yet: at
/// most `buf.len()` of them, and at most 4,096 with one call. Waits while
/// there is none (docs/13 section 8.1).
pub fn link_read(link: u32, buf: &mut [u8]) -> Result<usize, Status> {
    let args = [u64::from(link), buf.as_mut_ptr() as u64, buf.len() as u64, 0, 0];
    value(syscall(SYS_LINK_READ, args).0).map(|count| count as usize)
}

/// Sends up to 256 bytes on the model link. Returns how many the port
/// took: all of them, or fewer when it did not take one within its
/// bounded wait.
pub fn link_write(link: u32, bytes: &[u8]) -> Result<usize, Status> {
    let args = [u64::from(link), bytes.as_ptr() as u64, bytes.len() as u64, 0, 0];
    value(syscall(SYS_LINK_WRITE, args).0).map(|count| count as usize)
}

/// A new zeroed `Memory` object of `len` bytes, rounded up to whole pages.
/// The call waits while the kernel finds its frames, a megabyte a tick.
pub fn memory_create(len: u64) -> Result<u32, Status> {
    value(syscall(SYS_MEMORY_CREATE, [len, 0, 0, 0, 0]).0).map(|handle| handle as u32)
}

/// Maps the whole object: `flags` is `abi::MAP_READ`, alone or with
/// `abi::MAP_WRITE`. Returns where the mapping starts.
pub fn memory_map(memory: u32, flags: u64) -> Result<*mut u8, Status> {
    value(syscall(SYS_MEMORY_MAP, [u64::from(memory), flags, 0, 0, 0]).0).map(|addr| addr as *mut u8)
}

/// Takes away a mapping that [`memory_map`] made: `addr` is its start and
/// `len` the length of its object.
pub fn memory_unmap(addr: *mut u8, len: u64) -> Status {
    status(syscall(SYS_MEMORY_UNMAP, [addr as u64, len, 0, 0, 0]).0)
}

/// Takes the next message of `channel` and reads it as one of the messages
/// of docs/11 section 8.11: `None` for bytes that are no such message.
/// Returns it with the number of handles that came, which are in `handles`
/// and the caller's to close either way.
pub fn recv<'a>(
    channel: u32,
    buf: &'a mut [u8],
    handles: &mut [u32],
) -> Result<(Option<Msg<'a>>, usize), ReadFailed> {
    let (len, count) = channel_read(channel, buf, handles)?;
    let whole: &'a [u8] = buf;
    Ok((Msg::decode(&whole[..len]), count))
}

/// Sends one message of docs/11 section 8.11 with the handles of `items`.
pub fn send(channel: u32, msg: &Msg, items: &[HandleItem]) -> Status {
    let mut bytes = [0u8; MAX_MESSAGE];
    match msg.encode(&mut bytes) {
        Some(len) => channel_write(channel, &bytes[..len], items),
        None => Status::InvalidArgs,
    }
}

/// A message of docs/11 section 8.11, or one of the assistant's (docs/13
/// section 8.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message<'a> {
    Msg(Msg<'a>),
    Assist(Assist<'a>),
}

/// [`recv`] on a channel that carries the assistant's messages as well. Three
/// of those can be longer than `MAX_MESSAGE`, and `buf` has the room for
/// them; every other message keeps its limit.
pub fn recv_large<'a>(
    channel: u32,
    buf: &'a mut [u8; LARGE_MESSAGE],
    handles: &mut [u32],
) -> Result<(Option<Message<'a>>, usize), ReadFailed> {
    let (len, count) = channel_read(channel, buf, handles)?;
    let whole: &'a [u8] = buf;
    let bytes = &whole[..len];
    let msg = Msg::decode(bytes).map(Message::Msg).or_else(|| Assist::decode(bytes).map(Message::Assist));
    Ok((msg, count))
}

/// Sends one message of docs/13 section 8.3 with the handles of `items`.
pub fn send_assist(channel: u32, msg: &Assist, items: &[HandleItem]) -> Status {
    let mut bytes = [0u8; LARGE_MESSAGE];
    match msg.encode(&mut bytes) {
        Some(len) => channel_write(channel, &bytes[..len], items),
        None => Status::InvalidArgs,
    }
}

/// A handle this program holds. It is closed when the value is dropped.
#[derive(Debug)]
pub struct Handle(u32);

impl Handle {
    pub const fn of(value: u32) -> Handle {
        Handle(value)
    }

    pub const fn value(&self) -> u32 {
        self.0
    }

    /// Gives the value up without closing it: it was sent in a message, or
    /// is to stay open for as long as the program runs.
    pub fn release(self) -> u32 {
        let value = self.0;
        core::mem::forget(self);
        value
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        handle_close(self.0);
    }
}

/// A directory of the system image. Only `init` and `permd` hold one
/// (docs/11 section 10).
#[derive(Debug)]
pub struct Dir(Handle);

impl Dir {
    pub const fn of(value: u32) -> Dir {
        Dir(Handle(value))
    }

    pub const fn value(&self) -> u32 {
        self.0.value()
    }

    /// The file `name` below this directory, with `rights`.
    pub fn file(&self, name: &[u8], rights: u32) -> Result<File, Status> {
        dir_open(self.value(), name, rights).map(|handle| File(Handle(handle)))
    }

    /// A second handle to this directory, with `rights` out of this one's.
    pub fn duplicate(&self, rights: u32) -> Result<Dir, Status> {
        handle_duplicate(self.value(), rights).map(Dir::of)
    }

    pub fn release(self) -> u32 {
        self.0.release()
    }
}

/// A file of the system image, opened by its path. Only `init` and `permd`
/// hold one; an app reads a file through a grant.
#[derive(Debug)]
pub struct File(Handle);

impl File {
    pub const fn value(&self) -> u32 {
        self.0.value()
    }
}

/// A `Memory` object this program holds a handle to, and its length in
/// bytes. The handle is closed when the value is dropped; a mapping keeps
/// the object alive after that.
#[derive(Debug)]
pub struct Memory {
    handle: Handle,
    size: u64,
}

impl Memory {
    /// A new zeroed object of `size` bytes.
    pub fn create(size: u64) -> Result<Memory, Status> {
        memory_create(size).map(|handle| Memory { handle: Handle(handle), size })
    }

    /// An object whose handle came in a message, with the length its sender
    /// named.
    pub const fn of(handle: u32, size: u64) -> Memory {
        Memory { handle: Handle(handle), size }
    }

    pub const fn value(&self) -> u32 {
        self.handle.value()
    }

    pub const fn size(&self) -> u64 {
        self.size
    }

    /// Maps the object, for reading or for reading and writing.
    pub fn map(&self, write: bool) -> Result<Mapping, Status> {
        let flags = if write { MAP_READ | MAP_WRITE } else { MAP_READ };
        memory_map(self.value(), flags).map(|addr| Mapping { addr, size: self.size })
    }

    pub fn release(self) -> u32 {
        self.handle.release()
    }
}

/// A mapping of a `Memory` object. It is taken away when the value is
/// dropped. Another program may map the same object: what is read through
/// the address can change at any time.
#[derive(Debug)]
pub struct Mapping {
    addr: *mut u8,
    size: u64,
}

impl Mapping {
    pub const fn addr(&self) -> *mut u8 {
        self.addr
    }

    pub const fn size(&self) -> u64 {
        self.size
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        memory_unmap(self.addr, self.size);
    }
}

/// A value in the program's own image that is handed out once. Tables that
/// are too large for the 64 KiB stack live in one.
pub struct StaticCell<T> {
    taken: AtomicBool,
    value: UnsafeCell<T>,
}

// SAFETY: `take` gives out the only reference to the value, and at most
// once, whichever thread asks.
unsafe impl<T: Send> Sync for StaticCell<T> {}

impl<T> StaticCell<T> {
    pub const fn new(value: T) -> StaticCell<T> {
        StaticCell { taken: AtomicBool::new(false), value: UnsafeCell::new(value) }
    }

    /// The value, the first time this is called; `None` after that.
    pub fn take(&'static self) -> Option<&'static mut T> {
        if self.taken.swap(true, Ordering::AcqRel) {
            return None;
        }
        // SAFETY: the flag was clear and is set now, so no other reference to
        // the value was made before and none will be made after. The cell is
        // a static, so the value lives as long as the program.
        Some(unsafe { &mut *self.value.get() })
    }
}

/// `len` zeroed bytes of the program's own, for as long as it runs.
pub fn alloc_bytes(len: usize) -> Option<&'static mut [u8]> {
    if len == 0 {
        return None;
    }
    let addr = mem_alloc(len as u64).ok()?;
    // SAFETY: the kernel has just mapped fresh, zeroed, writable pages that
    // hold at least `len` bytes at `addr`, for this program alone, and
    // nothing here ever gives them back.
    Some(unsafe { core::slice::from_raw_parts_mut(addr, len) })
}

/// The bytes `out!` prints in one of its seconds: half of what the kernel
/// takes from a process in one of its own, so that whichever way the two
/// clocks lie to each other no line is dropped.
pub const OUT_WINDOW_BYTES: u64 = DEBUG_BUDGET_PER_SECOND / 2;
const OUT_WINDOW_NS: u64 = 1_000_000_000;

static OUT_STARTED: AtomicBool = AtomicBool::new(false);
/// When the window being counted began, and the bytes printed in it.
static OUT_WINDOW: AtomicU64 = AtomicU64::new(0);
static OUT_USED: AtomicU64 = AtomicU64::new(0);

/// Called before a line of `len` bytes: windows of one second from the first
/// line, and a sleep to the next window before a line that would take this
/// one past [`OUT_WINDOW_BYTES`].
fn pace(len: u64) {
    let now = clock();
    if !OUT_STARTED.swap(true, Ordering::Relaxed) {
        OUT_WINDOW.store(now, Ordering::Relaxed);
    }
    let mut start = OUT_WINDOW.load(Ordering::Relaxed);
    let mut used = OUT_USED.load(Ordering::Relaxed);
    let passed = now.saturating_sub(start);
    if passed >= OUT_WINDOW_NS {
        start += passed / OUT_WINDOW_NS * OUT_WINDOW_NS;
        used = 0;
    }
    if used + len > OUT_WINDOW_BYTES {
        start += OUT_WINDOW_NS;
        used = 0;
        sleep(start.saturating_sub(now));
    }
    OUT_WINDOW.store(start, Ordering::Relaxed);
    OUT_USED.store(used + len, Ordering::Relaxed);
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

    /// Prints the line, when the program's own output budget allows it
    /// (see [`OUT_WINDOW_BYTES`]): it may sleep first.
    pub fn send(&self) -> Status {
        pace(self.len as u64);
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
