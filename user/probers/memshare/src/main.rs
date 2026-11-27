//! Probe `memshare` (docs/12 sections 8.1 and 8.4): makes a `Memory` object,
//! maps it, writes, unmaps, maps it twice, and tries every refusal of calls
//! 23, 24 and 28 that ring 3 can reach. Its last act is a write to a page it
//! mapped read-only, which must end it, with handles and mappings still open.

#![no_std]
#![no_main]

use core::ptr::{copy_nonoverlapping, read_volatile, write_volatile};

use libstill::abi::rights::{MAP, READ, WRITE};
use libstill::abi::{
    DEADLINE_NOW, FIRST_HANDLE, HandleItem, MAP_READ, MAP_WRITE, MAPPINGS_MAX, MEMORY_MAX, MEMORY_STEP, PAGE_SIZE,
    SYS_WAIT_MANY, Status, USER_HEAP_BASE, USER_SHARED_BASE, USER_SHARED_SLOT, WaitItem, signals,
};
use libstill::{
    channel_write, debug_write, handle_close, handle_duplicate, mem_free, memory_create, memory_map, memory_unmap, out,
    syscall,
};

libstill::entry!(main);

/// Two steps of backing and one byte: the call waits twice, and the object
/// has 513 pages.
const LEN: u64 = 2 * MEMORY_STEP + 1;
const PAGES: u64 = LEN.div_ceil(PAGE_SIZE);
const BOTH: u64 = MAP_READ | MAP_WRITE;
/// An object this large fits a program's limit once, and not beside the
/// charge of another.
const LARGE: u64 = 14 << 20;
/// Where the marks go: the first byte, the first of the second megabyte and
/// the last byte of the last page.
const MARKS: [(u64, u8); 3] = [(0, 0x5A), (MEMORY_STEP, 0xA5), (PAGES * PAGE_SIZE - 1, 0x3C)];

fn name<T>(result: Result<T, Status>) -> &'static str {
    match result {
        Ok(_) => "OK",
        Err(status) => status.name(),
    }
}

fn yes(holds: bool) -> &'static str {
    if holds { "yes" } else { "no" }
}

/// Where the mapping in `slot` starts.
fn base(slot: u64) -> *mut u8 {
    (USER_SHARED_BASE + slot * USER_SHARED_SLOT) as *mut u8
}

/// Writes the marks through a writable mapping of the object of `LEN` bytes.
fn mark(mapping: *mut u8) {
    for (at, byte) in MARKS {
        // SAFETY: `mapping` starts a writable mapping of `PAGES` pages, and
        // every mark lies inside it.
        unsafe { write_volatile(mapping.add(at as usize), byte) };
    }
}

/// Whether the marks are read through a mapping of that object.
fn marked(mapping: *const u8) -> bool {
    // SAFETY: `mapping` starts a mapping of `PAGES` pages, and every mark
    // lies inside it.
    MARKS.iter().all(|&(at, byte)| unsafe { read_volatile(mapping.add(at as usize)) } == byte)
}

/// `wait_many` on one item that lies at `addr`: the kernel reads the item
/// and writes into it. Returns the name of the result.
fn wait_at(addr: *mut u8) -> &'static str {
    let ret = syscall(SYS_WAIT_MANY, [addr as u64, 1, DEADLINE_NOW, 0, 0]).0;
    Status::of_return(ret).map_or("UNKNOWN", |status| status.name())
}

fn main() -> i32 {
    // ---- Call 23 ----
    let len0 = name(memory_create(0));
    let big = name(memory_create(MEMORY_MAX + 1));
    // The charge for 16 MiB is more than the 16 MiB a program may hold.
    let limit = name(memory_create(MEMORY_MAX));
    let made = memory_create(LEN);
    out!("memshare create len0={} big={} limit={} made={}", len0, big, limit, name(made));
    let Ok(memory) = made else {
        return 1;
    };

    // ---- Call 24: a mapping is zeroed and can be written ----
    let Ok(first) = memory_map(memory, BOTH) else {
        out!("memshare map failed");
        return 1;
    };
    // SAFETY: `first` starts a mapping of `PAGES` pages, which the kernel
    // aligned to a page.
    let zero =
        (0..PAGES * PAGE_SIZE / 8).all(|word| unsafe { read_volatile(first.cast::<u64>().add(word as usize)) } == 0);
    mark(first);
    out!("memshare map first={:#x} zero={} write={}", first as u64, yes(zero), yes(marked(first)));

    // ---- A second mapping of the same object lies in the next slot ----
    let Ok(second) = memory_map(memory, MAP_READ) else {
        out!("memshare twice failed");
        return 1;
    };
    out!("memshare twice second={:#x} seen={}", second as u64, yes(marked(second)));

    // ---- Call 28; the lowest free slot is used again ----
    let unmap = memory_unmap(first, LEN).name();
    let Ok(again) = memory_map(memory, BOTH) else {
        out!("memshare remap failed");
        return 1;
    };
    out!("memshare remap unmap={} again={:#x} kept={}", unmap, again as u64, yes(marked(again)));

    // ---- The refusals of call 24. The type is checked before the flags ----
    out!(
        "memshare refused handle={} type={} flags0={} flags2={} flags7={}",
        name(memory_map(0, BOTH)),
        name(memory_map(FIRST_HANDLE, 0)),
        name(memory_map(memory, 0)),
        name(memory_map(memory, MAP_WRITE)),
        name(memory_map(memory, 7))
    );
    let copy = |rights| handle_duplicate(memory, rights);
    let (Ok(nomap), Ok(noread), Ok(nowrite)) = (copy(READ | WRITE), copy(MAP | WRITE), copy(MAP | READ)) else {
        out!("memshare duplicate failed");
        return 1;
    };
    // A right that is missing is found before a wrong argument.
    out!(
        "memshare rights nomap={} noread={} nowrite={} order={} readonly={}",
        name(memory_map(nomap, BOTH)),
        name(memory_map(noread, BOTH)),
        name(memory_map(nowrite, BOTH)),
        name(memory_map(nomap, 0)),
        name(memory_map(nowrite, MAP_READ))
    );

    // ---- All 32 slots ----
    let mut mapped = 3;
    let next = loop {
        match memory_map(memory, MAP_READ) {
            Ok(_) if mapped < 2 * MAPPINGS_MAX => mapped += 1,
            Ok(_) => break "OK",
            Err(status) => break status.name(),
        }
    };
    out!("memshare slots mapped={} next={}", mapped, next);

    // ---- The refusals of call 28 ----
    let last = base(MAPPINGS_MAX as u64 - 1);
    out!(
        "memshare unmap base={} short={} long={} zero={} heap={} free={} last={} twice={}",
        memory_unmap(again.wrapping_add(PAGE_SIZE as usize), LEN).name(),
        memory_unmap(again, LEN - 1).name(),
        memory_unmap(again, LEN + PAGE_SIZE).name(),
        memory_unmap(again, 0).name(),
        memory_unmap(USER_HEAP_BASE as *mut u8, LEN).name(),
        mem_free(again, PAGE_SIZE).name(),
        memory_unmap(last, LEN).name(),
        memory_unmap(last, LEN).name()
    );

    // ---- A program's own object cannot leave it (D-K-32) ----
    let item = HandleItem { handle: memory, rights: MAP | READ };
    out!("memshare transfer status={}", channel_write(FIRST_HANDLE, &[0], &[item]).name());

    // ---- Closing every handle unmaps nothing: a mapping keeps the object ----
    let closed = [memory, nomap, noread, nowrite].iter().all(|&handle| handle_close(handle) == Status::Ok);
    // SAFETY: `again` and `second` each start a mapping of the object, the
    // first of them writable.
    let alive = unsafe {
        write_volatile(again.add(1), 0x77);
        read_volatile(second.add(1)) == 0x77
    };
    out!("memshare closed handles={} alive={}", if closed { "OK" } else { "FAILED" }, yes(alive && marked(second)));

    // ---- With its last mapping the object is freed, and its charge is back:
    // only then does a large object fit, and after it another ----
    let unmapped = (0..MAPPINGS_MAX as u64 - 1).filter(|&slot| memory_unmap(base(slot), LEN) == Status::Ok).count();
    let large = memory_create(LARGE);
    if let Ok(handle) = large {
        handle_close(handle);
    }
    out!("memshare charge unmapped={} first={} second={}", unmapped, name(large), name(memory_create(LARGE)));

    // ---- The kernel copies from a mapping, and to one that can be written ----
    let Ok(small) = memory_create(1) else {
        out!("memshare small failed");
        return 1;
    };
    let (Ok(writable), Ok(readonly)) = (memory_map(small, BOTH), memory_map(small, MAP_READ)) else {
        out!("memshare small map failed");
        return 1;
    };
    let waited = WaitItem { handle: FIRST_HANDLE, signals: signals::READABLE, observed: 0 }.encode();
    const TEXT: &[u8] = b"memshare sysbuf from=mapping";
    // SAFETY: `writable` starts a writable page; the item lies at its start
    // and the text 64 bytes in, and both end inside the page.
    unsafe {
        copy_nonoverlapping(waited.as_ptr(), writable, waited.len());
        copy_nonoverlapping(TEXT.as_ptr(), writable.add(64), TEXT.len());
    }
    out!("memshare copy readonly={} writable={}", wait_at(readonly), wait_at(writable));
    // SAFETY: `readonly` maps the same page, where the text was just written;
    // nothing changes it while the slice lives.
    debug_write(unsafe { core::slice::from_raw_parts(readonly.add(64), TEXT.len()) });

    // ---- A page mapped read-only is not written ----
    out!("memshare readonly addr={:#x}", readonly as u64);
    // SAFETY: none is claimed: the write is the probe, and the kernel must
    // end the program here.
    unsafe { write_volatile(readonly, 1) };
    out!("memshare survived");
    1
}
