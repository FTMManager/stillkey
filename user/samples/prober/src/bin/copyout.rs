//! Probe `copyout` (docs/11 section 9): has the kernel copy a message into
//! the program's own text, which the program may not write, once plainly
//! and once with `EFLAGS.AC` set. Both must fail, and the message must
//! still be there for a buffer the program may write.

#![no_std]
#![no_main]

use core::arch::asm;

use libstill::abi::{DEADLINE_NOW, SYS_CHANNEL_READ, Status, signals};
use libstill::{channel_create, channel_read, channel_write, out, syscall, wait};

libstill::entry!(main);

const SENT: [u8; 16] = *b"copy-out probe 1";

fn name(ret: u64) -> &'static str {
    Status::of_return(ret).map_or("UNKNOWN", |status| status.name())
}

/// `channel_read` of at most 16 bytes to `addr`. Returns `RAX`.
fn read(end: u32, addr: u64, handles: &mut [u32; 1]) -> u64 {
    syscall(SYS_CHANNEL_READ, [u64::from(end), addr, SENT.len() as u64, handles.as_mut_ptr() as u64, 1]).0
}

/// The same call with `EFLAGS.AC` (bit 18) set at the `int 0x80`.
fn read_with_ac(end: u32, addr: u64, handles: &mut [u32; 1]) -> u64 {
    let ret: u64;
    // SAFETY: ring 3 may set and clear AC. The flag is cleared again before
    // any other code of this program runs. The rest is `libstill::syscall`:
    // the kernel takes its arguments from these registers and returns here.
    unsafe {
        asm!(
            "pushfq",
            "or qword ptr [rsp], 0x40000",
            "popfq",
            "int 0x80",
            "pushfq",
            "and qword ptr [rsp], -0x40001",
            "popfq",
            inlateout("rax") SYS_CHANNEL_READ => ret,
            in("rdi") u64::from(end),
            in("rsi") addr,
            inlateout("rdx") SENT.len() as u64 => _,
            in("r10") handles.as_mut_ptr() as u64,
            in("r8") 1u64,
            lateout("rcx") _,
            lateout("r11") _,
        );
    }
    ret
}

fn main() -> i32 {
    let Ok((near, far)) = channel_create() else {
        return 1;
    };
    if channel_write(near, &SENT, &[]) != Status::Ok {
        return 1;
    }
    // A page of this program's text: mapped for it, but not to be written.
    let text = main as fn() -> i32 as usize as u64;
    let mut handles = [0u32; 1];
    let plain = name(read(far, text, &mut handles));
    let ac = name(read_with_ac(far, text, &mut handles));
    // A refused copy must not have taken the message.
    let mut data = [0u8; 16];
    let got = match wait(far, signals::READABLE, DEADLINE_NOW) {
        Ok(_) => channel_read(far, &mut data, &mut handles).map_err(|failed| failed.status),
        Err(status) => Err(status),
    };
    match got {
        Ok((len, _)) if data == SENT => out!("PROBE copyout text={} ac={} data={}", plain, ac, len),
        Ok(_) => out!("PROBE copyout text={} ac={} data=CHANGED", plain, ac),
        Err(status) => out!("PROBE copyout text={} ac={} data={}", plain, ac, status.name()),
    }
    0
}
