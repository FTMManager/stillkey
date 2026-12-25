//! Processes: their start, their faults and their end (docs/10 sections 8.2
//! to 8.4; docs/11 section 8.10), and what the diagnostics show of them.
//! Their system calls are in `syscall`.

use alloc::vec::Vec;
use core::ptr;

use sk_kcore::MAX_PROCESSES;
use sk_kcore::account::{Account, Kind};
use sk_kcore::crash::{Record, Ring};
use sk_kcore::handles::Table;
use sk_kcore::logfmt::Budget;
use sk_kcore::memory::Slots;
use sk_kcore::objects::{End, NoMemory, Object};
use sk_kcore::paging::{ADDRESS, Flags, PAGE, Space};
use sk_kcore::x86::{self, TrapFrame};
use stillkey_abi::diag::{
    self, AuditRecord, CrashRecord, GrantRecord, HandleCounts, ProcessRecord, ScreenRecord, Totals,
};
use stillkey_abi::{
    CHARGE_TABLE_PAGE, DEBUG_BUDGET_PER_SECOND, DEFAULT_MEM_LIMIT, DIAG_READ_MAX, FIRST_HANDLE, MAX_HANDLES_APP,
    MAX_HANDLES_SYSTEM, Status, USER_IMAGE_FIRST, USER_STACK_SIZE, USER_STACK_TOP, actor, reason, rights,
};

use crate::arch::{self, Global};
use crate::virt::DirectMap;
use crate::{audit, fsobj, grant, heap, log, memory, object, phys, sched, syscall, timer, virt};

pub struct Process {
    pub pid: u32,
    name: [u8; 16],
    pub class: u32,
    pub space: Space,
    /// `diag::STATE_*`.
    state: u32,
    exit_code: u32,
    /// Pages, and the kernel memory used for the process (D-K-22).
    pub account: Account,
    pub limit_pages: u64,
    cpu_ticks: u64,
    start_ms: u64,
    pub handles: Table<Object>,
    /// Where it has mapped `Memory` objects (D-K-31).
    pub slots: Slots,
    pub budget: Budget,
    /// The first bytes of the SHA-256 of the program file.
    digest: [u8; 8],
    /// Why the thread waits: `diag::WAIT_*`.
    pub wait: u32,
    /// The system cannot be without this process: its end is a kernel panic
    /// (docs/11 section 8.10).
    critical: bool,
    /// The ends of the channels it makes carry `GRANT` (docs/13 section
    /// 8.2).
    pub grants_ends: bool,
}

impl Process {
    pub fn name(&self) -> &str {
        diag::name_of(&self.name)
    }

    pub fn alive(&self) -> bool {
        self.state == diag::STATE_ALIVE
    }
}

struct State {
    /// Every process since boot, ended ones included; the PID is the index
    /// plus one (D-K-17).
    processes: Vec<Process>,
    crashes: Ring,
    /// Rises whenever a process starts or ends or a crash is recorded.
    change: u64,
}

static STATE: Global<Option<State>> = Global::new(None);

/// One processor with interrupts off: no two uses overlap, and no caller
/// keeps a reference across a switch to another thread.
fn state() -> &'static mut State {
    // SAFETY: see above.
    unsafe { (*STATE.get()).as_mut() }.expect("no process table yet")
}

/// The process with this PID. The same rule as for [`state`]: nobody keeps
/// the reference across a switch, or across a call that reaches the same
/// process another way.
pub fn process(pid: u32) -> &'static mut Process {
    &mut state().processes[pid as usize - 1]
}

/// The table, with room for every process there can ever be, so that it
/// never moves.
pub fn init() {
    let table = State { processes: Vec::with_capacity(MAX_PROCESSES), crashes: Ring::new(), change: 0 };
    // SAFETY: one processor, interrupts off; set once.
    unsafe { *STATE.get() = Some(table) };
}

/// Milliseconds since the kernel's clock started: the time in every record.
pub fn uptime_ms() -> u64 {
    timer::clock_ns() / 1_000_000
}

fn started(pid: u64) -> Option<&'static Process> {
    let index = usize::try_from(pid).ok()?.checked_sub(1)?;
    state().processes.get(index)
}

/// Whether a process with this PID was ever started.
pub fn exists(pid: u64) -> bool {
    started(pid).is_some()
}

/// Processes started in this boot, running or not.
pub fn started_count() -> usize {
    state().processes.len()
}

/// The name of the process with this PID as a record holds it; empty when
/// there is none.
pub fn name_of(pid: u64) -> [u8; 16] {
    started(pid).map_or([0; 16], |process| process.name)
}

// ---- Start ----------------------------------------------------------------

fn flags_of(segment_flags: u32) -> Flags {
    Flags { writable: segment_flags & 2 != 0, user: true, no_execute: segment_flags & 1 == 0, cache_disable: false }
}

pub const DATA: Flags = Flags { writable: true, user: true, no_execute: true, cache_disable: false };

/// Maps one fresh frame at `virt`, counted as `kind`; page tables that the
/// mapping needs are counted too. `Err` if the process is at its limit or
/// the system has no frame: then nothing was mapped.
pub fn map_page(space: &Space, account: &mut Account, kind: Kind, virt: u64, flags: Flags) -> Result<u64, ()> {
    account.charge(kind, 1).map_err(|_| ())?;
    let Some(frame) = phys::alloc() else {
        account.credit(kind, 1);
        return Err(());
    };
    let mut table = || {
        let frame = phys::alloc()?;
        if account.charge(Kind::Tables, 1).is_err() {
            phys::free(frame);
            return None;
        }
        Some(frame)
    };
    if space.map_4k(&mut DirectMap, &mut table, virt, frame, flags).is_err() {
        phys::free(frame);
        account.credit(kind, 1);
        return Err(());
    }
    Ok(frame)
}

/// Reads back what the tables really allow for one page and compares it
/// with what was asked: the effective permission, over all four levels
/// (docs/10 section 8.6).
fn check_page(space: &Space, virt: u64, frame: u64, want: Flags) {
    let seen = space.translate(&mut DirectMap, virt);
    let ok = seen.is_some_and(|m| {
        m.phys == frame
            && m.page_size == PAGE
            && m.user
            && m.writable == want.writable
            && m.no_execute == want.no_execute
            && !(m.writable && !m.no_execute)
    });
    assert!(ok, "page {virt:#x} of a program: wanted {want:?}, the tables give {seen:?}");
}

/// The image, each segment with exactly its own permission, and the stack.
fn load(space: &Space, account: &mut Account, segments: &[sk_elf::Segment], file: &[u8]) -> Result<(), ()> {
    for segment in segments {
        let flags = flags_of(segment.flags);
        for page in 0..segment.memsz.div_ceil(PAGE) {
            let from = page * PAGE;
            let frame = map_page(space, account, Kind::Image, segment.vaddr + from, flags)?;
            if from < segment.filesz {
                let take = (segment.filesz - from).min(PAGE) as usize;
                let source = &file[(segment.offset + from) as usize..][..take];
                // SAFETY: the frame is fresh and a whole page; `take` is at
                // most a page; the file is not in that frame.
                unsafe { ptr::copy_nonoverlapping(source.as_ptr(), phys::direct(frame), take) };
            }
            check_page(space, segment.vaddr + from, frame, flags);
        }
    }
    for page in 1..=USER_STACK_SIZE / PAGE {
        let virt = USER_STACK_TOP - page * PAGE;
        let frame = map_page(space, account, Kind::Stack, virt, DATA)?;
        check_page(space, virt, frame, DATA);
    }
    // Nothing below the stack, at its top, or at address 0.
    for hole in [USER_STACK_TOP - USER_STACK_SIZE - PAGE, USER_STACK_TOP, 0] {
        assert!(space.translate(&mut DirectMap, hole).is_none(), "{hole:#x} must not be mapped");
    }
    Ok(())
}

fn destroy(space: &Space) -> u64 {
    assert!(arch::read_cr3() & ADDRESS != space.root, "still on the tables that are about to be freed");
    let freed = space.destroy_user_half(&mut DirectMap, &mut |frame| phys::free(frame));
    phys::free(space.root);
    freed.pages + freed.tables + 1
}

/// Makes room for `slots` more handles: the table gets the pages it lacks,
/// each charged to the process (D-K-22). `Err` if the limit of the class
/// does not allow the handles, or the process cannot pay for the pages and
/// `besides` more bytes, or the kernel has no memory. A page that was added
/// before the kernel ran out stays, charged and empty.
pub fn reserve(process: &mut Process, slots: u32, besides: u64) -> Result<(), NoMemory> {
    let pages = process.handles.pages_for(slots).ok_or(NoMemory)?;
    if !process.account.can_pay(u64::from(pages) * CHARGE_TABLE_PAGE + besides) {
        return Err(NoMemory);
    }
    for _ in 0..pages {
        process.handles.grow()?;
        process.account.charge_bytes(CHARGE_TABLE_PAGE).expect("a charge that was checked");
    }
    Ok(())
}

/// Starts the program that is entry `index` of the image (docs/11 section
/// 8.10). `bootstrap` becomes its first handle, `0x1000`, with `READ` and
/// `WRITE`; the caller takes the end out of the table it came from. Name,
/// class, limit and flags are the entry's, and the new process pays for its
/// own memory. `Err` is the reason for `SPAWN_REFUSED`: then nothing was
/// started and nothing is held.
pub fn spawn(index: u32, bootstrap: End) -> Result<u32, &'static str> {
    let entry = fsobj::entry(index);
    let file = fsobj::data(&entry);
    if state().processes.len() >= MAX_PROCESSES {
        return Err("table");
    }
    let limit = match entry.mem_limit_mib {
        0 => DEFAULT_MEM_LIMIT,
        mib => u64::from(mib) << 20,
    };
    let image = sk_elf::validate(file, &sk_elf::user_policy(limit)).map_err(|reason| reason.as_str())?;
    // The program that draws the screen needs page tables for the
    // framebuffer and buffers of its size: it may hold eight of them, if
    // that is more than its entry says (D-K-35).
    let display = entry.flags & sk_bootfs::FLAG_DISPLAY != 0;
    let limit = if display { limit.max(8 * memory::screen_bytes()) } else { limit };

    let limit_pages = limit / PAGE;
    let mut account = Account::new(limit_pages);
    // The top-level table counts as one of the process's tables.
    account.charge(Kind::Tables, 1).map_err(|_| "memory")?;
    let kernel_root = virt::kernel_space().root;
    let space = Space::with_kernel_half(&mut DirectMap, &mut || phys::alloc(), kernel_root).ok_or("memory")?;
    if load(&space, &mut account, image.segments(), file).is_err() {
        destroy(&space);
        return Err("memory");
    }

    let mut name = [0u8; 16];
    let len = entry.name.len().min(name.len());
    name[..len].copy_from_slice(&entry.name.as_bytes()[..len]);
    let mut digest = [0u8; 8];
    digest.copy_from_slice(&entry.sha256[..8]);

    let state = state();
    let pid = state.processes.len() as u32 + 1;
    let system = entry.class == sk_bootfs::CLASS_SYSTEM;
    let mut process = Process {
        pid,
        name,
        class: entry.class,
        space,
        state: diag::STATE_ALIVE,
        exit_code: 0,
        account,
        limit_pages,
        cpu_ticks: 0,
        start_ms: uptime_ms(),
        handles: Table::new(if system { MAX_HANDLES_SYSTEM } else { MAX_HANDLES_APP }),
        slots: Slots::new(),
        // One second of the timer per window, counted from the start.
        budget: Budget::new(DEBUG_BUDGET_PER_SECOND, timer::HZ, timer::ticks()),
        digest,
        wait: diag::WAIT_NONE,
        critical: entry.flags & sk_bootfs::FLAG_CRITICAL != 0,
        grants_ends: entry.grants_ends(),
    };
    if reserve(&mut process, 1, 0).is_err() {
        destroy(&space);
        return Err("memory");
    }
    // The kernel stack of its thread is the last thing that can be missing.
    let Some(stack) = virt::map_kstack() else {
        destroy(&space);
        return Err("memory");
    };
    let first = process.handles.insert(Object::Channel(bootstrap), rights::READ | rights::WRITE);
    assert!(first == Ok(FIRST_HANDLE), "the bootstrap handle of a new process is {first:?}");
    log!(
        "SK:KERNEL:SPAWN pid={} name={} class={} handles={}",
        pid,
        process.name(),
        if system { "System" } else { "App" },
        process.handles.len()
    );
    state.processes.push(process);
    state.change += 1;
    sched::spawn_user(stack, space.root, pid, &TrapFrame::user_entry(image.entry, USER_STACK_TOP));
    Ok(pid)
}

// ---- End ------------------------------------------------------------------

/// Gives `bytes` of kernel memory back to the process that paid for them. A
/// process that has ended paid with its end.
pub fn credit(pid: u64, bytes: u64) {
    let index = usize::try_from(pid).ok().and_then(|pid| pid.checked_sub(1));
    if let Some(process) = index.and_then(|index| state().processes.get_mut(index)).filter(|p| p.alive()) {
        process.account.credit_bytes(bytes);
    }
}

/// Whether the process has exited, crashed or been ended.
pub fn has_ended(pid: u32) -> bool {
    !process(pid).alive()
}

/// Closes every handle of a process, in slot order. Closing one can end
/// channel ends, which wakes other threads and credits other processes; the
/// table is not held across that.
fn close_handles(pid: u32) {
    let mut slot = 0;
    while let Some((taken, object, _)) = process(pid).handles.take_from(slot) {
        object::close(pid, object);
        slot = taken + 1;
    }
}

/// Call 2.
pub fn exit(pid: u32, code: u32) -> ! {
    log!("SK:KERNEL:EXIT pid={} name={} code={}", pid, process(pid).name(), code as i32);
    process(pid).exit_code = code;
    end(pid, false)
}

/// The first part of every end (docs/11 section 8.10): the process is in
/// its last state, and its handles close in slot order, with all that
/// follows from each. Its thread no longer runs the program.
fn release(pid: u32, ended_as: u32) {
    let process = process(pid);
    process.state = ended_as;
    process.wait = diag::WAIT_NONE;
    if process.budget.pending() != 0 {
        log!("SK:APP:DROPPED pid={} bytes={}", pid, process.budget.pending());
    }
    close_handles(pid);
}

/// The second part: the teardown of docs/10 section 8.3, and then whoever
/// waits for the end is woken. The processor is not on the process's
/// tables, because a freed frame is overwritten at once. The end of a
/// process the system cannot be without stops the kernel. The mappings of
/// `Memory` objects go first, so that the teardown frees no frame of an
/// object (docs/12 section 8.1).
fn reap(pid: u32) {
    memory::unmap_all(pid);
    let process = process(pid);
    let frames = destroy(&process.space);
    assert!(
        frames == process.account.total(),
        "pid {pid} gave back {frames} frames but was charged {}",
        process.account.total()
    );
    process.account = Account::new(0);
    process.handles = Table::new(0);
    log!("SK:KERNEL:REAPED pid={} frames={}", pid, frames);
    state().change += 1;
    object::changed(Object::Process(pid));
    let process = self::process(pid);
    if process.critical {
        panic!("system service lost: {}", process.name());
    }
}

/// Ends the running process.
fn end(pid: u32, crashed: bool) -> ! {
    release(pid, if crashed { diag::STATE_CRASHED } else { diag::STATE_EXITED });
    sched::leave_address_space();
    // SAFETY: the kernel's own address space; the kernel half is the same
    // in both, so the kernel keeps running.
    unsafe { arch::write_cr3(virt::kernel_space().root) };
    reap(pid);
    sched::exit_current()
}

/// Call 21: ends another process, which is then in state `ended`, in the
/// name of `by`. One that has ended already is left as it is.
pub fn kill(pid: u32, by: u32) {
    if has_ended(pid) {
        return;
    }
    // No handle to a process ever reaches that process: it is made for the
    // caller of `process_spawn` and can be neither copied nor sent.
    assert!(sched::current_pid() != Some(pid), "pid {pid} holds a handle to itself");
    object::forget(sched::stop(pid));
    log!("SK:KERNEL:KILLED pid={} name={}", pid, process(pid).name());
    audit::write(diag::AUDIT_ENDED, u64::from(pid), 0, b"", by, reason::NONE);
    release(pid, diag::STATE_ENDED);
    reap(pid);
}

/// A fault that is charged to the running process (docs/10 section 8.2):
/// a record, a line, and the process ends. The kernel carries on.
pub fn crash(frame: &TrapFrame) -> ! {
    let pid = sched::current_pid().expect("a fault from ring 3 without a process");
    let addr = if frame.vector == u64::from(x86::VECTOR_PAGE_FAULT) { arch::read_cr2() } else { 0 };
    let process = process(pid);
    // The registers can hold the program's data. They are kept apart from
    // the summary, and nothing in this milestone can read them.
    let registers = (process.class != sk_bootfs::CLASS_SYSTEM).then_some([
        frame.rax,
        frame.rbx,
        frame.rcx,
        frame.rdx,
        frame.rsi,
        frame.rdi,
        frame.rbp,
        frame.r8,
        frame.r9,
        frame.r10,
        frame.r11,
        frame.r12,
        frame.r13,
        frame.r14,
        frame.r15,
        frame.rip,
        frame.rsp,
        frame.rflags,
    ]);
    let record = Record {
        seq: 0,
        time_ms: uptime_ms(),
        pid: u64::from(pid),
        rip: frame.rip,
        addr,
        error: frame.error,
        vector: frame.vector as u32,
        digest: process.digest,
        name: process.name,
        registers,
    };
    log!(
        "SK:KERNEL:CRASH pid={} name={} vector={} addr={:#x} rip={:#x} error={:#x}",
        pid,
        process.name(),
        frame.vector,
        addr,
        frame.rip,
        frame.error
    );
    audit::write(diag::AUDIT_CRASHED, u64::from(pid), 0, b"", actor::KERNEL, reason::NONE);
    let state = state();
    state.crashes.push(record);
    state.change += 1;
    end(pid, true)
}

/// Once per timer tick: the running process is charged the tick, and the
/// output budgets move on.
pub fn on_tick(now: u64) {
    // SAFETY: one processor, interrupts off.
    let Some(state) = (unsafe { (*STATE.get()).as_mut() }) else {
        return;
    };
    if let Some(pid) = sched::current_pid() {
        state.processes[pid as usize - 1].cpu_ticks += 1;
    }
    for process in state.processes.iter_mut().filter(|p| p.alive()) {
        if let Some(bytes) = process.budget.roll(now) {
            log!("SK:APP:DROPPED pid={} bytes={}", process.pid, bytes);
        }
    }
}

// ---- Diagnostics ------------------------------------------------------------

fn process_record(process: &Process) -> ProcessRecord {
    let counters = process.account.counters();
    ProcessRecord {
        pid: u64::from(process.pid),
        parent: 0,
        start_ms: process.start_ms,
        cpu_ticks: process.cpu_ticks,
        image_pages: counters.image as u32,
        heap_pages: counters.heap as u32,
        stack_pages: counters.stack as u32,
        table_pages: counters.tables as u32,
        shared_pages: process.slots.pages() as u32,
        state: process.state,
        wait_reason: process.wait,
        class: process.class,
        threads: u32::from(process.alive()),
        exit_code: process.exit_code,
        handles: process.handles.len() as u32,
        kernel_kib: process.account.kernel_kib(),
        name: process.name,
    }
}

fn crash_record(record: &Record) -> CrashRecord {
    CrashRecord {
        seq: record.seq,
        time_ms: record.time_ms,
        pid: record.pid,
        rip: record.rip,
        addr: record.addr,
        image_offset: record.rip.checked_sub(USER_IMAGE_FIRST).unwrap_or(diag::NO_IMAGE_OFFSET),
        error: record.error,
        vector: record.vector,
        flags: if record.registers.is_some() { diag::CRASH_HAS_REGISTERS } else { 0 },
        digest: record.digest,
        name: record.name,
    }
}

/// How many handles of each type the process holds.
fn handle_counts(process: &Process) -> HandleCounts {
    let mut counts = [0u16; 12];
    for (_, object, _) in process.handles.entries() {
        counts[object.type_number() as usize - 1] += 1;
    }
    HandleCounts { pid: u64::from(process.pid), counts }
}

fn totals(state: &State) -> Totals {
    Totals {
        change: state.change,
        uptime_ms: uptime_ms(),
        total_pages: phys::total(),
        free_pages: phys::free_count(),
        kernel_pages: heap::pages() + virt::table_pages(),
        processes: state.processes.iter().filter(|p| p.alive()).count() as u32,
        crashes: state.crashes.len() as u32,
    }
}

/// Call 9 (docs/10 section 8.4). Returns the bytes written, always whole
/// records, and the cursor for the next call: 0 when nothing is left.
pub fn diag_read(pid: u32, handle: u64, kind: u64, cursor: u64, buf: u64, len: u64) -> (u64, u64) {
    let failed = |status: Status| (status.as_return(), 0);
    // The checks on a handle, in the order of docs/11 section 8.1: it
    // exists, it names the right kind of object, it carries the right.
    let (object, held_rights) = match syscall::held(pid, handle) {
        Ok(held) => held,
        Err(status) => return failed(status),
    };
    if object != Object::Diag {
        return failed(Status::WrongType);
    }
    if held_rights & rights::INSPECT == 0 {
        return failed(Status::AccessDenied);
    }
    if kind == diag::KIND_CRASH_REGISTERS && held_rights & rights::INSPECT_REGISTERS == 0 {
        return failed(Status::AccessDenied);
    }
    let size = match kind {
        diag::KIND_PROCESSES => ProcessRecord::SIZE,
        diag::KIND_TOTALS => Totals::SIZE,
        diag::KIND_CRASHES => CrashRecord::SIZE,
        diag::KIND_CRASH_REGISTERS => diag::REGISTERS_SIZE,
        diag::KIND_GRANTS => GrantRecord::SIZE,
        diag::KIND_AUDIT_MAIN | diag::KIND_AUDIT_DENIED => AuditRecord::SIZE,
        diag::KIND_HANDLE_COUNTS => HandleCounts::SIZE,
        diag::KIND_SCREEN => ScreenRecord::SIZE,
        _ => return failed(Status::InvalidArgs),
    };
    if len > DIAG_READ_MAX || len < size as u64 {
        return failed(Status::InvalidArgs);
    }
    // The program itself must be able to write the whole buffer.
    let space = process(pid).space;
    if !syscall::can_write(&space, buf, len) {
        return failed(Status::InvalidArgs);
    }

    let room = len as usize / size;
    let mut out = [0u8; DIAG_READ_MAX as usize];
    let (mut used, mut next) = (0, 0);
    let state = state();
    match kind {
        diag::KIND_PROCESSES => {
            for other in state.processes.iter().filter(|p| u64::from(p.pid) >= cursor) {
                if used == room * size {
                    next = u64::from(other.pid);
                    break;
                }
                out[used..used + size].copy_from_slice(&process_record(other).encode());
                used += size;
            }
        }
        diag::KIND_TOTALS => {
            out[..size].copy_from_slice(&totals(state).encode());
            used = size;
        }
        diag::KIND_CRASHES => {
            for record in state.crashes.from(cursor) {
                if used == room * size {
                    next = record.seq;
                    break;
                }
                out[used..used + size].copy_from_slice(&crash_record(record).encode());
                used += size;
            }
        }
        diag::KIND_GRANTS => (used, next) = grant::read(cursor, &mut out[..room * size]),
        diag::KIND_AUDIT_MAIN | diag::KIND_AUDIT_DENIED => {
            (used, next) = audit::read(kind == diag::KIND_AUDIT_DENIED, cursor, &mut out[..room * size]);
        }
        diag::KIND_HANDLE_COUNTS => {
            for other in state.processes.iter().filter(|p| u64::from(p.pid) >= cursor) {
                if used == room * size {
                    next = u64::from(other.pid);
                    break;
                }
                out[used..used + size].copy_from_slice(&handle_counts(other).encode());
                used += size;
            }
        }
        // No record without a framebuffer object.
        diag::KIND_SCREEN => {
            if let Some(record) = memory::screen_record() {
                out[..size].copy_from_slice(&record.encode());
                used = size;
            }
        }
        _ => {
            let Some(registers) = state.crashes.get(cursor).and_then(|record| record.registers) else {
                return failed(Status::InvalidArgs);
            };
            for (i, value) in registers.iter().enumerate() {
                out[8 * i..8 * i + 8].copy_from_slice(&value.to_le_bytes());
            }
            used = size;
        }
    }
    if syscall::copy_out(&space, buf, &out[..used]).is_err() {
        return failed(Status::InvalidArgs);
    }
    (used as u64, next)
}
