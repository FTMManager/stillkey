//! The kernel's tests of its own mappings (docs/10 section 7, step 14):
//! `test=kwrite_text` and `test=kexec_data`. Each must end in a page fault
//! taken by the kernel itself. And `check=frames` (docs/11 section 10;
//! docs/12 section 11): the kernel with too few frames, which must refuse
//! and go on.

use sk_bootfs::Opened;
use sk_kcore::paging::PAGE;
use sk_kcore::{HEAP_BASE, KSTACK_SIZE};
use stillkey_abi::{MAP_READ, Status};

use crate::arch::Global;
use crate::memory::{self, Step};
use crate::{fsobj, has_option, heap, log, object, phys, proc, virt};

/// A byte of data that is also a `ret` instruction. `test=kexec_data` calls
/// it: data must not run.
static RET_IN_DATA: Global<[u8; 16]> = Global::new([0xC3; 16]);

pub fn run(cmdline: &[u8]) {
    if has_option(cmdline, b"test=kwrite_text") {
        let addr = virt::text_start();
        log!("SK:KERNEL:SELFTEST name=kwrite_text addr={:#x}", addr);
        // SAFETY: none is claimed: the write must fault, because the
        // kernel's code is mapped read-only and `CR0.WP` is set.
        unsafe { (addr as *mut u8).write_volatile(0x90) };
        panic!("the kernel wrote to its own code");
    }
    if has_option(cmdline, b"test=kexec_data") {
        let addr = RET_IN_DATA.get() as u64;
        log!("SK:KERNEL:SELFTEST name=kexec_data addr={:#x}", addr);
        // SAFETY: none is claimed: the call must fault, because data is
        // mapped no-execute and `EFER.NXE` is set.
        let call: extern "C" fn() = unsafe { core::mem::transmute(addr) };
        call();
        panic!("the kernel executed its own data");
    }
}

/// Free frames taken out of the allocator, in a list through the frames
/// themselves.
struct Hoard {
    head: u64,
    len: u64,
}

/// No frame has this address.
const NONE: u64 = u64::MAX;

impl Hoard {
    /// Takes frames or gives them back until exactly `count` are free, or
    /// all it has are given back.
    fn leave(&mut self, count: u64) {
        while phys::free_count() > count {
            let Some(frame) = phys::alloc() else {
                break;
            };
            // SAFETY: the frame is free memory that this list alone holds,
            // and the direct map covers it.
            unsafe { phys::direct(frame).cast::<u64>().write(self.head) };
            self.head = frame;
            self.len += 1;
        }
        while phys::free_count() < count && self.head != NONE {
            let frame = self.head;
            // SAFETY: as above; the word was written when the frame was taken.
            self.head = unsafe { phys::direct(frame).cast::<u64>().read() };
            self.len -= 1;
            phys::free(frame);
        }
    }

    /// Frames the list holds, frames that are free, and frames the kernel
    /// keeps once it has them: the pages of its heap and its page tables. A
    /// refusal leaves the sum as it was.
    fn sum(&self) -> u64 {
        self.len + phys::free_count() + heap::pages() + virt::table_pages()
    }
}

/// `check=frames`: three things the kernel does for a system call when
/// memory is short. A page of the heap for which no page table can be made,
/// a kernel stack, and the start of a program must each be refused with
/// every frame given back; none may stop the kernel (docs/04 section 2).
/// Runs when `init` has been started and nothing has run yet.
pub fn frames(cmdline: &[u8]) {
    if !has_option(cmdline, b"check=frames") {
        return;
    }
    let Some(Opened::File(index)) = fsobj::image().open("", "bin/hello") else {
        panic!("bin/hello is not in BOOTFS.IMG");
    };
    let (near, far) = object::channels().create(0).expect("no memory for a channel");
    let mut hoard = Hoard { head: NONE, len: 0 };
    hoard.leave(0);
    let all = hoard.sum();
    let word = |refused: bool| if refused { "refused" } else { "WRONG" };

    // One free frame, and a page of the heap far from every page table: the
    // page takes the frame, and there is none for a table.
    hoard.leave(1);
    let far_page = HEAP_BASE + heap::WINDOW - PAGE;
    let heap = !virt::map_heap_page(far_page) && phys::free_count() == 1 && hoard.sum() == all;

    // One frame too few for the pages of a kernel stack.
    hoard.leave(KSTACK_SIZE / PAGE - 1);
    let stacks = virt::kstacks();
    let stack = virt::map_kstack().is_none() && virt::kstacks() == stacks && hoard.sum() == all;

    // A program is started with no free frame, with one, with two, until it
    // starts. Each refusal leaves no process and no frame behind.
    let started = proc::started_count();
    let (mut tries, mut refused) = (0u64, true);
    let pid = loop {
        hoard.leave(tries);
        match proc::spawn(index as u32, near) {
            Ok(pid) => break pid,
            Err("memory") if hoard.head != NONE => {
                refused &= proc::started_count() == started && hoard.sum() == all;
                tries += 1;
            }
            Err(why) => panic!("the program was not started: {why}"),
        }
    };
    hoard.leave(u64::MAX);
    // The program's bootstrap channel has no other end.
    object::channels().release(far, &mut |_| {});
    log!(
        "SK:KERNEL:SELFTEST name=frames heap={} stack={} spawn={} tries={} pid={}",
        word(heap),
        word(stack),
        word(refused && tries > 0),
        tries,
        pid
    );

    // The same for a `Memory` object, in the name of the program just
    // started: the frames run out while the object is backed, and a mapping
    // finds no frame for a page table (docs/12 section 8.4). Each leaves
    // nothing behind.
    let objects = memory::count();
    let handle = memory::open(pid, 4).expect("no room for an object of four pages");
    hoard.leave(3);
    let all = hoard.sum();
    let create = memory::advance(pid, handle) == Step::Failed
        && phys::free_count() == 3
        && hoard.sum() == all
        && memory::count() == objects
        && proc::process(pid).handles.get(handle).is_err();

    hoard.leave(u64::MAX);
    let handle = memory::open(pid, 1).expect("no room for an object of one page");
    assert!(memory::advance(pid, handle) == Step::Whole, "one page, with every frame free");
    hoard.leave(0);
    let all = hoard.sum();
    let map = memory::map(pid, u64::from(handle), MAP_READ) == Err(Status::NoMemory)
        && proc::process(pid).slots.pages() == 0
        && hoard.sum() == all;
    hoard.leave(u64::MAX);
    let (object, _) = proc::process(pid).handles.remove(handle).expect("the handle of the object");
    object::close(pid, object);
    assert!(memory::count() == objects, "the object outlived its handle");
    log!("SK:KERNEL:SELFTEST name=memory create={} map={}", word(create), word(map));
}
