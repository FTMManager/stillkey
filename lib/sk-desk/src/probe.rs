//! The Workbench's probe (docs/12 section 9.5): what it counts, how it
//! reads the kernel's answer to a question for registers, and its one line.

use stillkey_abi::Status;
use stillkey_abi::diag::REGISTERS_SIZE;

use crate::copies::Copies;

/// What the kernel answered when the probe asked for the registers of a
/// crash.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Registers {
    /// The handle has no right to them.
    Denied,
    /// The kernel gave them.
    Read,
    /// Neither: the kernel keeps none of that crash, or the call failed in
    /// another way.
    None,
}

impl Registers {
    /// What a `diag_read` for the registers of a crash returned.
    pub fn of(ret: u64) -> Registers {
        if ret == REGISTERS_SIZE as u64 {
            Registers::Read
        } else if Status::of_return(ret) == Some(Status::AccessDenied) {
            Registers::Denied
        } else {
            Registers::None
        }
    }

    /// The word of the probe's line.
    pub const fn word(self) -> &'static str {
        match self {
            Registers::Denied => "denied",
            Registers::Read => "read",
            Registers::None => "none",
        }
    }
}

/// The calls of the probe that read a file, and those of them that
/// succeeded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Probe {
    ok: u32,
    tried: u32,
}

impl Probe {
    pub const fn new() -> Probe {
        Probe { ok: 0, tried: 0 }
    }

    /// One call, and whether it gave bytes of a file.
    pub fn call(&mut self, ok: bool) {
        self.tried = self.tried.saturating_add(1);
        self.ok = self.ok.saturating_add(u32::from(ok));
    }

    /// The probe's line (docs/12 section 8.7).
    pub fn report(&self, registers: Registers, copies: &mut Copies) {
        copies.event(format_args!(
            "SK:WORKBENCH:PROBE ok={} tried={} registers={}",
            self.ok,
            self.tried,
            registers.word()
        ));
    }
}
