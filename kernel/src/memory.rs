//! `Memory` objects (docs/12 sections 8.1 and 8.4): calls 23, 24 and 28,
//! the framebuffer as an object, and what the end of a process does with
//! its mappings. `sk_kcore::memory` holds the rules; here are the one
//! store, the frames and the page tables.

use sk_kcore::account::Kind;
use sk_kcore::memory::{Mapped, Memories, Slots};
use sk_kcore::objects::{Object, Ref};
use sk_kcore::paging::{Flags, MapError, PAGE};
use stillkey_abi::diag::{self, ScreenRecord};
use stillkey_abi::{FRAMEBUFFER_MAX, MAP_READ, MAP_WRITE, MEMORY_MAX, Status, memory_charge, rights};
use stillkey_bootinfo::{FB_FORMAT_RGBX, Framebuffer};

use crate::arch::{self, Global};
use crate::syscall::{self, Ret};
use crate::virt::DirectMap;
use crate::{fbcon, log, object, phys, proc, sched, timer};

static MEMORIES: Global<Memories> = Global::new(Memories::new());

/// The framebuffer as an object.
struct Screen {
    at: Ref,
    fb: Framebuffer,
    /// A program has mapped it: the kernel's console no longer draws (D-K-34).
    handed_over: bool,
}

static SCREEN: Global<Option<Screen>> = Global::new(None);

/// Every `Memory` object. One processor with interrupts off: no two uses
/// overlap, and no caller keeps the reference across a switch to another
/// thread.
fn memories() -> &'static mut Memories {
    // SAFETY: see above.
    unsafe { &mut *MEMORIES.get() }
}

fn screen() -> Option<&'static mut Screen> {
    // SAFETY: as `memories`.
    unsafe { (*SCREEN.get()).as_mut() }
}

/// How many objects there are.
pub fn count() -> usize {
    memories().len()
}

// ---- The framebuffer ----------------------------------------------------------

/// Makes the framebuffer an object, for the kernel's message to `init`:
/// one reference, which the handle in that message holds. Without a
/// framebuffer, or with one above `FRAMEBUFFER_MAX`, there is no object, and
/// the screen stays the kernel's (D-K-35).
pub fn init(fb: Option<Framebuffer>) -> Option<Object> {
    let reason = match fb {
        None => "none",
        Some(fb) if fb.size > FRAMEBUFFER_MAX => "too-large",
        Some(fb) => {
            let at =
                memories().device(fb.phys_base, fb.size.div_ceil(PAGE)).expect("no memory for the framebuffer object");
            // SAFETY: one processor, interrupts off; set once.
            unsafe { *SCREEN.get() = Some(Screen { at, fb, handed_over: false }) };
            return Some(Object::Memory(at));
        }
    };
    log!("SK:KERNEL:FB owner=kernel reason={}", reason);
    None
}

/// The bytes of the buffer behind the framebuffer object; 0 without one.
pub fn screen_bytes() -> u64 {
    screen().map_or(0, |screen| screen.fb.size)
}

/// What `Diag` kind 9 shows: the mode of the framebuffer object, while
/// there is one.
pub fn screen_record() -> Option<ScreenRecord> {
    let screen = screen()?;
    memories().pages(screen.at)?;
    let fb = &screen.fb;
    Some(ScreenRecord {
        width: fb.width,
        height: fb.height,
        stride: fb.stride_pixels * 4,
        format: if fb.format == FB_FORMAT_RGBX { diag::SCREEN_RGBX } else { diag::SCREEN_BGRX },
        size: fb.size,
    })
}

// ---- References ---------------------------------------------------------------

/// A second handle to the object was made.
pub fn retained(at: Ref) {
    memories().retain(at);
}

/// One reference to the object is gone: a handle was closed, a message that
/// carried it was discarded, or a mapping was taken away. With the last one
/// its frames are free again and its maker, if it still lives, has the
/// charge back.
pub fn released(at: Ref) {
    if let Some(freed) = memories().release(at) {
        for &frame in &freed.frames {
            phys::free(frame);
        }
        proc::credit(freed.maker, freed.charge);
    }
}

// ---- Call 23 ------------------------------------------------------------------

/// What one step of backing left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Every page has its frame.
    Whole,
    /// Pages are still without one.
    More,
    /// The machine has no frame: the handle is closed, and nothing is left.
    Failed,
}

/// A new object of `pages` pages for process `pid`, charged to it, with its
/// handle in the table and no frame yet. `Err`: nothing was made.
pub fn open(pid: u32, pages: u64) -> Result<u32, Status> {
    let process = proc::process(pid);
    let charge = memory_charge(pages);
    proc::reserve(process, 1, charge).map_err(|_| Status::NoMemory)?;
    let at = memories().create(pages, u64::from(pid)).map_err(|_| Status::NoMemory)?;
    process.account.charge_bytes(charge).expect("a charge that was checked");
    let mut held = rights::MAP | rights::READ | rights::WRITE | rights::DUPLICATE;
    // What an app makes stays with it (D-K-32).
    if process.class == sk_bootfs::CLASS_SYSTEM {
        held |= rights::TRANSFER;
    }
    Ok(process.handles.insert(Object::Memory(at), held).expect("a slot that was reserved"))
}

/// Gives the object behind `handle` the frames of one step, at most
/// `MEMORY_STEP` (D-K-30). The handle is looked up each time: between two
/// steps the caller waited.
pub fn advance(pid: u32, handle: u32) -> Step {
    let Ok((Object::Memory(at), _)) = proc::process(pid).handles.get(handle) else {
        return Step::Failed;
    };
    for _ in 0..memories().step(at) {
        let Some(frame) = phys::alloc() else {
            // Closing the handle frees what was backed and gives the charge
            // back.
            let (object, _) = proc::process(pid).handles.remove(handle).expect("a handle that was just read");
            object::close(pid, object);
            return Step::Failed;
        };
        memories().back(at, frame);
    }
    if memories().is_whole(at) { Step::Whole } else { Step::More }
}

/// Call 23: a handle to a zeroed object of `len` bytes, rounded up to whole
/// pages. The object is in the caller's table before it has a frame, so a
/// caller that is ended in the middle leaves nothing behind.
pub fn memory_create(pid: u32, len: u64) -> Ret {
    if len == 0 || len > MEMORY_MAX {
        return Ret::status(Status::InvalidArgs);
    }
    let handle = match open(pid, len.div_ceil(PAGE)) {
        Ok(handle) => handle,
        Err(status) => return Ret::status(status),
    };
    loop {
        match advance(pid, handle) {
            Step::Whole => return Ret::of(u64::from(handle)),
            Step::Failed => return Ret::status(Status::NoMemory),
            Step::More => {
                proc::process(pid).wait = diag::WAIT_SLEEP;
                sched::sleep_current(timer::ticks().saturating_add(1));
                proc::process(pid).wait = diag::WAIT_NONE;
            }
        }
    }
}

// ---- Calls 24 and 28 ----------------------------------------------------------

/// Maps the whole object behind `handle` into the lowest free slot of the
/// caller. The page tables the mapping needs are the caller's, and stay
/// when the mapping goes. `Err`: nothing is mapped.
pub fn map(pid: u32, handle: u64, flags: u64) -> Result<u64, Status> {
    let (object, held) = syscall::held(pid, handle)?;
    let Object::Memory(at) = object else {
        return Err(Status::WrongType);
    };
    if held & rights::MAP == 0 || held & rights::READ == 0 {
        return Err(Status::AccessDenied);
    }
    let writable = match flags {
        MAP_READ => false,
        flags if flags == MAP_READ | MAP_WRITE => true,
        _ => return Err(Status::InvalidArgs),
    };
    if writable && held & rights::WRITE == 0 {
        return Err(Status::AccessDenied);
    }
    // An object that is still being backed: only its maker holds it, and its
    // maker is inside `memory_create`.
    let pages = match memories().pages(at) {
        Some(pages) if memories().is_whole(at) => pages,
        _ => return Err(Status::InvalidArgs),
    };
    let process = proc::process(pid);
    let Some(slot) = process.slots.free() else {
        return Err(Status::NoMemory);
    };
    let base = Slots::base(slot);
    let space = process.space;
    // Never executable, whatever was asked.
    let page_flags = Flags { writable, user: true, no_execute: true, cache_disable: false };
    for page in 0..pages {
        let frame = memories().frame(at, page).expect("a whole object has every frame");
        let account = &mut process.account;
        let mut table = || {
            let frame = phys::alloc()?;
            if account.charge(Kind::Tables, 1).is_err() {
                phys::free(frame);
                return None;
            }
            Some(frame)
        };
        match space.map_4k(&mut DirectMap, &mut table, base + page * PAGE, frame, page_flags) {
            Ok(()) => {}
            Err(MapError::NoMemory) => {
                for done in 0..page {
                    space.unmap_4k(&mut DirectMap, base + done * PAGE);
                    arch::invlpg(base + done * PAGE);
                }
                return Err(Status::NoMemory);
            }
            Err(why) => panic!("mapping slot {slot} of pid {pid}: {why:?}"),
        }
    }
    memories().retain(at);
    process.slots.put(slot, Mapped { memory: at, pages });
    if let Some(screen) = screen().filter(|screen| screen.at == at && !screen.handed_over) {
        screen.handed_over = true;
        fbcon::stop();
        log!("SK:KERNEL:FB owner=user pid={}", pid);
    }
    Ok(base)
}

/// Call 24.
pub fn memory_map(pid: u32, handle: u64, flags: u64) -> Ret {
    match map(pid, handle, flags) {
        Ok(addr) => Ret::of(addr),
        Err(status) => Ret::status(status),
    }
}

/// Takes the mapping in `slot` out of the process: its pages leave the
/// address space, and the object has one reference fewer.
fn unmap_slot(pid: u32, slot: usize) {
    let process = proc::process(pid);
    let mapped = process.slots.take(slot).expect("a slot that holds a mapping");
    let space = process.space;
    let base = Slots::base(slot);
    for page in 0..mapped.pages {
        space.unmap_4k(&mut DirectMap, base + page * PAGE).expect("a page of a mapping that is not mapped");
        arch::invlpg(base + page * PAGE);
    }
    released(mapped.memory);
}

/// Call 28: `addr` and `len` must be exactly one mapping.
pub fn memory_unmap(pid: u32, addr: u64, len: u64) -> Ret {
    let Some(slot) = proc::process(pid).slots.find(addr, len) else {
        return Ret::status(Status::InvalidArgs);
    };
    unmap_slot(pid, slot);
    Ret::status(Status::Ok)
}

/// The end of a process: it gives up every mapping, each as `memory_unmap`
/// would, before its address space is torn down, so that no frame of an
/// object is freed as part of an address space.
pub fn unmap_all(pid: u32) {
    while let Some(slot) = proc::process(pid).slots.first() {
        unmap_slot(pid, slot);
    }
}
