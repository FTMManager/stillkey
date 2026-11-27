//! The keyboard (docs/12 section 8.2, docs/03 section 5.6). The kernel
//! starts the controller, keeps the scan-code bytes that IRQ 1 delivers in a
//! ring, and `input_read` hands them to the program that holds the `Input`.
//! What a byte means is that program's business (D-K-33). `sk_kcore::ps2`
//! holds the rules; here are the ports, the ring and the call.

use sk_kcore::objects::Object;
use sk_kcore::ps2::{self, Ports, Taken};
use sk_kcore::rxring::Ring;
use stillkey_abi::rights::READ;
use stillkey_abi::{CONSOLE_RING, INPUT_IRQ, INPUT_RING, INPUT_VECTOR, Status, diag, signals};

use crate::arch::{Global, inb, outb};
use crate::syscall::{self, Ret, held};
use crate::{log, object, proc, timer};

// The keyboard's ring is the type of the console's ring.
const _: () = assert!(INPUT_RING == CONSOLE_RING);

const DATA: u16 = 0x60;
const CONTROL: u16 = 0x64;

static RING: Global<Ring> = Global::new(Ring::new());

fn ring() -> &'static mut Ring {
    // SAFETY: one processor with interrupts off: no two uses overlap, and
    // no caller keeps the reference across a switch to another thread.
    unsafe { &mut *RING.get() }
}

/// The 8042 at its two ports.
struct Controller;

impl Ports for Controller {
    fn status(&mut self) -> u8 {
        // SAFETY: ring 0; reading the status port changes nothing.
        unsafe { inb(CONTROL) }
    }

    fn data(&mut self) -> u8 {
        // SAFETY: ring 0; the read takes the byte out of the controller,
        // which is what every caller wants.
        unsafe { inb(DATA) }
    }

    fn command(&mut self, byte: u8) {
        // SAFETY: ring 0; a command of the 8042, written when its status
        // said it can take one.
        unsafe { outb(CONTROL, byte) }
    }

    fn send(&mut self, byte: u8) {
        // SAFETY: as `command`, for a byte to the controller or through it
        // to the keyboard.
        unsafe { outb(DATA, byte) }
    }

    fn pause(&mut self) {
        timer::pause();
    }
}

/// Boot step 19, after the console: the controller is started, and with an
/// answer to every step line 1 of the 8259 is let through. Without one the
/// line stays masked, the boot goes on, and the `Input` object never becomes
/// readable.
pub fn init() {
    if ps2::start(&mut Controller) {
        timer::unmask(INPUT_IRQ);
        log!("SK:KERNEL:KBD state=ready irq={} vector={:#x}", INPUT_IRQ, INPUT_VECTOR);
    } else {
        log!("SK:KERNEL:KBD state=absent");
    }
}

/// Whether a byte waits for a reader.
pub fn readable() -> bool {
    !ring().is_empty()
}

/// Vector 0x21. One byte an interrupt: the controller raises the line again
/// for the next one. The interrupt is ended whatever was found, also when
/// the controller had nothing: a line left in service would keep every
/// lower line, the console's among them, from being served. A byte that
/// finds the ring full is dropped.
pub fn on_interrupt() {
    let taken = ps2::take(&mut Controller);
    if let Taken::Key(byte) = taken {
        ring().push(byte);
    }
    timer::end_of_interrupt();
    if matches!(taken, Taken::Key(_)) {
        object::changed(Object::Input);
    }
}

/// Call 25: 1 to min(`cap`, 256) bytes, in the order they arrived; the call
/// waits while there is none.
pub fn input_read(pid: u32, handle: u64, buf: u64, cap: u64) -> Ret {
    // Each time the call runs again it starts here (D-K-26).
    loop {
        let (object, held_rights) = match held(pid, handle) {
            Ok(held) => held,
            Err(status) => return Ret::status(status),
        };
        if !matches!(object, Object::Input) {
            return Ret::status(Status::WrongType);
        }
        if held_rights & READ == 0 {
            return Ret::status(Status::AccessDenied);
        }
        // The buffer is checked before the wait: a call that cannot take
        // the bytes is refused now, not when somebody presses a key.
        let most = cap.min(INPUT_RING as u64);
        let space = proc::process(pid).space;
        if cap == 0 || !syscall::can_write(&space, buf, most) {
            return Ret::status(Status::InvalidArgs);
        }
        if ring().is_empty() {
            object::block(pid, &[(Object::Input, signals::READABLE)], u64::MAX, diag::WAIT_INPUT);
            continue;
        }
        let mut bytes = [0u8; INPUT_RING];
        let count = ring().len().min(most as usize);
        for slot in &mut bytes[..count] {
            *slot = ring().pop().expect("a byte that was counted");
        }
        syscall::copy_out(&space, buf, &bytes[..count]).expect("a buffer that was checked");
        return Ret::of(count as u64);
    }
}
