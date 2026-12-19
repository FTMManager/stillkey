//! The model link (docs/13 section 8.1): the second serial port, COM2. The
//! bytes it receives go into a ring from the interrupt at vector 0x23, and
//! `link_read` hands them to the program that holds the `Link`; `link_write`
//! sends bytes. The kernel does not look at the bytes. `sk_kcore::linkrx`
//! holds the rule of the ring and of the chip's interrupt; here are the
//! port and the two calls.

use core::sync::atomic::{AtomicBool, Ordering};

use sk_kcore::linkrx::{After, LinkRx};
use sk_kcore::objects::Object;
use sk_serial::{COM2, Port};
use stillkey_abi::rights::{READ, WRITE};
use stillkey_abi::{LINK_IRQ, LINK_PORT, LINK_RING, LINK_VECTOR, LINK_WRITE_MAX, Status, diag, signals};

use crate::arch::Global;
use crate::syscall::{self, Ret, held};
use crate::{log, object, proc, timer};

// The link is COM2.
const _: () = assert!(LINK_PORT == COM2);

/// Whether a port answered at boot.
static PRESENT: AtomicBool = AtomicBool::new(false);
static RX: Global<LinkRx> = Global::new(LinkRx::new());

fn rx() -> &'static mut LinkRx {
    // SAFETY: one processor with interrupts off: no two uses overlap, and
    // no caller keeps the reference across a switch to another thread.
    unsafe { &mut *RX.get() }
}

fn port() -> Port {
    // SAFETY: the kernel runs in ring 0, and 0x2F8 is COM2 on a PC or
    // unoccupied.
    unsafe { Port::new(LINK_PORT) }
}

fn present() -> bool {
    PRESENT.load(Ordering::Relaxed)
}

/// Boot step 19, after the keyboard: the port is programmed as COM1 is, and
/// with an answer its receive interrupt is turned on and line 3 of the 8259
/// is let through. Without one the line stays masked, the boot goes on, and
/// the `Link` object never becomes readable.
pub fn init() {
    if port().init() {
        PRESENT.store(true, Ordering::Relaxed);
        port().enable_receive();
        timer::unmask(LINK_IRQ);
        log!("SK:KERNEL:LINK state=ready irq={} vector={:#x}", LINK_IRQ, LINK_VECTOR);
    } else {
        log!("SK:KERNEL:LINK state=absent");
    }
}

/// Whether a byte waits for a reader.
pub fn readable() -> bool {
    !rx().is_empty()
}

/// Vector 0x23. The chip is read while it has bytes and the ring has room,
/// at most 1,024 bytes an interrupt. With bytes left after that many the
/// chip makes its request again, as the console's does. With a full ring
/// its receive interrupt is turned off and what it holds stays in it: no
/// byte is dropped, and the other side waits. The interrupt is ended
/// whatever was found.
pub fn on_interrupt() {
    let port = port();
    match rx().interrupt(&mut || port.read_byte()) {
        After::Nothing => {}
        After::Rearm => port.rearm_receive(),
        After::Mask => port.receive_interrupt(false),
    }
    timer::end_of_interrupt();
    object::changed(Object::Link);
}

/// Call 29: 1 to min(`cap`, 4096) bytes, in the order they arrived; the
/// call waits while there is none.
pub fn link_read(pid: u32, handle: u64, buf: u64, cap: u64) -> Ret {
    // Each time the call runs again it starts here (D-K-26).
    loop {
        let (object, held_rights) = match held(pid, handle) {
            Ok(held) => held,
            Err(status) => return Ret::status(status),
        };
        if !matches!(object, Object::Link) {
            return Ret::status(Status::WrongType);
        }
        if held_rights & READ == 0 {
            return Ret::status(Status::AccessDenied);
        }
        // The buffer is checked before the wait: a call that cannot take
        // the bytes is refused now, not when the other side sends.
        let most = cap.min(LINK_RING as u64);
        let space = proc::process(pid).space;
        if cap == 0 || !syscall::can_write(&space, buf, most) {
            return Ret::status(Status::InvalidArgs);
        }
        if !present() {
            return Ret::status(Status::NotFound);
        }
        if rx().is_empty() {
            object::block(pid, &[(Object::Link, signals::READABLE)], u64::MAX, diag::WAIT_LINK);
            continue;
        }
        let mut bytes = [0u8; LINK_RING];
        let (count, turn_on) = rx().read(&mut bytes[..most as usize]);
        syscall::copy_out(&space, buf, &bytes[..count]).expect("a buffer that was checked");
        if turn_on {
            // The ring was full and has room again. The chip asks at once
            // if bytes wait in it; the request is served after this call.
            port().receive_interrupt(true);
        }
        return Ret::of(count as u64);
    }
}

/// Call 30: sends `len` bytes, at most 256. Returns how many the port took:
/// `len`, or fewer when it did not take one within its bounded wait.
pub fn link_write(pid: u32, handle: u64, buf: u64, len: u64) -> Ret {
    let (object, held_rights) = match held(pid, handle) {
        Ok(held) => held,
        Err(status) => return Ret::status(status),
    };
    if !matches!(object, Object::Link) {
        return Ret::status(Status::WrongType);
    }
    if held_rights & WRITE == 0 {
        return Ret::status(Status::AccessDenied);
    }
    let space = proc::process(pid).space;
    if len == 0 || len > LINK_WRITE_MAX || !syscall::can_read(&space, buf, len) {
        return Ret::status(Status::InvalidArgs);
    }
    if !present() {
        return Ret::status(Status::NotFound);
    }
    let mut bytes = [0u8; LINK_WRITE_MAX as usize];
    let bytes = &mut bytes[..len as usize];
    syscall::copy_in(&space, buf, bytes).expect("a buffer that was checked");
    let port = port();
    // A byte the port does not take ends the call with the count so far.
    let sent = bytes.iter().take_while(|&&byte| port.write_byte(byte)).count();
    Ret::of(sent as u64)
}
