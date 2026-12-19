//! System calls (docs/10 section 8.1; docs/11 section 8.2). Vector 0x80 from
//! ring 3: the number in `RAX`, arguments in `RDI`, `RSI`, `RDX`, `R10` and
//! `R8`, the result in `RAX` and, for the calls that say so, `RDX`.

use core::ptr;

use sk_kcore::account::{Account, Kind};
use sk_kcore::logfmt::AppText;
use sk_kcore::objects::Object;
use sk_kcore::paging::{PAGE, Space};
use sk_kcore::usercopy::{self, CopyError};
use sk_kcore::x86::TrapFrame;
use stillkey_abi::{
    ABI_VERSION, DEBUG_WRITE_MAX, MEM_ALLOC_MAX, SYS_ABI_VERSION, SYS_CHANNEL_CREATE, SYS_CHANNEL_READ,
    SYS_CHANNEL_WRITE, SYS_CLOCK, SYS_CONSOLE_READ, SYS_DEBUG_WRITE, SYS_DIAG_NOTE, SYS_DIAG_READ, SYS_DIR_OPEN,
    SYS_EXIT, SYS_FILE_READ, SYS_FILE_STAT, SYS_GRANT_CREATE, SYS_GRANT_REVOKE, SYS_HANDLE_CLOSE,
    SYS_HANDLE_DUPLICATE, SYS_INPUT_READ, SYS_LINK_READ, SYS_LINK_WRITE, SYS_MEM_ALLOC, SYS_MEM_FREE,
    SYS_MEMORY_CREATE, SYS_MEMORY_MAP, SYS_MEMORY_UNMAP, SYS_PROCESS_KILL, SYS_PROCESS_SPAWN, SYS_SLEEP, SYS_WAIT,
    SYS_WAIT_MANY, SYS_YIELD, Status, TICK_NS, USER_HEAP_BASE, actor, diag, rights,
};

use crate::proc::{self, DATA, Process};
use crate::virt::DirectMap;
use crate::{arch, audit, console_in, fsobj, grant, input, ipc, link, log, memory, object, phys, sched, timer};

const OK: u64 = Status::Ok.as_return();
const INVALID_ARGS: u64 = Status::InvalidArgs.as_return();
const NO_MEMORY: u64 = Status::NoMemory.as_return();
const BAD_HANDLE: u64 = Status::BadHandle.as_return();

/// What a call leaves in the registers.
pub struct Ret {
    pub rax: u64,
    /// `None`: the call says nothing about `RDX`, which keeps the caller's
    /// value.
    pub rdx: Option<u64>,
}

impl Ret {
    pub const fn of(rax: u64) -> Ret {
        Ret { rax, rdx: None }
    }

    pub const fn status(status: Status) -> Ret {
        Ret::of(status.as_return())
    }

    pub const fn pair(rax: u64, rdx: u64) -> Ret {
        Ret { rax, rdx: Some(rdx) }
    }
}

/// A number the kernel does not know is refused like a wrong argument
/// (D-K-15).
pub fn syscall(frame: &mut TrapFrame) {
    let pid = sched::current_pid().expect("a system call without a process");
    let (a, b, c, d, e) = (frame.rdi, frame.rsi, frame.rdx, frame.r10, frame.r8);
    let ret = match frame.rax {
        SYS_ABI_VERSION => Ret::of(ABI_VERSION),
        SYS_DEBUG_WRITE => Ret::of(debug_write(pid, a, b)),
        SYS_EXIT => proc::exit(pid, a as u32),
        SYS_YIELD => {
            sched::yield_now();
            Ret::of(OK)
        }
        SYS_SLEEP => Ret::of(sleep(pid, a)),
        SYS_CLOCK => Ret::of(timer::clock_ns()),
        SYS_MEM_ALLOC => Ret::of(mem_alloc(pid, a)),
        SYS_MEM_FREE => Ret::of(mem_free(pid, a, b)),
        SYS_HANDLE_CLOSE => Ret::of(handle_close(pid, a)),
        SYS_DIAG_READ => {
            let (bytes, cursor) = proc::diag_read(pid, a, b, c, d, e);
            Ret::pair(bytes, cursor)
        }
        SYS_HANDLE_DUPLICATE => handle_duplicate(pid, a, b),
        SYS_CHANNEL_CREATE => ipc::channel_create(pid),
        SYS_CHANNEL_WRITE => ipc::channel_write(pid, a, b, c, d, e),
        SYS_CHANNEL_READ => ipc::channel_read(pid, a, b, c, d, e),
        SYS_WAIT => ipc::wait(pid, a, b, c),
        SYS_DIR_OPEN => fsobj::dir_open(pid, a, b, c, d),
        SYS_FILE_READ => fsobj::file_read(pid, a, b, c, d),
        SYS_FILE_STAT => fsobj::file_stat(pid, a, b),
        SYS_GRANT_CREATE => grant::grant_create(pid, a, b, c, d, e),
        SYS_GRANT_REVOKE => grant::grant_revoke(pid, a, b),
        SYS_PROCESS_SPAWN => process_spawn(pid, a, b),
        SYS_PROCESS_KILL => Ret::status(process_kill(pid, a, b)),
        SYS_DIAG_NOTE => audit::diag_note(pid, a, b, c, d),
        SYS_WAIT_MANY => ipc::wait_many(pid, a, b, c),
        SYS_CONSOLE_READ => console_in::console_read(pid, a, b, c),
        SYS_INPUT_READ => input::input_read(pid, a, b, c),
        SYS_MEMORY_CREATE => memory::memory_create(pid, a),
        SYS_MEMORY_MAP => memory::memory_map(pid, a, b),
        SYS_MEMORY_UNMAP => memory::memory_unmap(pid, a, b),
        SYS_LINK_READ => link::link_read(pid, a, b, c),
        SYS_LINK_WRITE => link::link_write(pid, a, b, c),
        _ => Ret::of(INVALID_ARGS),
    };
    frame.rax = ret.rax;
    if let Some(rdx) = ret.rdx {
        frame.rdx = rdx;
    }
}

// ---- The program's memory ---------------------------------------------------

/// Copies from a physical address inside one frame.
fn read_frame(phys: u64, out: &mut [u8]) {
    // SAFETY: `usercopy` passes an address inside one frame of allocator
    // memory that the program has mapped, with `out` no longer than the
    // rest of that frame.
    unsafe { ptr::copy_nonoverlapping(phys::direct(phys).cast_const(), out.as_mut_ptr(), out.len()) }
}

/// Copies to a physical address inside one frame.
fn write_frame(phys: u64, bytes: &[u8]) {
    // SAFETY: as `read_frame`; the program itself may write the page.
    unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), phys::direct(phys), bytes.len()) }
}

/// Copies `dst.len()` bytes that the program has at `addr`; nothing is
/// copied unless the program itself may read all of them.
pub fn copy_in(space: &Space, addr: u64, dst: &mut [u8]) -> Result<(), CopyError> {
    usercopy::copy_in(space, &mut DirectMap, addr, dst, &phys::is_memory, &mut read_frame)
}

/// Copies `src` to where the program has `addr`; nothing is written unless
/// the program itself may write the whole range.
pub fn copy_out(space: &Space, addr: u64, src: &[u8]) -> Result<(), CopyError> {
    usercopy::copy_out(space, &mut DirectMap, addr, src, &phys::is_memory, &mut write_frame)
}

/// Whether the program itself may read `len` bytes at `addr`.
pub fn can_read(space: &Space, addr: u64, len: u64) -> bool {
    usercopy::check_pages(space, &mut DirectMap, addr, len, false, &phys::is_memory).is_ok()
}

/// Whether the program itself may write `len` bytes at `addr`.
pub fn can_write(space: &Space, addr: u64, len: u64) -> bool {
    usercopy::check_pages(space, &mut DirectMap, addr, len, true, &phys::is_memory).is_ok()
}

// ---- Handles ----------------------------------------------------------------

/// The first check on a handle argument (docs/11 section 8.1): the value is
/// in the caller's table. Gives the object and the rights of the handle;
/// the caller checks the type, then the right, then its other arguments.
pub fn held(pid: u32, handle: u64) -> Result<(Object, u32), Status> {
    let value = u32::try_from(handle).map_err(|_| Status::BadHandle)?;
    proc::process(pid).handles.get(value).map_err(|_| Status::BadHandle)
}

/// Call 8. What the handle named may go with it, and a grant may be
/// released or revoked by it (`object::close`).
fn handle_close(pid: u32, handle: u64) -> u64 {
    let closed = u32::try_from(handle).ok().and_then(|value| proc::process(pid).handles.remove(value).ok());
    let Some((object, _)) = closed else {
        return BAD_HANDLE;
    };
    object::close(pid, object);
    OK
}

/// Call 10: a second handle to the same object, with rights out of the
/// first's.
fn handle_duplicate(pid: u32, handle: u64, asked: u64) -> Ret {
    let (object, held_rights) = match held(pid, handle) {
        Ok(held) => held,
        Err(status) => return Ret::status(status),
    };
    // A channel end has one handle (docs/11 section 8.1): none is ever made
    // with the right, and the count of an end's references relies on it.
    if held_rights & rights::DUPLICATE == 0 || matches!(object, Object::Channel(_)) {
        return Ret::status(Status::AccessDenied);
    }
    let Some(asked) = u32::try_from(asked).ok().filter(|asked| asked & !held_rights == 0) else {
        return Ret::status(Status::InvalidArgs);
    };
    let process = proc::process(pid);
    if proc::reserve(process, 1, 0).is_err() {
        return Ret::status(Status::NoMemory);
    }
    let value = process.handles.insert(object, asked).expect("a slot that was reserved");
    // The same object, with one handle more to close before a grant is
    // released or the frames of a `Memory` object are freed.
    match object {
        Object::Grant(grant) => grant::duplicated(grant),
        Object::Memory(at) => memory::retained(at),
        _ => {}
    }
    Ret::of(u64::from(value))
}

// ---- Processes --------------------------------------------------------------

/// Call 20 (docs/11 section 8.10): the `Process` handle in `RAX`, the PID
/// in `RDX`.
fn process_spawn(pid: u32, image: u64, bootstrap: u64) -> Ret {
    match spawn(pid, image, bootstrap) {
        Ok((handle, child)) => Ret::pair(u64::from(handle), u64::from(child)),
        Err(status) => Ret::status(status),
    }
}

fn spawn(pid: u32, image: u64, bootstrap: u64) -> Result<(u32, u32), Status> {
    // The checks on `image` come before those on `bootstrap`.
    let (object, held_rights) = held(pid, image)?;
    let Object::File(index) = object else {
        return Err(Status::WrongType);
    };
    if held_rights & rights::EXECUTE == 0 {
        return Err(Status::AccessDenied);
    }
    let (object, held_rights) = held(pid, bootstrap)?;
    let Object::Channel(end) = object else {
        return Err(Status::WrongType);
    };
    if held_rights & rights::TRANSFER == 0 {
        return Err(Status::AccessDenied);
    }
    let entry = fsobj::entry(index);
    if entry.kind != sk_bootfs::KIND_PROGRAM {
        return Err(Status::InvalidArgs);
    }
    // The slot for the `Process` handle, while the bootstrap handle still
    // has its own: after this nothing fails once the program runs.
    proc::reserve(proc::process(pid), 1, 0).map_err(|_| Status::NoMemory)?;
    let child = proc::spawn(index, end).map_err(|reason| {
        log!("SK:KERNEL:SPAWN_REFUSED name={} reason={}", entry.name, reason);
        // The table is full or memory is short; every other reason is the
        // validator's, about the image.
        if matches!(reason, "table" | "memory") { Status::NoMemory } else { Status::InvalidArgs }
    })?;
    // The end is the new process's now; a channel end has one handle.
    let process = proc::process(pid);
    process.handles.remove(bootstrap as u32).expect("a handle that was checked");
    let handle = process.handles.insert(Object::Process(child), rights::READ | rights::KILL);
    Ok((handle.expect("a slot that was reserved"), child))
}

/// Call 21.
fn process_kill(pid: u32, handle: u64, by: u64) -> Status {
    let (object, held_rights) = match held(pid, handle) {
        Ok(held) => held,
        Err(status) => return status,
    };
    let Object::Process(target) = object else {
        return Status::WrongType;
    };
    if held_rights & rights::KILL == 0 {
        return Status::AccessDenied;
    }
    let Some(by) = u32::try_from(by).ok().filter(|&by| actor::ends(by)) else {
        return Status::InvalidArgs;
    };
    proc::kill(target, by);
    Status::Ok
}

// ---- Calls 1 to 7 -----------------------------------------------------------

/// Call 1: one line of at most 256 bytes for the system log.
fn debug_write(pid: u32, addr: u64, len: u64) -> u64 {
    if len > DEBUG_WRITE_MAX {
        return INVALID_ARGS;
    }
    let process = proc::process(pid);
    let mut buffer = [0u8; DEBUG_WRITE_MAX as usize];
    let text = &mut buffer[..len as usize];
    if copy_in(&process.space, addr, text).is_err() {
        return INVALID_ARGS;
    }
    if len == 0 {
        return OK;
    }
    if let Some(bytes) = process.budget.roll(timer::ticks()) {
        log!("SK:APP:DROPPED pid={} bytes={}", pid, bytes);
    }
    // A line over the budget is dropped whole and counted; the caller is
    // not told (docs/10 section 8.1).
    if process.budget.take(len) {
        log!("SK:APP:OUT pid={} name={} | {}", pid, process.name(), AppText(text));
    }
    OK
}

/// Call 4: whole ticks, rounded up; no time at all is a `yield`.
fn sleep(pid: u32, ns: u64) -> u64 {
    let ticks = ns.div_ceil(TICK_NS);
    if ticks == 0 {
        sched::yield_now();
        return OK;
    }
    proc::process(pid).wait = diag::WAIT_SLEEP;
    sched::sleep_current(timer::ticks().saturating_add(ticks));
    proc::process(pid).wait = diag::WAIT_NONE;
    OK
}

/// Pages of a program's heap lie in this many pages from `USER_HEAP_BASE`:
/// twice the limit, so that a search for a gap always ends.
fn heap_span(process: &Process) -> u64 {
    2 * process.limit_pages * PAGE
}

/// Call 6: fresh zeroed pages at the lowest address where they fit.
fn mem_alloc(pid: u32, len: u64) -> u64 {
    if len == 0 || len > MEM_ALLOC_MAX {
        return INVALID_ARGS;
    }
    let pages = len.div_ceil(PAGE);
    let process = proc::process(pid);
    let space = process.space;
    let end = USER_HEAP_BASE + heap_span(process);
    let mut base = USER_HEAP_BASE;
    let mut clear = 0;
    while clear < pages {
        if base + pages * PAGE > end {
            return NO_MEMORY;
        }
        if space.translate(&mut DirectMap, base + clear * PAGE).is_some() {
            base += (clear + 1) * PAGE;
            clear = 0;
        } else {
            clear += 1;
        }
    }
    for page in 0..pages {
        if proc::map_page(&space, &mut process.account, Kind::Heap, base + page * PAGE, DATA).is_err() {
            for done in 0..page {
                unmap_heap_page(&space, &mut process.account, base + done * PAGE);
            }
            return NO_MEMORY;
        }
    }
    base
}

fn unmap_heap_page(space: &Space, account: &mut Account, virt: u64) {
    let frame = space.unmap_4k(&mut DirectMap, virt).expect("a heap page that is not mapped");
    arch::invlpg(virt);
    phys::free(frame);
    account.credit(Kind::Heap, 1);
}

/// Call 7: every page of the range must have come from `mem_alloc`.
fn mem_free(pid: u32, addr: u64, len: u64) -> u64 {
    if addr % PAGE != 0 || len == 0 || len > MEM_ALLOC_MAX {
        return INVALID_ARGS;
    }
    let pages = len.div_ceil(PAGE);
    let process = proc::process(pid);
    let space = process.space;
    // `addr` is the program's: the end of the range may not be computable.
    let inside = addr >= USER_HEAP_BASE
        && addr.checked_add(pages * PAGE).is_some_and(|end| end <= USER_HEAP_BASE + heap_span(process));
    if !inside || (0..pages).any(|page| space.translate(&mut DirectMap, addr + page * PAGE).is_none()) {
        return INVALID_ARGS;
    }
    for page in 0..pages {
        unmap_heap_page(&space, &mut process.account, addr + page * PAGE);
    }
    OK
}
