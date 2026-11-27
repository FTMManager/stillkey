//! The kernel's objects, and who waits for them (docs/11 sections 8.1, 8.3
//! and 8.4). `sk_kcore` holds the rules; here are the one store of each kind
//! and what a change sets off: threads made ready, processes credited.

use sk_kcore::ipc::{Channels, Event};
use sk_kcore::objects::Object;
use sk_kcore::sched::Tid;
use sk_kcore::waits::Waits;
use stillkey_abi::{diag, signals};

use crate::arch::Global;
use crate::{console_in, grant, input, memory, proc, sched, timer};

static CHANNELS: Global<Channels> = Global::new(Channels::new());
static WAITS: Global<Waits<{ sched::MAX_THREADS }>> = Global::new(Waits::new());

/// Every channel. One processor with interrupts off: no two uses overlap,
/// and no caller keeps the reference across a switch to another thread.
pub fn channels() -> &'static mut Channels {
    // SAFETY: see above.
    unsafe { &mut *CHANNELS.get() }
}

fn waits() -> &'static mut Waits<{ sched::MAX_THREADS }> {
    // SAFETY: as `channels`.
    unsafe { &mut *WAITS.get() }
}

/// The signals an object of this type can have; 0 if it cannot be waited
/// for.
pub fn waitable(object: Object) -> u32 {
    match object {
        Object::Channel(_) => signals::READABLE | signals::PEER_CLOSED,
        Object::Process(_) => signals::EXITED,
        Object::Console | Object::Input => signals::READABLE,
        _ => 0,
    }
}

/// The signals that are set now.
pub fn signals(object: Object) -> u32 {
    match object {
        Object::Channel(end) => channels().signals(end),
        Object::Process(pid) if proc::has_ended(pid) => signals::EXITED,
        Object::Console if console_in::readable() => signals::READABLE,
        Object::Input if input::readable() => signals::READABLE,
        _ => 0,
    }
}

/// The reason a thread that waits for this object shows.
pub fn wait_reason(object: Object) -> u32 {
    match object {
        Object::Process(_) => diag::WAIT_PROCESS,
        Object::Console => diag::WAIT_CONSOLE,
        Object::Input => diag::WAIT_INPUT,
        _ => diag::WAIT_CHANNEL,
    }
}

/// A signal of `object` changed: every thread that waits for the object is
/// made ready, and its call runs again from the first check (D-K-26).
pub fn changed(object: Object) {
    for tid in waits().wake_on(object) {
        sched::make_ready(tid);
    }
}

/// Once per timer tick: the threads whose deadline has come.
pub fn on_tick(now: u64) {
    for tid in waits().due(now) {
        sched::make_ready(tid);
    }
}

/// The running thread waits until a signal of one of `items` changes or the
/// clock reaches `deadline` (nanoseconds, as `clock` counts them). It
/// returns when the thread runs again; the caller then starts over. Nothing
/// that owns kernel memory may be alive in the caller across this.
pub fn block(pid: u32, items: &[(Object, u32)], deadline: u64, reason: u32) {
    waits().block(sched::current_tid(), items, timer::tick_of(deadline));
    proc::process(pid).wait = reason;
    sched::park();
    proc::process(pid).wait = diag::WAIT_NONE;
}

/// A thread was ended while it may have waited: its record goes, and
/// nothing wakes it.
pub fn forget(tid: Tid) {
    waits().clear(tid);
}

/// One reference to `object` is gone: a handle was closed ([`close`]), or a
/// message that carried it was discarded. For a channel end that can be its last,
/// which discards the messages waiting for it and so closes the handles in
/// those; `Channels::release` works through that without calling itself.
pub fn drop_object(object: Object) {
    let Object::Channel(end) = object else {
        return dropped(object);
    };
    // The sink runs inside `release`: it touches accounts, wait records and
    // the scheduler, never the channels.
    channels().release(end, &mut |event| match event {
        Event::Credit { pid, bytes } => proc::credit(pid, bytes),
        Event::Dropped(item) => dropped(item.object),
        Event::Signal(end) => changed(Object::Channel(end)),
    });
}

/// A handle of process `pid` was closed, by the process or by its end. A
/// control handle is in no other table and in no message, so only here does
/// one close; that revokes its grant, and why depends on who closed it.
pub fn close(pid: u32, object: Object) {
    match object {
        Object::GrantControl(grant) => grant::control_closed(pid, grant),
        other => drop_object(other),
    }
}

/// A reference to an object that is no channel end is gone. A grant and a
/// `Memory` object count theirs; the other kinds are not freed with their
/// last one.
fn dropped(object: Object) {
    match object {
        Object::Grant(grant) => grant::closed(grant),
        Object::Memory(at) => memory::released(at),
        _ => {}
    }
}
