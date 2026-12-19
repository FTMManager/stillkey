//! Channels and waiting as system calls (docs/11 sections 8.2 to 8.4).
//! `sk_kcore::ipc` decides what a write or a read does; this module checks
//! the caller's handle, copies from and to the program, and wakes whoever
//! waits. A handle to a grant over a channel end stands for the end in
//! these calls, for as long as the grant is Active (docs/13 section 8.2).

use alloc::vec::Vec;

use sk_bootfs::CLASS_SYSTEM;
use sk_kcore::ipc as rules;
use sk_kcore::objects::{End, GrantRef, Object};
use stillkey_abi::rights::{GRANT, READ, TRANSFER, WRITE};
use stillkey_abi::{
    CHARGE_CHANNEL, DEADLINE_NOW, HandleItem, MESSAGE_MAX_BYTES, MESSAGE_MAX_HANDLES, Status, WAIT_MANY_MAX, WaitItem,
    diag, signals,
};

use crate::syscall::{self, Ret, held};
use crate::{grant, object, proc, timer};

/// Call 11: both ends carry `READ`, `WRITE` and `TRANSFER`, and `GRANT`
/// besides when the caller's image is of class System, and never else
/// (docs/13 section 8.2); the first is returned in `RAX`, the second in
/// `RDX`.
pub fn channel_create(pid: u32) -> Ret {
    let process = proc::process(pid);
    if proc::reserve(process, 2, CHARGE_CHANNEL).is_err() {
        return Ret::status(Status::NoMemory);
    }
    let Ok((first, second)) = object::channels().create(u64::from(pid)) else {
        return Ret::status(Status::NoMemory);
    };
    process.account.charge_bytes(CHARGE_CHANNEL).expect("a charge that was checked");
    let grant = if process.class == CLASS_SYSTEM { GRANT } else { 0 };
    let mut insert = |end: End| {
        let rights = READ | WRITE | TRANSFER | grant;
        process.handles.insert(Object::Channel(end), rights).expect("a slot that was reserved")
    };
    let (first, second) = (insert(first), insert(second));
    Ret::pair(u64::from(first), u64::from(second))
}

/// The checks on the handle of a channel call: it is in the table; it is a
/// channel end, or a grant, which can stand for one; it carries `right`;
/// and a grant is Active (`REVOKED`) and over an end (`WRONG_TYPE`). Gives
/// the end, and the grant when the handle is one to a grant.
fn end_of(pid: u32, handle: u64, right: u32) -> Result<(End, Option<GrantRef>), Status> {
    let (object, held_rights) = held(pid, handle)?;
    if !matches!(object, Object::Channel(_) | Object::Grant(_)) {
        return Err(Status::WrongType);
    }
    if held_rights & right == 0 {
        return Err(Status::AccessDenied);
    }
    match object {
        Object::Channel(end) => Ok((end, None)),
        Object::Grant(through) => Ok((grant::end_of(through)?, Some(through))),
        _ => Err(Status::WrongType),
    }
}

/// Call 12.
pub fn channel_write(pid: u32, handle: u64, addr: u64, len: u64, items_addr: u64, count: u64) -> Ret {
    Ret::status(match write(pid, handle, addr, len, items_addr, count) {
        Ok(()) => Status::Ok,
        Err(status) => status,
    })
}

fn write(pid: u32, handle: u64, addr: u64, len: u64, items_addr: u64, count: u64) -> Result<(), Status> {
    let (end, through) = end_of(pid, handle, WRITE)?;
    // What goes through a grant is bytes: a handle would hand on what the
    // grant does not say.
    if len > MESSAGE_MAX_BYTES || count > MESSAGE_MAX_HANDLES || (through.is_some() && count > 0) {
        return Err(Status::InvalidArgs);
    }
    let process = proc::process(pid);
    let space = process.space;

    // 1. The bytes and the items are the program's to read.
    let mut raw = [0u8; MESSAGE_MAX_HANDLES as usize * HandleItem::SIZE];
    let raw = &mut raw[..count as usize * HandleItem::SIZE];
    if !syscall::can_read(&space, addr, len) || syscall::copy_in(&space, items_addr, raw).is_err() {
        return Err(Status::InvalidArgs);
    }
    let mut items = [HandleItem::default(); MESSAGE_MAX_HANDLES as usize];
    let items = &mut items[..count as usize];
    for (item, bytes) in items.iter_mut().zip(raw.chunks_exact(HandleItem::SIZE)) {
        *item = HandleItem::decode(bytes).expect("a chunk of the size of an item");
    }

    // 2 to 4, before the kernel takes memory for the bytes.
    rules::check_write(object::channels(), &process.handles, &process.account, end, len, items)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(len as usize).map_err(|_| Status::NoMemory)?;
    bytes.resize(len as usize, 0);
    syscall::copy_in(&space, addr, &mut bytes).map_err(|_| Status::InvalidArgs)?;

    let sender = u64::from(pid);
    let peer = rules::write(object::channels(), &mut process.handles, &mut process.account, end, sender, bytes, items)?;
    if let Some(through) = through {
        grant::used(through);
    }
    object::changed(Object::Channel(peer));
    Ok(())
}

/// Call 13: the bytes read in `RAX`, the handles received in `RDX`. `RDX`
/// is 0 with every failure but one: a buffer that is too small, where it
/// holds the sizes the message needs (D-K-24).
pub fn channel_read(pid: u32, handle: u64, buf: u64, cap: u64, handles_addr: u64, hcap: u64) -> Ret {
    let failed = |status: Status| Ret::pair(status.as_return(), 0);
    // Each time the call runs again it starts here (D-K-26).
    loop {
        let end = match end_of(pid, handle, READ) {
            Ok((end, _)) => end,
            Err(status) => return failed(status),
        };
        let (bytes, count) = match object::channels().head(end) {
            Ok(sizes) => sizes,
            Err(rules::ReadError { status: None, .. }) => {
                let wanted = signals::READABLE | signals::PEER_CLOSED;
                object::block(pid, &[(Object::Channel(end), wanted)], u64::MAX, diag::WAIT_CHANNEL);
                continue;
            }
            Err(rules::ReadError { status: Some(status), .. }) => return failed(status),
        };
        if bytes > cap || count > hcap {
            return Ret::pair(Status::InvalidArgs.as_return(), bytes | count << 32);
        }
        // The program itself must be able to write what the message brings.
        let process = proc::process(pid);
        let space = process.space;
        let values = count * size_of::<u32>() as u64;
        if !syscall::can_write(&space, buf, bytes) || !syscall::can_write(&space, handles_addr, values) {
            return failed(Status::InvalidArgs);
        }
        let read = rules::read(object::channels(), &mut process.handles, &mut process.account, end, cap, hcap);
        let received = match read {
            Ok(received) => received,
            Err(error) => return failed(error.status.unwrap_or(Status::NoMemory)),
        };
        // A grant that arrives has its grantee from here on.
        for &(_, object) in received.handles() {
            if let Object::Grant(grant) = object {
                grant::entered(grant, pid);
            }
        }

        syscall::copy_out(&space, buf, &received.bytes).expect("a buffer that was checked");
        let mut raw = [0u8; MESSAGE_MAX_HANDLES as usize * size_of::<u32>()];
        for ((value, _), slot) in received.handles().iter().zip(raw.chunks_exact_mut(size_of::<u32>())) {
            slot.copy_from_slice(&value.to_le_bytes());
        }
        syscall::copy_out(&space, handles_addr, &raw[..values as usize]).expect("a buffer that was checked");
        // The message is no longer queued: its sender has the memory back.
        proc::credit(received.sender, received.charge);
        return Ret::pair(bytes, count);
    }
}

/// The checks on one waited handle, in the order of docs/11 sections 8.1
/// and 8.4. Gives the object and the signals asked for. A grant over a
/// channel end is waited for as the end: the object given is the end.
fn waited(pid: u32, handle: u64, asked: u64) -> Result<(Object, u32), Status> {
    let (object, held_rights) = held(pid, handle)?;
    let possible = object::waitable(object);
    if possible == 0 {
        return Err(Status::WrongType);
    }
    if held_rights & READ == 0 {
        return Err(Status::AccessDenied);
    }
    let object = match object {
        Object::Grant(through) => Object::Channel(grant::end_of(through)?),
        other => other,
    };
    match u32::try_from(asked) {
        Ok(asked) if asked != 0 && asked & !possible == 0 => Ok((object, asked)),
        _ => Err(Status::InvalidArgs),
    }
}

/// Whether a wait with this deadline gives up now.
fn timed_out(deadline: u64) -> bool {
    deadline == DEADLINE_NOW || timer::clock_ns() >= deadline
}

/// Call 14: returns the signals of the object that are set, once one of
/// those asked for is.
pub fn wait(pid: u32, handle: u64, asked: u64, deadline: u64) -> Ret {
    loop {
        let (object, asked) = match waited(pid, handle, asked) {
            Ok(waited) => waited,
            Err(status) => return Ret::status(status),
        };
        let set = object::signals(object);
        if set & asked != 0 {
            return Ret::of(u64::from(set));
        }
        if timed_out(deadline) {
            return Ret::status(Status::TimedOut);
        }
        object::block(pid, &[(object, asked)], deadline, object::wait_reason(object));
    }
}

/// Call 26: returns the index of the first item with a signal set that it
/// asked for, and then writes the signals seen into every item.
pub fn wait_many(pid: u32, items_addr: u64, count: u64, deadline: u64) -> Ret {
    if count == 0 || count > WAIT_MANY_MAX {
        return Ret::status(Status::InvalidArgs);
    }
    let count = count as usize;
    loop {
        // The items are read again each time: they are the program's memory.
        let space = proc::process(pid).space;
        let mut raw = [0u8; WAIT_MANY_MAX as usize * WaitItem::SIZE];
        let raw = &mut raw[..count * WaitItem::SIZE];
        if !syscall::can_write(&space, items_addr, raw.len() as u64)
            || syscall::copy_in(&space, items_addr, raw).is_err()
        {
            return Ret::status(Status::InvalidArgs);
        }
        let mut objects = [(Object::Diag, 0u32); WAIT_MANY_MAX as usize];
        let objects = &mut objects[..count];
        let mut first = None;
        for (index, bytes) in raw.chunks_exact_mut(WaitItem::SIZE).enumerate() {
            let item = WaitItem::decode(bytes).expect("a chunk of the size of an item");
            let (object, asked) = match waited(pid, u64::from(item.handle), u64::from(item.signals)) {
                Ok(waited) => waited,
                Err(status) => return Ret::status(status),
            };
            let set = object::signals(object);
            if set & asked != 0 && first.is_none() {
                first = Some(index);
            }
            objects[index] = (object, asked);
            bytes[WaitItem::OBSERVED_AT..][..size_of::<u32>()].copy_from_slice(&set.to_le_bytes());
        }
        if let Some(index) = first {
            syscall::copy_out(&space, items_addr, raw).expect("a buffer that was checked");
            return Ret::of(index as u64);
        }
        if timed_out(deadline) {
            return Ret::status(Status::TimedOut);
        }
        object::block(pid, objects, deadline, object::wait_reason(objects[0].0));
    }
}
