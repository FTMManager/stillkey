//! `permd` (docs/11 section 9, docs/04 section 4.1): the permission broker.
//! An app asks it for a file by path; when the decider allows, `permd` opens
//! the file, makes a grant and sends the app the grant's handle. It keeps
//! the control handle, with which the grant is revoked.
//!
//! A client is the channel `init` sent with *new client*. Nothing in a
//! request says who asks.

#![no_std]
#![no_main]

use libstill::abi::diag::{AUDIT_ASKED, AUDIT_DENIED, AuditNote};
use libstill::abi::msg::{MAX_MESSAGE, MAX_PATH, Msg};
use libstill::abi::rights::{DUPLICATE, GRANT, READ};
use libstill::abi::signals::{PEER_CLOSED, READABLE};
use libstill::abi::{
    DEADLINE_NEVER, FIRST_HANDLE, HandleItem, MESSAGE_MAX_BYTES, MESSAGE_MAX_HANDLES, Status, TICK_NS, WAIT_MANY_MAX,
    WaitItem, action, actor, reason,
};
use libstill::{
    Dir, StaticCell, clock, diag_note, grant_create, grant_revoke, handle_close, out, recv, send, sleep, wait_many,
};
use sk_broker::Path;
use sk_broker::admin::{Issued, Room, Table};
use sk_broker::clients::{CLIENTS_MAX, Clients, Step};
use sk_broker::policy::{Action, Policy};

libstill::entry!(main);

/// The channel to `init`.
const BOOTSTRAP: u32 = FIRST_HANDLE;
/// The longest message a channel carries, and the most handles: `permd`
/// must be able to take any message off a queue to drop it.
const INBOX: usize = MESSAGE_MAX_BYTES as usize;
const HANDLES: usize = MESSAGE_MAX_HANDLES as usize;
const WAIT_ITEMS: usize = WAIT_MANY_MAX as usize;

// The tables are too large for the stack.
static CLIENTS: StaticCell<Clients> = StaticCell::new(Clients::new());
static ISSUED: StaticCell<Table> = StaticCell::new(Table::new());
static MESSAGE: StaticCell<[u8; INBOX]> = StaticCell::new([0; INBOX]);

/// Where a message can come from.
#[derive(Clone, Copy)]
enum Source {
    Init,
    /// The client at this place of the table.
    Client(usize),
}

/// What `init` can tell `permd`.
enum FromInit {
    NewClient { pid: u64, registry_id: u32, channel: u32 },
    Cue { pid: u64, code: u32 },
    Nothing,
}

struct Broker {
    root: Dir,
    /// A `Diag` handle that writes audit notes.
    diag: u32,
    /// What decides under a test. Without it a person does, at the shell.
    policy: Option<Policy>,
    /// `false` once `init`'s end of the bootstrap channel is gone.
    init: bool,
    clients: &'static mut Clients,
    issued: &'static mut Table,
    message: &'static mut [u8; INBOX],
}

impl Broker {
    /// An `asked` or `denied` entry in the audit log. The path is the one
    /// the app sent; the kernel keeps 128 bytes of it.
    fn note(&self, kind: u32, pid: u64, who: u32, why: u32, path: &[u8]) {
        if let Some(note) = AuditNote::new(pid, action::READ, who, why, path) {
            let _ = diag_note(self.diag, kind, &note);
        }
    }

    /// Refuses: the entry in the log, then the answer.
    fn refuse(&self, pid: u64, channel: u32, who: u32, why: u32, path: &[u8]) {
        self.note(AUDIT_DENIED, pid, who, why, path);
        let _ = send(channel, &Msg::Reply { status: Status::AccessDenied as u32 }, &[]);
    }

    /// Gives up a grant `permd` issued: closing the control handle revokes
    /// a grant that is still active.
    fn give_up(&mut self, grant_id: u64) {
        if let Ok(entry) = self.issued.remove(grant_id) {
            handle_close(entry.control);
        }
    }

    /// Opens the file and makes the grant. Gives the handle to send, or the
    /// reason to refuse with.
    fn issue(&mut self, pid: u64, path: &Path, rights: u32, who: u32) -> Result<(u32, u64), u32> {
        let file = match self.root.file(path.below_root(), READ | GRANT) {
            Ok(file) => file,
            Err(Status::NotFound) => return Err(reason::NO_FILE),
            Err(_) => return Err(reason::BUSY),
        };
        // `permd` cannot see an app closing a grant's handle, so a process
        // at its limit gives up its own oldest entry for a new one.
        match self.issued.room_for(pid) {
            Room::Free => {}
            Room::Evict(grant_id) => self.give_up(grant_id),
            Room::Full => return Err(reason::BUSY),
        }
        match grant_create(file.value(), rights, who) {
            Ok((grant, control, grant_id)) => {
                self.issued.add(Issued { grant_id, pid, control, path: *path });
                Ok((grant, grant_id))
            }
            // The path names a directory.
            Err(Status::WrongType) => Err(reason::NO_FILE),
            Err(_) => Err(reason::BUSY),
        }
    }

    /// The decision on the request that waits for the client at `place`.
    fn decide(&mut self, place: usize, allow: bool, who: u32) {
        let Some(client) = self.clients.get(place).copied() else {
            return;
        };
        let Some(waiting) = self.clients.decided(place) else {
            return;
        };
        let path = waiting.path;
        if !allow {
            return self.refuse(client.pid, client.channel, who, reason::NONE, path.bytes());
        }
        let rights = if self.policy.is_some_and(|policy| policy.with_duplicate()) { READ | DUPLICATE } else { READ };
        let (grant, grant_id) = match self.issue(client.pid, &path, rights, who) {
            Ok(made) => made,
            Err(why) => return self.refuse(client.pid, client.channel, actor::PERMD, why, path.bytes()),
        };
        // The handle arrives with exactly these rights: without `TRANSFER`
        // the app cannot pass it on.
        let reply = Msg::Reply { status: Status::Ok as u32 };
        let sent = send(client.channel, &reply, &[HandleItem { handle: grant, rights }]);
        if sent != Status::Ok {
            // Nobody received the grant: it ends unseen, and the log says
            // why the request came to nothing.
            handle_close(grant);
            self.give_up(grant_id);
            let why = if sent == Status::PeerClosed { reason::REQUESTER_EXIT } else { reason::BUSY };
            self.note(AUDIT_DENIED, client.pid, actor::PERMD, why, path.bytes());
        }
    }

    /// A request for `path` from the client at `place`, in the order of
    /// docs/11 section 9.
    fn request(&mut self, place: usize, path: &[u8]) {
        let Some(client) = self.clients.get(place).copied() else {
            return;
        };
        match self.clients.request(place, clock(), path) {
            Step::Refuse(why) => self.refuse(client.pid, client.channel, actor::PERMD, why, path),
            Step::Ask { path, .. } => {
                self.note(AUDIT_ASKED, client.pid, actor::PERMD, reason::NONE, path.bytes());
                // Without a policy the request waits for a person.
                if let Some(policy) = self.policy {
                    self.decide(place, policy.decide(path.bytes()), policy.actor());
                }
            }
        }
    }

    /// The client's channel closed: a request that waits is cancelled, and
    /// the control handles of its grants are closed.
    fn client_gone(&mut self, place: usize) {
        let Some(client) = self.clients.gone(place) else {
            return;
        };
        if let Some(waiting) = client.waiting() {
            self.note(AUDIT_DENIED, client.pid, actor::PERMD, reason::REQUESTER_EXIT, waiting.path.bytes());
        }
        handle_close(client.channel);
        while let Some(entry) = self.issued.take_of(client.pid) {
            handle_close(entry.control);
        }
    }

    /// Something happened on the channel of the client at `place`.
    fn from_client(&mut self, place: usize, channel: u32, observed: u32) {
        // The place may have gone to another client since the wait began.
        if self.clients.get(place).map(|client| client.channel) != Some(channel) {
            return;
        }
        if observed & READABLE == 0 {
            return self.client_gone(place);
        }
        let mut handles = [0u32; HANDLES];
        let mut path = [0u8; MAX_PATH];
        let asked = match recv(channel, &mut self.message[..], &mut handles) {
            Ok((msg, count)) => {
                // A request brings no handle.
                handles[..count].iter().for_each(|&handle| _ = handle_close(handle));
                match msg {
                    Some(Msg::Request { action, path: asked }) if count == 0 => {
                        path[..asked.len()].copy_from_slice(asked);
                        Some((action, asked.len()))
                    }
                    // Not a request: dropped, with no answer.
                    _ => None,
                }
            }
            Err(failed) if failed.status == Status::PeerClosed => return self.client_gone(place),
            Err(_) => None,
        };
        match asked {
            Some((action::READ, len)) => self.request(place, &path[..len]),
            // An action nobody can decide on and no log entry can name.
            Some(_) => _ = send(channel, &Msg::Reply { status: Status::InvalidArgs as u32 }, &[]),
            None => {}
        }
    }

    /// A cue from the test run, for the process `pid`.
    fn cue(&mut self, pid: u64, code: u32) {
        let Some(policy) = self.policy else {
            return;
        };
        let Action::RevokeTwice { path } = policy.on_cue(code) else {
            return;
        };
        let Some(entry) = self.issued.newest_for(pid, path).copied() else {
            return;
        };
        let first = grant_revoke(entry.control, policy.actor());
        let second = grant_revoke(entry.control, policy.actor());
        out!("SK:PERMD:REVOKE grant={} first={} second={}", entry.grant_id, first.name(), second.name());
        // The grant is over, so `permd` no longer lists it.
        self.give_up(entry.grant_id);
    }

    /// Something happened on the channel to `init`.
    fn from_init(&mut self, observed: u32) {
        if observed & READABLE == 0 {
            self.init = false;
            return;
        }
        let mut handles = [0u32; HANDLES];
        let told = match recv(BOOTSTRAP, &mut self.message[..], &mut handles) {
            Ok((Some(Msg::NewClient { pid, registry_id }), 1)) => {
                FromInit::NewClient { pid, registry_id, channel: handles[0] }
            }
            Ok((Some(Msg::TestCue { pid, code }), 0)) => FromInit::Cue { pid, code },
            // Anything else is dropped, and what it brought is closed.
            Ok((_, count)) => {
                handles[..count].iter().for_each(|&handle| _ = handle_close(handle));
                FromInit::Nothing
            }
            Err(_) => FromInit::Nothing,
        };
        match told {
            FromInit::NewClient { pid, registry_id, channel } => {
                if self.clients.add(pid, registry_id, channel).is_none() {
                    handle_close(channel);
                }
            }
            FromInit::Cue { pid, code } => self.cue(pid, code),
            FromInit::Nothing => {}
        }
    }

    /// Waits on `init` and on every client, and serves whoever has something.
    fn serve(&mut self) -> ! {
        loop {
            let mut sources = [(Source::Init, 0u32); CLIENTS_MAX + 1];
            let mut total = 0;
            if self.init {
                sources[total] = (Source::Init, BOOTSTRAP);
                total += 1;
            }
            for (place, client) in self.clients.iter() {
                sources[total] = (Source::Client(place), client.channel);
                total += 1;
            }
            if total == 0 {
                sleep(TICK_NS);
                continue;
            }
            // One call waits on 16. With more, each 16 get a tick in turn.
            let deadline = if total <= WAIT_ITEMS { DEADLINE_NEVER } else { clock() + TICK_NS };
            for part in sources[..total].chunks(WAIT_ITEMS) {
                let mut items = [WaitItem::default(); WAIT_ITEMS];
                for (item, &(_, handle)) in items.iter_mut().zip(part) {
                    *item = WaitItem { handle, signals: READABLE | PEER_CLOSED, observed: 0 };
                }
                match wait_many(&mut items[..part.len()], deadline) {
                    Ok(_) => {}
                    Err(Status::TimedOut) => continue,
                    Err(_) => {
                        sleep(TICK_NS);
                        continue;
                    }
                }
                for (item, &(source, handle)) in items[..part.len()].iter().zip(part) {
                    match source {
                        _ if item.observed == 0 => {}
                        Source::Init => self.from_init(item.observed),
                        Source::Client(place) => self.from_client(place, handle, item.observed),
                    }
                }
            }
        }
    }
}

fn main() -> i32 {
    // The launch message: the root, a `Diag` to write notes with, the asking
    // end of the prompt channel and this side of the grant-admin channel.
    let mut bytes = [0u8; MAX_MESSAGE];
    let mut handles = [0u32; 4];
    let scenario = match recv(BOOTSTRAP, &mut bytes, &mut handles) {
        Ok((Some(Msg::Launch { scenario, .. }), 4)) => scenario,
        _ => {
            out!("SK:PERMD:ERROR text=\"no launch message\"");
            return 1;
        }
    };
    let (Some(clients), Some(issued), Some(message)) = (CLIENTS.take(), ISSUED.take(), MESSAGE.take()) else {
        return 1;
    };
    // The prompt channel and the grant-admin channel, `handles[2]` and
    // `handles[3]`, stay open; the shell's side of them is not written yet.
    let mut broker = Broker {
        root: Dir::of(handles[0]),
        diag: handles[1],
        policy: Policy::of_scenario(scenario),
        init: true,
        clients,
        issued,
        message,
    };
    if let Some(policy) = broker.policy {
        out!("SK:PERMD:POLICY name={}", policy.name());
    }
    broker.serve()
}
