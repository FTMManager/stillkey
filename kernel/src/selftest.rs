//! The kernel's tests of its own mappings (docs/10 section 7, step 14):
//! `test=kwrite_text` and `test=kexec_data`. Each must end in a page fault
//! taken by the kernel itself.

use crate::arch::Global;
use crate::{has_option, log, virt};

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
