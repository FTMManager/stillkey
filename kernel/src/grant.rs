//! Grants in the kernel (docs/11 section 8.6; docs/04 section 4): calls 18
//! and 19, and what the other calls report here: a handle that enters a
//! table, is duplicated, or closes. `sk_kcore::grants` holds the rules; each
//! change it reports becomes an entry of the audit log.

use sk_kcore::grants::{Grants, How, New, Note};
use sk_kcore::objects::{GrantRef, Object};
use stillkey_abi::diag::{AUDIT_GRANTED, AUDIT_RELEASED, AUDIT_REVOKED, GrantRecord, text_of};
use stillkey_abi::rights::{DUPLICATE, GRANT, READ, REVOKE, TRANSFER};
use stillkey_abi::{CHARGE_GRANT, Status, action, actor, reason};

use crate::arch::Global;
use crate::syscall::{self, Ret, held};
use crate::{audit, fsobj, proc};

static GRANTS: Global<Grants> = Global::new(Grants::new());

/// One processor with interrupts off: no two uses overlap, and no caller
/// keeps the reference.
fn grants() -> &'static mut Grants {
    // SAFETY: see above.
    unsafe { &mut *GRANTS.get() }
}

/// What the rules reported, as an entry about the grantee.
fn record(kind: u32, note: Option<Note>) {
    if let Some(note) = note {
        audit::write(kind, note.grantee, note.id, text_of(&note.label), note.actor, note.reason);
    }
}

/// Call 18: the `Grant` handle in `RAX`, the `GrantControl` handle in `RDX`,
/// and the grant's id where `id_out` says.
pub fn grant_create(pid: u32, target: u64, asked: u64, by: u64, id_out: u64) -> Ret {
    match create(pid, target, asked, by, id_out) {
        Ok((grant, control)) => Ret::pair(u64::from(grant), u64::from(control)),
        Err(status) => Ret::status(status),
    }
}

fn create(pid: u32, target: u64, asked: u64, by: u64, id_out: u64) -> Result<(u32, u32), Status> {
    let (object, held_rights) = held(pid, target)?;
    // A grant of a grant would outlive a revocation: only a file.
    let Object::File(index) = object else {
        return Err(Status::WrongType);
    };
    if held_rights & GRANT == 0 {
        return Err(Status::AccessDenied);
    }
    // The other arguments. A grant gives no more than its maker may do, and
    // somebody decided it: the person at the prompt, the operator, or a
    // test policy.
    let asked = u32::try_from(asked).ok().filter(|&asked| asked == READ || asked == READ | DUPLICATE);
    let by = u32::try_from(by).ok().filter(|&by| matches!(by, actor::PROMPT | actor::SHELL) || actor::is_policy(by));
    let (Some(asked), Some(by)) = (asked, by) else {
        return Err(Status::InvalidArgs);
    };
    let process = proc::process(pid);
    let space = process.space;
    if held_rights & READ == 0 || !syscall::can_write(&space, id_out, size_of::<u64>() as u64) {
        return Err(Status::InvalidArgs);
    }

    // Two slots, the charge and a record, before anything is made.
    proc::reserve(process, 2, CHARGE_GRANT).map_err(|_| Status::NoMemory)?;
    let new = New {
        file: index,
        rights: asked,
        actor: by,
        creator: u64::from(pid),
        action: action::name(action::READ).unwrap_or("read"),
        path: fsobj::entry(index).path,
        now_ms: proc::uptime_ms(),
    };
    let (grant, id) = grants().create(new).map_err(|_| Status::NoMemory)?;
    process.account.charge_bytes(CHARGE_GRANT).expect("a charge that was checked");
    // The control handle can be neither copied nor sent: it stays here.
    let handle = process.handles.insert(Object::Grant(grant), asked | TRANSFER).expect("a slot that was reserved");
    let control = process.handles.insert(Object::GrantControl(grant), REVOKE).expect("a slot that was reserved");
    syscall::copy_out(&space, id_out, &id.to_le_bytes()).expect("a buffer that was checked");
    Ok((handle, control))
}

/// Call 19. Revoking twice is harmless: `OK`, and one entry.
pub fn grant_revoke(pid: u32, control: u64, by: u64) -> Ret {
    let (object, held_rights) = match held(pid, control) {
        Ok(held) => held,
        Err(status) => return Ret::status(status),
    };
    let Object::GrantControl(grant) = object else {
        return Ret::status(Status::WrongType);
    };
    if held_rights & REVOKE == 0 {
        return Ret::status(Status::AccessDenied);
    }
    let named = matches!(u32::try_from(by), Ok(actor::PROMPT | actor::SHELL | actor::WORKBENCH));
    let Some(by) = u32::try_from(by).ok().filter(|&by| named || actor::is_policy(by)) else {
        return Ret::status(Status::InvalidArgs);
    };
    let how = How { actor: by, reason: reason::NONE };
    record(AUDIT_REVOKED, grants().revoke(grant, how, proc::uptime_ms()));
    Ret::status(Status::Ok)
}

/// The file a handle to this grant reads; `None` unless the grant is
/// Active.
pub fn file_of(grant: GrantRef) -> Option<u32> {
    grants().file(grant)
}

/// `handle_duplicate` made a second handle to the grant.
pub fn duplicated(grant: GrantRef) {
    grants().duplicated(grant);
}

/// A handle to the grant entered the table of `pid` with a message. The
/// first process that is not its creator is the grantee.
pub fn entered(grant: GrantRef, pid: u32) {
    record(AUDIT_GRANTED, grants().entered(grant, u64::from(pid)));
}

/// One handle to the grant is gone, from a table or with a discarded
/// message.
pub fn closed(grant: GrantRef) {
    record(AUDIT_RELEASED, grants().handle_closed(grant, proc::uptime_ms()));
}

/// The control handle of the grant closed, which revokes it: `pid` closed
/// the handle (D-S-8), or ended with it. Its maker has the charge back.
pub fn control_closed(pid: u32, grant: GrantRef) {
    let why = if proc::has_ended(pid) { reason::BROKER_EXIT } else { reason::CONTROL_CLOSED };
    let how = How { actor: actor::KERNEL, reason: why };
    record(AUDIT_REVOKED, grants().revoke(grant, how, proc::uptime_ms()));
    proc::credit(u64::from(pid), CHARGE_GRANT);
}

/// `diag_read` kind 5: the records whose id is at least `cursor`, in id
/// order, as whole records. Returns the bytes used and the id of the first
/// record that did not fit, or 0.
pub fn read(cursor: u64, out: &mut [u8]) -> (usize, u64) {
    let (mut used, mut at) = (0, cursor);
    while let Some(grant) = grants().next_from(at) {
        let Some(slot) = out.get_mut(used..used + GrantRecord::SIZE) else {
            return (used, grant.id);
        };
        slot.copy_from_slice(&grant.record().encode());
        used += GrantRecord::SIZE;
        at = grant.id + 1;
    }
    (used, 0)
}
