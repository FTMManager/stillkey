//! `permd` (docs/11 section 9, docs/04 section 4.1): the permission broker.
//! An app asks it for a file by path; when the decider allows, `permd` opens
//! the file, makes a grant and sends the app the grant's handle. It keeps
//! the control handle, with which the grant is revoked.
//!
//! A client is the channel `init` sent with *new client*. Nothing in a
//! request says who asks.
//!
//! Under a test a policy decides. Otherwise a person does: `permd` asks
//! `shell` on the prompt channel and waits for its answer, and on the
//! grant-admin channel it tells `shell` what it issued and what waits,
//! and revokes a grant when told to.
//!
//! Beside the desktop (docs/12 section 9.2) the far ends of those two
//! channels are `desktop`'s and the Workbench's. The messages are the same;
//! the audit log then names the prompt for an answer and the Workbench for
//! a revocation.

#![no_std]
#![no_main]

use libstill::abi::diag::{AUDIT_ASKED, AUDIT_DENIED, AuditNote};
use libstill::abi::msg::{LAUNCH_DESKTOP, MAX_MESSAGE, MAX_PATH, Msg, OUTCOME_GRANTED, OUTCOME_NO_FILE};
use libstill::abi::rights::{DUPLICATE, GRANT, READ};
use libstill::abi::signals::{PEER_CLOSED, READABLE};
use libstill::abi::{
    DEADLINE_NEVER, FIRST_HANDLE, HandleItem, MESSAGE_MAX_BYTES, MESSAGE_MAX_HANDLES, Status, TICK_NS, WAIT_MANY_MAX,
    WaitItem, action, actor, reason,
};
use libstill::{
    Dir, StaticCell, channel_write, clock, diag_note, grant_create, grant_revoke, handle_close, out, recv, send, sleep,
    wait_many,
};
use sk_broker::Path;
use sk_broker::admin::{self, Issued, Room, Table};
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
/// The ticks `permd` gives `shell` to take a part of a list off a full
/// queue before it gives the list up.
const LIST_PATIENCE_TICKS: u32 = 100;

// The tables are too large for the stack.
static CLIENTS: StaticCell<Clients> = StaticCell::new(Clients::new());
static ISSUED: StaticCell<Table> = StaticCell::new(Table::new());
static MESSAGE: StaticCell<[u8; INBOX]> = StaticCell::new([0; INBOX]);

/// Where a message can come from.
#[derive(Clone, Copy)]
enum Source {
    Init,
    /// `shell`, with an answer.
    Prompt,
    /// `shell`, with a question about grants or an order to revoke one.
    Admin,
    /// The client at this place of the table.
    Client(usize),
}

/// What `init` can tell `permd`.
enum FromInit {
    NewClient { pid: u64, registry_id: u32, channel: u32 },
    Cue { pid: u64, code: u32 },
    Nothing,
}

/// How a decision came out.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Decided {
    Refused,
    Granted,
    /// Allowed, but the path names no file.
    NoFile,
    /// Allowed, and it came to nothing; the audit log says why.
    Failed,
}

struct Broker {
    root: Dir,
    /// A `Diag` handle that writes audit notes.
    diag: u32,
    /// What decides under a test. Without it a person does, at the shell.
    policy: Option<Policy>,
    /// The person answers at `desktop`'s prompt and revokes in the
    /// Workbench, and the audit log says so.
    desktop: bool,
    /// `false` once `init`'s end of the bootstrap channel is gone.
    init: bool,
    /// The asking end of the prompt channel; `None` once `shell` is gone.
    prompt: Option<u32>,
    /// This side of the grant-admin channel.
    admin: Option<u32>,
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
        match grant_create(file.value(), rights, who, 0) {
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
    fn decide(&mut self, place: usize, allow: bool, who: u32) -> Decided {
        let Some(client) = self.clients.get(place).copied() else {
            return Decided::Failed;
        };
        let Some(waiting) = self.clients.decided(place) else {
            return Decided::Failed;
        };
        let path = waiting.path;
        if !allow {
            self.refuse(client.pid, client.channel, who, reason::NONE, path.bytes());
            return Decided::Refused;
        }
        let rights = if self.policy.is_some_and(|policy| policy.with_duplicate()) { READ | DUPLICATE } else { READ };
        let (grant, grant_id) = match self.issue(client.pid, &path, rights, who) {
            Ok(made) => made,
            Err(why) => {
                self.refuse(client.pid, client.channel, actor::PERMD, why, path.bytes());
                return if why == reason::NO_FILE { Decided::NoFile } else { Decided::Failed };
            }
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
            return Decided::Failed;
        }
        Decided::Granted
    }

    /// Sends `shell` a message about a request. `false` when it did not go.
    fn tell(&self, msg: &Msg) -> bool {
        self.prompt.is_some_and(|prompt| send(prompt, msg, &[]) == Status::Ok)
    }

    /// Puts the request that waits for the client at `place` to the person
    /// at the shell. If nobody can be asked, the request is refused.
    fn ask(&mut self, place: usize, request_id: u64, path: &Path) {
        let Some(client) = self.clients.get(place).copied() else {
            return;
        };
        let ask = Msg::Ask {
            request_id,
            pid: client.pid,
            registry_id: client.registry_id,
            action: action::READ,
            path: path.bytes(),
        };
        if !self.tell(&ask) && self.clients.decided(place).is_some() {
            self.refuse(client.pid, client.channel, actor::PERMD, reason::BUSY, path.bytes());
        }
    }

    /// The person's answer to the request `request_id`. An answer to a
    /// request that no longer waits changes nothing.
    fn answered(&mut self, request_id: u64, allow: bool) {
        let Some(place) = self.clients.by_request(request_id) else {
            return;
        };
        let who = if self.desktop { actor::PROMPT } else { actor::SHELL };
        // What became of an allowance, for the person who gave it.
        let told = match self.decide(place, allow, who) {
            Decided::Refused => return,
            Decided::Granted => Msg::Outcome { request_id, outcome: OUTCOME_GRANTED },
            Decided::NoFile => Msg::Outcome { request_id, outcome: OUTCOME_NO_FILE },
            Decided::Failed => Msg::Cancel { request_id },
        };
        let _ = self.tell(&told);
    }

    /// `shell` is gone and `init` starts no other: what waits is refused,
    /// as every later request will be.
    fn nobody_decides(&mut self) {
        if let Some(prompt) = self.prompt.take() {
            handle_close(prompt);
        }
        while let Some((place, _)) = self.clients.oldest_waiting() {
            let (Some(client), Some(waiting)) = (self.clients.get(place).copied(), self.clients.decided(place)) else {
                break;
            };
            self.refuse(client.pid, client.channel, actor::PERMD, reason::BUSY, waiting.path.bytes());
        }
    }

    /// Something happened on the prompt channel.
    fn from_prompt(&mut self, observed: u32) {
        let Some(prompt) = self.prompt else {
            return;
        };
        if observed & READABLE == 0 {
            return self.nobody_decides();
        }
        let mut handles = [0u32; HANDLES];
        let answer = match recv(prompt, &mut self.message[..], &mut handles) {
            Ok((msg, count)) => {
                // An answer brings no handle.
                handles[..count].iter().for_each(|&handle| _ = handle_close(handle));
                match msg {
                    Some(Msg::Answer { request_id, allow }) if count == 0 => Some((request_id, allow != 0)),
                    _ => None,
                }
            }
            Err(failed) if failed.status == Status::PeerClosed => return self.nobody_decides(),
            Err(_) => None,
        };
        if let Some((request_id, allow)) = answer {
            self.answered(request_id, allow);
        }
    }

    /// Sends `shell` the whole list of the issued grants, or of the
    /// requests that wait, in as many messages as it takes.
    fn list(&mut self, admin: u32, grants: bool) {
        let mut after = 0;
        loop {
            let mut bytes = [0u8; MAX_MESSAGE];
            let part = match grants {
                true => admin::grant_list(self.issued, after, &mut bytes),
                false => admin::waiting_list(self.clients, after, &mut bytes),
            };
            let Some(part) = part else {
                return;
            };
            // `shell` reads the parts as they come. A full queue is given
            // a moment; a list that does not go is given up, and `shell`
            // sees that it has no end.
            let mut sent = Status::NoMemory;
            for _ in 0..LIST_PATIENCE_TICKS {
                sent = channel_write(admin, &bytes[..part.len], &[]);
                if sent != Status::NoMemory {
                    break;
                }
                sleep(TICK_NS);
            }
            if sent != Status::Ok || part.remaining == 0 || part.last <= after {
                return;
            }
            after = part.last;
        }
    }

    /// Something happened on the grant-admin channel.
    fn from_admin(&mut self, observed: u32) {
        let Some(admin) = self.admin else {
            return;
        };
        let mut gone = observed & READABLE == 0;
        let mut handles = [0u32; HANDLES];
        let mut revoke = None;
        let mut list = None;
        if !gone {
            match recv(admin, &mut self.message[..], &mut handles) {
                Ok((msg, count)) => {
                    handles[..count].iter().for_each(|&handle| _ = handle_close(handle));
                    match msg {
                        Some(Msg::ListGrants) if count == 0 => list = Some(true),
                        Some(Msg::ListWaiting) if count == 0 => list = Some(false),
                        Some(Msg::RevokeGrant { grant_id }) if count == 0 => revoke = Some(grant_id),
                        _ => {}
                    }
                }
                Err(failed) => gone = failed.status == Status::PeerClosed,
            }
        }
        if gone {
            handle_close(admin);
            self.admin = None;
            return;
        }
        if let Some(grants) = list {
            self.list(admin, grants);
        }
        if let Some(grant_id) = revoke {
            // The grant is over, so `permd` no longer lists it.
            let status = match self.issued.get(grant_id).copied() {
                Some(entry) => {
                    let who = if self.desktop { actor::WORKBENCH } else { actor::SHELL };
                    let status = grant_revoke(entry.control, who);
                    self.give_up(grant_id);
                    status
                }
                None => Status::NotFound,
            };
            let _ = send(admin, &Msg::RevokeResult { status: status as u32 }, &[]);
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
            Step::Ask { request_id, path } => {
                self.note(AUDIT_ASKED, client.pid, actor::PERMD, reason::NONE, path.bytes());
                match self.policy {
                    Some(policy) => _ = self.decide(place, policy.decide(path.bytes()), policy.actor()),
                    // Without a policy the request waits for a person.
                    None => self.ask(place, request_id, &path),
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
            // The person at the shell need not answer it any more.
            let _ = self.tell(&Msg::Cancel { request_id: waiting.request_id });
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

    /// Waits on `init`, on `shell` and on every client, and serves whoever
    /// has something.
    fn serve(&mut self) -> ! {
        loop {
            let mut sources = [(Source::Init, 0u32); CLIENTS_MAX + 3];
            let mut total = 0;
            let fixed = [
                (Source::Init, self.init.then_some(BOOTSTRAP)),
                (Source::Prompt, self.prompt),
                (Source::Admin, self.admin),
            ];
            for (source, handle) in fixed {
                if let Some(handle) = handle {
                    sources[total] = (source, handle);
                    total += 1;
                }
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
                        Source::Prompt => self.from_prompt(item.observed),
                        Source::Admin => self.from_admin(item.observed),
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
    let (scenario, flags) = match recv(BOOTSTRAP, &mut bytes, &mut handles) {
        Ok((Some(Msg::Launch { scenario, flags, .. }), 4)) => (scenario, flags),
        _ => {
            out!("SK:PERMD:ERROR text=\"no launch message\"");
            return 1;
        }
    };
    let (Some(clients), Some(issued), Some(message)) = (CLIENTS.take(), ISSUED.take(), MESSAGE.take()) else {
        return 1;
    };
    let mut broker = Broker {
        root: Dir::of(handles[0]),
        diag: handles[1],
        policy: Policy::of_scenario(scenario),
        desktop: flags & LAUNCH_DESKTOP != 0,
        init: true,
        prompt: Some(handles[2]),
        admin: Some(handles[3]),
        clients,
        issued,
        message,
    };
    if let Some(policy) = broker.policy {
        out!("SK:PERMD:POLICY name={}", policy.name());
    }
    broker.serve()
}
