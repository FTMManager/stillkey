//! The audit log in the kernel (docs/11 section 8.7; docs/04 section 8): the
//! one log, the line each entry is mirrored as, call 22, and what
//! `diag_read` shows of the two rings. `sk_kcore::audit` holds the rules.

use sk_kcore::audit::{Entry, Label, Log};
use sk_kcore::objects::Object;
use stillkey_abi::diag::{AUDIT_ASKED, AUDIT_DENIED, AuditNote, AuditRecord};
use stillkey_abi::{Status, action, actor, reason, rights};

use crate::arch::Global;
use crate::syscall::{self, Ret, held};
use crate::{log, proc};

static LOG: Global<Log> = Global::new(Log::new());

/// One processor with interrupts off: no two uses overlap, and no caller
/// keeps the reference.
fn entries() -> &'static mut Log {
    // SAFETY: see above.
    unsafe { &mut *LOG.get() }
}

/// Makes an entry about the process `pid` (0: nobody) and writes its line.
/// A refusal over the limit of D-S-6 is counted in an entry that exists,
/// and nothing is written.
pub fn write(kind: u32, pid: u64, grant: u64, label: &[u8], by: u32, why: u32) {
    let entry =
        Entry { time_ms: proc::uptime_ms(), kind, pid, name: proc::name_of(pid), grant, actor: by, reason: why, label };
    if let Some(line) = entries().push(entry) {
        log!("{}", line);
    }
}

/// Call 22: the broker records that a request waits for a decision, or that
/// one was refused. Every other kind of entry is the kernel's own.
pub fn diag_note(pid: u32, handle: u64, kind: u64, text: u64, len: u64) -> Ret {
    Ret::status(match note(pid, handle, kind, text, len) {
        Ok(()) => Status::Ok,
        Err(status) => status,
    })
}

fn note(pid: u32, handle: u64, kind: u64, text: u64, len: u64) -> Result<(), Status> {
    let (object, held_rights) = held(pid, handle)?;
    if object != Object::Diag {
        return Err(Status::WrongType);
    }
    if held_rights & rights::WRITE == 0 {
        return Err(Status::AccessDenied);
    }
    let kind = match u32::try_from(kind) {
        Ok(kind @ (AUDIT_ASKED | AUDIT_DENIED)) => kind,
        _ => return Err(Status::InvalidArgs),
    };
    if len != AuditNote::SIZE as u64 {
        return Err(Status::InvalidArgs);
    }
    let mut raw = [0u8; AuditNote::SIZE];
    syscall::copy_in(&proc::process(pid).space, text, &mut raw).map_err(|_| Status::InvalidArgs)?;
    // A path longer than the field is no note.
    let note = AuditNote::decode(&raw).ok_or(Status::InvalidArgs)?;
    // The subject is a process that was started, running or not: a request
    // can be refused because its sender has ended.
    let known = proc::exists(note.pid) && actor::name(note.actor).is_some() && reason::name(note.reason).is_some();
    let word = action::name(note.action).filter(|_| known).ok_or(Status::InvalidArgs)?;
    write(kind, note.pid, 0, Label::of(word, note.path()).bytes(), note.actor, note.reason);
    Ok(())
}

/// `diag_read` kinds 6 and 7: the entries of one ring whose number is at
/// least `cursor`, as whole records. Returns the bytes used and the number
/// of the first entry that did not fit, or 0.
pub fn read(denied: bool, cursor: u64, out: &mut [u8]) -> (usize, u64) {
    let log = entries();
    if denied { fill(log.denied().from(cursor), out) } else { fill(log.main().from(cursor), out) }
}

fn fill<'a>(records: impl Iterator<Item = &'a AuditRecord>, out: &mut [u8]) -> (usize, u64) {
    let mut used = 0;
    for record in records {
        let Some(slot) = out.get_mut(used..used + AuditRecord::SIZE) else {
            return (used, record.seq);
        };
        slot.copy_from_slice(&record.encode());
        used += AuditRecord::SIZE;
    }
    (used, 0)
}
