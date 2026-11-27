//! What a person types (docs/11 sections 7 and 8.12). The bytes COM1
//! receives go into a ring from the interrupt at vector 0x24, and
//! `console_read` hands them to the program that holds the `Console`. The
//! kernel echoes nothing.

use sk_kcore::objects::Object;
use sk_kcore::rxring::Ring;
use stillkey_abi::rights::READ;
use stillkey_abi::{CONSOLE_IRQ, CONSOLE_RING, CONSOLE_VECTOR, Status, diag, signals};

use crate::arch::Global;
use crate::syscall::{self, Ret, held};
use crate::{log, object, proc, timer};

/// The bytes the chip is asked for in one interrupt. Its FIFO holds 16; a
/// line that never runs dry must not keep the kernel in the handler.
const DRAIN_LIMIT: usize = 1024;

static RING: Global<Ring> = Global::new(Ring::new());

fn ring() -> &'static mut Ring {
    // SAFETY: one processor with interrupts off: no two uses overlap, and
    // no caller keeps the reference across a switch to another thread.
    unsafe { &mut *RING.get() }
}

/// Boot step 2: COM1 raises line 4 of the 8259 for the bytes that arrive.
/// Without a port there is nothing to read, and nothing is enabled.
pub fn init() {
    if !log::present() {
        log!("SK:KERNEL:CONSOLE off");
        return;
    }
    log::enable_receive();
    timer::unmask(CONSOLE_IRQ);
    log!("SK:KERNEL:CONSOLE irq={} vector={:#x}", CONSOLE_IRQ, CONSOLE_VECTOR);
}

/// Whether a byte waits for a reader.
pub fn readable() -> bool {
    !ring().is_empty()
}

/// Vector 0x24. The 8259 sees the edges of the line only, so the chip is
/// read until it has nothing more: a byte left in it would never be
/// announced. A byte that finds the ring full is read all the same, and
/// dropped.
pub fn on_interrupt() {
    let mut left = DRAIN_LIMIT;
    while let Some(byte) = log::read_byte() {
        ring().push(byte);
        left -= 1;
        if left == 0 {
            // Bytes may still wait. The chip takes its request back and
            // makes it again: a new edge, served after this one ends.
            log::rearm_receive();
            break;
        }
    }
    timer::end_of_interrupt();
    object::changed(Object::Console);
}

/// Call 27: 1 to min(`cap`, 256) bytes, in the order they arrived; the call
/// waits while there is none.
pub fn console_read(pid: u32, handle: u64, buf: u64, cap: u64) -> Ret {
    // Each time the call runs again it starts here (D-K-26).
    loop {
        let (object, held_rights) = match held(pid, handle) {
            Ok(held) => held,
            Err(status) => return Ret::status(status),
        };
        if !matches!(object, Object::Console) {
            return Ret::status(Status::WrongType);
        }
        if held_rights & READ == 0 {
            return Ret::status(Status::AccessDenied);
        }
        // The buffer is checked before the wait: a call that cannot take
        // the bytes is refused now, not when somebody types.
        let most = cap.min(CONSOLE_RING as u64);
        let space = proc::process(pid).space;
        if cap == 0 || !syscall::can_write(&space, buf, most) {
            return Ret::status(Status::InvalidArgs);
        }
        if ring().is_empty() {
            object::block(pid, &[(Object::Console, signals::READABLE)], u64::MAX, diag::WAIT_CONSOLE);
            continue;
        }
        let mut bytes = [0u8; CONSOLE_RING];
        let count = ring().len().min(most as usize);
        for slot in &mut bytes[..count] {
            *slot = ring().pop().expect("a byte that was counted");
        }
        syscall::copy_out(&space, buf, &bytes[..count]).expect("a buffer that was checked");
        return Ret::of(count as u64);
    }
}
