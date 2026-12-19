//! Grants in the kernel (docs/11 section 8.6; docs/04 section 4; docs/13
//! section 8.2): calls 18 and 19, and what the other calls report here: a
//! handle that enters a table, is duplicated, or closes. `sk_kcore::grants`
//! holds the rules; each change it reports becomes an entry of the audit
//! log, and a grant over a channel end that stops being Active gives the
//! end back to be closed.

use sk_bootfs::{CLASS_APP, KIND_PROGRAM};
use sk_kcore::grants::{Change, Grants, How, New, Note, Over};
use sk_kcore::objects::{End, GrantRef, Object};
use stillkey_abi::diag::{AUDIT_GRANTED, AUDIT_RELEASED, AUDIT_REVOKED, GrantRecord, text_of};
use stillkey_abi::rights::{DUPLICATE, GRANT, READ, REVOKE, TRANSFER, WRITE};
use stillkey_abi::{CHARGE_GRANT, Status, action, actor, reason};

use crate::arch::Global;
use crate::syscall::{self, Ret, held};
use crate::{audit, fsobj, object, proc};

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

/// A grant changed, perhaps to no longer Active. Its entry is written; and
/// when it held a channel end, every thread that waits for the end through
/// the grant is woken, and its call, which starts over, finds the grant as
/// it is now. The end comes back: the caller closes it as a closed handle
/// would be (`object::drop_object`), or hands it to the release it runs in.
fn settle(kind: u32, change: Change) -> Option<End> {
    record(kind, change.note);
    if let Some(end) = change.end {
        object::changed(Object::Channel(end));
    }
    change.end
}

/// Call 18: the `Grant` handle in `RAX`, the `GrantControl` handle in `RDX`,
/// and the grant's id where `id_out` says.
pub fn grant_create(pid: u32, target: u64, asked: u64, by: u64, id_out: u64, what: u64) -> Ret {
    match create(pid, target, asked, by, id_out, what) {
        Ok((grant, control)) => Ret::pair(u64::from(grant), u64::from(control)),
        Err(status) => Ret::status(status),
    }
}

/// What a grant is over and what its record says of it, from the arguments
/// of the call.
struct Subject {
    over: Over,
    target: u32,
    rights: u32,
    actor: u32,
    action: u32,
    name: &'static str,
}

/// A grant to read the file at `index`; `None` for arguments the call
/// refuses. It gives no more than its maker may do, and somebody decided
/// it: the person at the prompt, the operator, or a test policy.
fn over_file(index: u32, held_rights: u32, asked: u32, by: u32, what: u64) -> Option<Subject> {
    let rights = asked == READ || asked == READ | DUPLICATE;
    let decided = matches!(by, actor::PROMPT | actor::SHELL) || actor::is_policy(by);
    if !rights || !decided || what != 0 || held_rights & READ == 0 {
        return None;
    }
    let name = fsobj::entry(index).path;
    Some(Subject { over: Over::File, target: index, rights: asked, actor: by, action: action::READ, name })
}

/// A grant over a channel end (docs/13 section 8.2); `None` for arguments
/// the call refuses. It is to read and to write, exactly; it is decided at
/// the prompt and nowhere else; and it is for one action over the program
/// of one image entry, which must be an app.
fn over_end(end: End, held_rights: u32, asked: u32, by: u32, what: u64) -> Option<Subject> {
    let both = READ | WRITE;
    let (code, index) = action::of_what(what)?;
    let entry = fsobj::image().entry(index as usize)?;
    let app = entry.kind == KIND_PROGRAM && entry.class == CLASS_APP;
    if asked != both || by != actor::PROMPT || !app || held_rights & both != both {
        return None;
    }
    Some(Subject { over: Over::End(end), target: index, rights: asked, actor: by, action: code, name: entry.name })
}

fn create(pid: u32, target: u64, asked: u64, by: u64, id_out: u64, what: u64) -> Result<(u32, u32), Status> {
    let (object, held_rights) = held(pid, target)?;
    // A grant of a grant would outlive a revocation: only a file, or a
    // channel end.
    if !matches!(object, Object::File(_) | Object::Channel(_)) {
        return Err(Status::WrongType);
    }
    if held_rights & GRANT == 0 {
        return Err(Status::AccessDenied);
    }
    // The other arguments.
    let subject = match (object, u32::try_from(asked), u32::try_from(by)) {
        (Object::File(index), Ok(asked), Ok(by)) => over_file(index, held_rights, asked, by, what),
        (Object::Channel(end), Ok(asked), Ok(by)) => over_end(end, held_rights, asked, by, what),
        _ => None,
    };
    let process = proc::process(pid);
    let space = process.space;
    let Some(subject) = subject.filter(|_| syscall::can_write(&space, id_out, size_of::<u64>() as u64)) else {
        return Err(Status::InvalidArgs);
    };

    // Two slots, the charge and a record, before anything is made.
    proc::reserve(process, 2, CHARGE_GRANT).map_err(|_| Status::NoMemory)?;
    let new = New {
        over: subject.over,
        target: subject.target,
        rights: subject.rights,
        actor: subject.actor,
        creator: u64::from(pid),
        action: subject.action,
        name: subject.name,
        now_ms: proc::uptime_ms(),
    };
    let (grant, id) = grants().create(new).map_err(|_| Status::NoMemory)?;
    process.account.charge_bytes(CHARGE_GRANT).expect("a charge that was checked");
    // The control handle can be neither copied nor sent: it stays here.
    let rights = subject.rights | TRANSFER;
    let handle = process.handles.insert(Object::Grant(grant), rights).expect("a slot that was reserved");
    let control = process.handles.insert(Object::GrantControl(grant), REVOKE).expect("a slot that was reserved");
    if let Over::End(_) = subject.over {
        // The end has one reference, and the grant holds it from here on:
        // its handle leaves the table, and the end is not closed.
        process.handles.remove(target as u32).expect("the handle that was checked");
    }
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
    let Some(by) = u32::try_from(by).ok().filter(|&by| actor::revokes(by)) else {
        return Ret::status(Status::InvalidArgs);
    };
    let how = How { actor: by, reason: actor::revoke_reason(by) };
    if let Some(end) = settle(AUDIT_REVOKED, grants().revoke(grant, how, proc::uptime_ms())) {
        object::drop_object(Object::Channel(end));
    }
    Ret::status(Status::Ok)
}

/// What a call through a `Grant` handle finds: `REVOKED` unless the grant is
/// Active, then `WRONG_TYPE` unless it is over what the call is for.
fn through<T>(grant: GrantRef, over: Option<T>) -> Result<T, Status> {
    if !grants().usable(grant) {
        return Err(Status::Revoked);
    }
    over.ok_or(Status::WrongType)
}

/// The file a handle to this grant reads.
pub fn file_of(grant: GrantRef) -> Result<u32, Status> {
    through(grant, grants().file(grant))
}

/// The channel end a handle to this grant writes to, reads from and waits
/// for.
pub fn end_of(grant: GrantRef) -> Result<End, Status> {
    through(grant, grants().end(grant))
}

/// A message went through a handle to the grant.
pub fn used(grant: GrantRef) {
    grants().used(grant);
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
/// message. With the last, a grant that was still Active gives back the end
/// it held. This can run inside the release of another end, so it does not
/// close the end itself: the caller does, or hands it on.
pub fn closed(grant: GrantRef) -> Option<End> {
    settle(AUDIT_RELEASED, grants().handle_closed(grant, proc::uptime_ms()))
}

/// The control handle of the grant closed, which revokes it: `pid` closed
/// the handle (D-S-8), or ended with it. Its maker has the charge back.
pub fn control_closed(pid: u32, grant: GrantRef) {
    let why = if proc::has_ended(pid) { reason::BROKER_EXIT } else { reason::CONTROL_CLOSED };
    let how = How { actor: actor::KERNEL, reason: why };
    if let Some(end) = settle(AUDIT_REVOKED, grants().revoke(grant, how, proc::uptime_ms())) {
        object::drop_object(Object::Channel(end));
    }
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
