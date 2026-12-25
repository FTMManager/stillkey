//! A System program for tests, in no registry row (docs/13 section 9.9). It
//! acts on the scenario number of its launch message and ends with
//! `PROBE_END`.
//!
//! Under `m4-chgrant` it makes channels, puts grants over their ends and
//! prints one line a check, `CHGRANT <check>=<status or number>`. It has one
//! thread: that a thread which already waits is woken by a revocation is
//! shown by the host tests of `sk-kcore`. `init` starts it a second time as
//! `sysprobe-plain`, an entry of class System without the flag `grants`:
//! there its first grant is refused, and it ends.
//!
//! Under `m4-link` it is started in the role of `modeld` and holds the model
//! link. After a few calls the kernel must refuse it says `LINK ready` and
//! sends back every byte it reads, 256 at a time, with `LINK echoed=<n>`
//! each 16,384 bytes. After 65,536 it sleeps two seconds without reading,
//! says how many bytes the kernel kept meanwhile, and reads on.

#![no_std]
#![no_main]

use libstill::abi::msg::{MAX_MESSAGE, Msg, SCENARIO_M4_CHGRANT, SCENARIO_M4_LINK};
use libstill::abi::rights::{DUPLICATE, READ, WRITE};
use libstill::abi::signals::{PEER_CLOSED, READABLE};
use libstill::abi::{
    DEADLINE_NEVER, DEADLINE_NOW, FIRST_HANDLE, HandleItem, LINK_RING, LINK_WRITE_MAX, Status, WaitItem, action, actor,
};
use libstill::{
    channel_create, channel_read, channel_write, file_read, file_stat, grant_create, grant_revoke, handle_close,
    handle_duplicate, link_read, link_write, out, recv, sleep, wait, wait_many,
};

libstill::entry!(main);

/// The handle the program starts with: its end of the channel to `init`.
const BOOTSTRAP: u32 = FIRST_HANDLE;
/// The rights of a grant over a channel end: these, exactly.
const BOTH: u32 = READ | WRITE;

/// One line of a check that ends in a status.
fn line(check: &str, status: Status) {
    out!("CHGRANT {}={}", check, status.name());
}

/// The status of a call that gives a value when it works.
fn refused<T>(result: Result<T, Status>) -> Status {
    result.err().unwrap_or(Status::Ok)
}

/// One line of a wait: the signals that are set, or why there are none.
fn seen(check: &str, result: Result<u32, Status>) {
    match result {
        Ok(set) => out!("CHGRANT {}={}", check, set),
        Err(status) => line(check, status),
    }
}

/// One line of a read: the text of the message, or why there is none.
fn read(check: &str, handle: u32) {
    let mut bytes = [0u8; 16];
    match channel_read(handle, &mut bytes, &mut []) {
        Ok((len, _)) => out!("CHGRANT {}={}", check, core::str::from_utf8(&bytes[..len]).unwrap_or("?")),
        Err(failed) => line(check, failed.status),
    }
}

/// One line of a `wait_many` over one handle: what was seen of it.
fn seen_of_many(check: &str, handle: u32, deadline: u64) {
    let mut items = [WaitItem { handle, signals: READABLE | PEER_CLOSED, observed: 0 }];
    seen(check, wait_many(&mut items, deadline).map(|_| items[0].observed));
}

/// A grant over `end` for `what`, decided at the prompt: its handle and its
/// control handle. The line says how the call went.
fn granted(check: &str, end: u32, what: u64) -> Option<(u32, u32)> {
    let made = grant_create(end, BOTH, actor::PROMPT, what);
    line(check, refused(made));
    made.ok().map(|(grant, control, _)| (grant, control))
}

/// The next entry of the image that `init` names.
fn named() -> Option<u32> {
    let mut bytes = [0u8; MAX_MESSAGE];
    match recv(BOOTSTRAP, &mut bytes, &mut []) {
        Ok((Some(Msg::Entry { registry_id, .. }), _)) => Some(registry_id),
        _ => None,
    }
}

/// The checks of `m4-chgrant` (docs/13 sections 8.2 and 9.9). `own` is the
/// image entry of this program, which is of class System.
fn chgrant(own: u32) -> Option<()> {
    // `init` names two entries more: an app, and a text that is no program.
    let (app, text) = (named()?, named()?);
    let type_app = action::what(action::TYPE, app);

    // A grant takes the end out of the table, and messages go both ways
    // through its handle.
    let (near, far) = channel_create().ok()?;
    let (grant, control) = granted("create", near, type_app)?;
    seen("taken", wait(near, READABLE, DEADLINE_NOW));
    line("write", channel_write(grant, b"ping", &[]));
    read("arrived", far);
    line("answer", channel_write(far, b"pong", &[]));
    seen("wait", wait(grant, READABLE | PEER_CLOSED, DEADLINE_NEVER));
    seen_of_many("wait_many", grant, DEADLINE_NEVER);
    read("read", grant);
    seen("idle", wait(grant, READABLE, DEADLINE_NOW));

    // What its handle does not do: carry a handle, read a file, be copied,
    // or be granted again.
    let (spare, spare_far) = channel_create().ok()?;
    let carried = HandleItem { handle: spare, rights: BOTH };
    line("with_handle", channel_write(grant, b"take", &[carried]));
    let mut bytes = [0u8; 8];
    line("file_read", refused(file_read(grant, 0, &mut bytes)));
    line("file_stat", refused(file_stat(grant)));
    line("duplicate", refused(handle_duplicate(grant, READ)));
    line("grant_of_grant", refused(grant_create(grant, BOTH, actor::PROMPT, type_app)));

    // What the kernel refuses to make. Each refusal leaves the end where it
    // was.
    let refusals = [
        ("rights_read", READ, actor::PROMPT, type_app),
        ("rights_more", BOTH | DUPLICATE, actor::PROMPT, type_app),
        ("by_shell", BOTH, actor::SHELL, type_app),
        ("by_policy", BOTH, actor::POLICY_M3, type_app),
        ("action_none", BOTH, actor::PROMPT, action::what(0, app)),
        ("action_read", BOTH, actor::PROMPT, action::what(action::READ, app)),
        ("what_bits", BOTH, actor::PROMPT, type_app | 1 << 8),
        ("entry_system", BOTH, actor::PROMPT, action::what(action::TYPE, own)),
        ("entry_text", BOTH, actor::PROMPT, action::what(action::TYPE, text)),
        ("entry_none", BOTH, actor::PROMPT, action::what(action::TYPE, u32::MAX)),
    ];
    for (check, rights, by, what) in refusals {
        line(check, refused(grant_create(spare, rights, by, what)));
    }
    seen("end_kept", wait(spare, READABLE, DEADLINE_NOW));

    // Revoked: nothing goes through the handle, the message that waited for
    // the end is gone with the end it carried, and the other side sees the
    // end closed.
    let (held, held_far) = channel_create().ok()?;
    line("queue", channel_write(far, b"late", &[HandleItem { handle: held, rights: BOTH }]));
    line("revoke", grant_revoke(control, actor::PROMPT));
    line("write_after", channel_write(grant, b"ping", &[]));
    read("read_after", grant);
    seen("wait_after", wait(grant, READABLE, DEADLINE_NEVER));
    seen_of_many("wait_many_after", grant, DEADLINE_NEVER);
    seen("peer", wait(far, PEER_CLOSED, DEADLINE_NEVER));
    seen("queued", wait(held_far, PEER_CLOSED, DEADLINE_NEVER));
    line("write_far", channel_write(far, b"gone", &[]));
    line("revoke_again", grant_revoke(control, actor::PROMPT));

    // A second grant, whose handle is closed: the end goes with it.
    let (grant, control) = granted("second", spare, action::what(action::START, app))?;
    line("close", handle_close(grant));
    seen("peer_closed", wait(spare_far, PEER_CLOSED, DEADLINE_NEVER));
    line("revoke_closed", grant_revoke(control, actor::PROMPT));

    // A third, which the desktop's name revokes: the person's hands-off.
    let (near, far) = channel_create().ok()?;
    let (grant, control) = granted("third", near, action::what(action::SEE, app))?;
    line("hands_off", grant_revoke(control, actor::DESKTOP));
    seen("hands_off_wait", wait(grant, READABLE, DEADLINE_NEVER));
    seen("hands_off_peer", wait(far, PEER_CLOSED, DEADLINE_NEVER));
    Some(())
}

/// The bytes between two `LINK echoed` lines.
const MARK: usize = 16_384;
/// What the host sends at first, and what it sends while the probe sleeps
/// (docs/13 section 9.9).
const FIRST: usize = 65_536;
const SECOND: usize = 16_384;
/// The most one `link_write` takes.
const BLOCK: usize = LINK_WRITE_MAX as usize;

/// One line of a check of the link that ends in a status.
fn link_line(check: &str, status: Status) {
    out!("LINK {}={}", check, status.name());
}

/// One line of a wait for the link: the signals that are set, or why there
/// are none.
fn link_seen(check: &str, result: Result<u32, Status>) {
    match result {
        Ok(set) => out!("LINK {}={}", check, set),
        Err(status) => link_line(check, status),
    }
}

/// Sends the bytes back, 256 at a time. `None`: the port did not take one.
fn send_back(link: u32, bytes: &[u8]) -> Option<()> {
    bytes.chunks(BLOCK).all(|block| link_write(link, block) == Ok(block.len())).then_some(())
}

/// Reads and sends back until `until` bytes have gone back in all, with a
/// line each time `MARK` more have.
fn echo(link: u32, echoed: &mut usize, until: usize) -> Option<()> {
    let mut block = [0u8; BLOCK];
    while *echoed < until {
        // No read goes over a mark: its line comes when exactly that many
        // bytes are back, and no later byte is on its way.
        let most = BLOCK.min(MARK - *echoed % MARK);
        let count = link_read(link, &mut block[..most]).ok()?;
        send_back(link, &block[..count])?;
        *echoed += count;
        if *echoed % MARK == 0 {
            out!("LINK echoed={}", *echoed);
        }
    }
    Some(())
}

/// The checks of `m4-link` (docs/13 sections 8.1 and 9.9). `link` is the
/// handle `init` gives `modeld`: to read and to write, and no more.
fn link(link: u32) -> Option<()> {
    link_line("read_none", refused(link_read(link, &mut [])));
    link_line("write_none", refused(link_write(link, &[])));
    link_line("write_long", refused(link_write(link, &[0u8; BLOCK + 1])));
    link_line("duplicate", refused(handle_duplicate(link, READ)));
    link_seen("idle", wait(link, READABLE, DEADLINE_NOW));
    // The host sends nothing before this line: a byte that arrived while
    // the kernel checked the port would have made the port look absent.
    out!("LINK ready");
    link_seen("wait", wait(link, READABLE, DEADLINE_NEVER));
    let mut items = [WaitItem { handle: link, signals: READABLE, observed: 0 }];
    link_seen("wait_many", wait_many(&mut items, DEADLINE_NEVER).map(|_| items[0].observed));

    let mut echoed = 0;
    echo(link, &mut echoed, FIRST)?;
    // Nothing is read for two seconds, in which the host sends on: the
    // kernel's ring fills, and what does not fit waits outside it.
    sleep(2_000_000_000);
    let mut ring = [0u8; LINK_RING];
    let count = link_read(link, &mut ring).ok()?;
    out!("LINK slept ring={}", count);
    send_back(link, &ring[..count])?;
    echoed += count;
    echo(link, &mut echoed, FIRST + SECOND)
}

fn main() -> i32 {
    let mut bytes = [0u8; MAX_MESSAGE];
    let mut handles = [0u32; 1];
    let launch = match recv(BOOTSTRAP, &mut bytes, &mut handles) {
        Ok((Some(Msg::Launch { scenario, registry_id, .. }), count)) => Some((scenario, registry_id, count)),
        _ => None,
    };
    let done = match launch {
        Some((SCENARIO_M4_CHGRANT, own, 0)) => chgrant(own).is_some(),
        Some((SCENARIO_M4_LINK, _, 1)) => link(handles[0]).is_some(),
        _ => false,
    };
    out!("PROBE_END done={}", u8::from(done));
    i32::from(!done)
}
