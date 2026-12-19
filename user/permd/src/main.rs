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
//!
//! A program declared Outside asks with a list of lines, for files and for
//! actions over apps (docs/13 section 9.2). `desktop` answers the list line
//! by line and sends a control end for each action it allowed; `permd` wraps
//! each end in a grant. `desktop` also gives and takes grants for the
//! person's access sheet, and ends them all on hands-off.

#![no_std]
#![no_main]

use libstill::abi::assist::{Assist, LINES_MAX, Lines, LinesBuf, T_REQUEST_LIST, TAKE_MAX};
use libstill::abi::diag::{AUDIT_ASKED, AUDIT_DENIED, AuditNote};
use libstill::abi::msg::{LAUNCH_DESKTOP, MAX_MESSAGE, Msg, OUTCOME_GRANTED, OUTCOME_NO_FILE};
use libstill::abi::rights::{DUPLICATE, GRANT, READ, WRITE};
use libstill::abi::signals::{PEER_CLOSED, READABLE};
use libstill::abi::{
    DEADLINE_NEVER, FIRST_HANDLE, HandleItem, MESSAGE_MAX_BYTES, MESSAGE_MAX_HANDLES, Status, TICK_NS, WAIT_MANY_MAX,
    WaitItem, action, actor, reason,
};
use libstill::{
    Dir, StaticCell, channel_read, channel_write, clock, diag_note, file_stat, grant_create, grant_revoke,
    handle_close, out, recv, send, send_assist, sleep, wait_many,
};
use sk_broker::Path;
use sk_broker::admin::{self, Issued, Room, Table};
use sk_broker::clients::{CLIENTS_MAX, Client, Clients, ListStep, Step};
use sk_broker::lines::{Entries, Fate, List, OBJECT_MAX, Tally, Told, object};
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

/// What `shell` or `desktop` can tell `permd` on the prompt channel.
enum FromPrompt {
    Answer { request_id: u64, allow: bool },
    AnswerList { request_id: u64, allow: u32, unserved: u32 },
    Give { pid: u64 },
    Take { count: usize, ids: [u64; TAKE_MAX] },
    HandsOff,
    Nothing,
}

/// What a client can ask.
enum Asked {
    /// To read one file.
    Path,
    List,
    /// What nobody can decide on and no log entry can name.
    Bad,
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
    /// The image entries of the registry's rows: which client is declared
    /// Outside, and what a grant over an app names.
    entries: Entries,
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

    /// An `asked` or `denied` entry about one line of a list: its object is
    /// the path of a `read`, and `app:` with the target of any other line.
    fn note_line(&self, kind: u32, pid: u64, who: u32, why: u32, code: u32, target: &[u8]) {
        let mut text = [0u8; OBJECT_MAX];
        if let Some(note) = AuditNote::new(pid, code, who, why, object(code, target, &mut text)) {
            let _ = diag_note(self.diag, kind, &note);
        }
    }

    /// The `denied` entries of the lines that never reach a person.
    fn note_refusals(&self, pid: u64, list: &List) {
        for (index, line) in list.lines().iter().enumerate() {
            if let Some(why) = list.refused(index) {
                self.note_line(AUDIT_DENIED, pid, actor::PERMD, why, line.action, line.target);
            }
        }
    }

    /// Tells a client that no line of its list was granted.
    fn reply_none(&self, channel: u32, count: u32, plain: bool) {
        let denied = Status::AccessDenied as u32;
        let _ = match plain {
            true => send(channel, &Msg::Reply { status: denied }, &[]),
            false => send_assist(channel, &Assist::ReplyList { count, statuses: [denied; LINES_MAX] }, &[]),
        };
    }

    /// The list that waits for the client at `place` gets no answer from a
    /// person: every line that was asked is denied in this name, and the
    /// client is told.
    fn refuse_list(&mut self, place: usize, who: u32, why: u32) {
        let (Some(client), Some(waiting)) = (self.clients.get(place).copied(), self.clients.decided_list(place)) else {
            return;
        };
        let list = waiting.list;
        for line in list.asked().filter_map(|(index, _)| list.lines().get(index)) {
            self.note_line(AUDIT_DENIED, client.pid, who, why, line.action, line.target);
        }
        self.reply_none(client.channel, list.count() as u32, list.plain);
    }

    /// Makes a grant over a control end, for one action over the app at
    /// `row` of the registry. An end that cannot be wrapped is closed.
    fn wrap(&mut self, pid: u64, end: u32, code: u32, row: u32) -> Result<(u32, u64), u32> {
        let made = match (self.entries.entry(row), self.issued.room_for(pid)) {
            (None, _) | (_, Room::Full) => None,
            (Some(entry), room) => {
                if let Room::Evict(grant_id) = room {
                    self.give_up(grant_id);
                }
                grant_create(end, READ | WRITE, actor::PROMPT, action::what(code, entry)).ok()
            }
        };
        match made {
            // The grant holds the end now.
            Some((grant, control, grant_id)) => {
                self.issued.add(Issued { grant_id, pid, control, path: Path::EMPTY });
                Ok((grant, grant_id))
            }
            None => {
                handle_close(end);
                Err(reason::BUSY)
            }
        }
    }

    /// Carries out what was decided for each line of a list of `client`, and
    /// tells the client. Every control end of `ends` is wrapped in a grant or
    /// closed. `given`: nobody asked (the access sheet), and the client is
    /// sent the lines that were granted and nothing about the others. Gives
    /// what `desktop` is told.
    fn settle(&mut self, client: Client, list: List, fates: &[Fate; LINES_MAX], ends: &[u32], given: bool) -> Told {
        let who = if self.desktop { actor::PROMPT } else { actor::SHELL };
        let mut statuses = [Status::AccessDenied as u32; LINES_MAX];
        // What was granted: the handle to send, the grant's id, the line's
        // place in the list, and the line.
        let mut items = [HandleItem::default(); LINES_MAX];
        let mut ids = [0u64; LINES_MAX];
        let mut places = [0usize; LINES_MAX];
        let mut granted = LinesBuf::new(LINES_MAX);
        let mut made = 0;
        let mut used = [false; HANDLES];
        let mut tally = Tally::default();
        for (index, (line, fate)) in list.lines().iter().zip(fates).enumerate() {
            let issued = match *fate {
                // Refused when the list came, with its entry in the log.
                Fate::None | Fate::Refused(_) => continue,
                Fate::Denied => Err((who, reason::NONE)),
                Fate::Unserved => Err((actor::PERMD, reason::BUSY)),
                Fate::Read(path) => match self.issue(client.pid, &path, READ, who) {
                    Ok((grant, grant_id)) => Ok((grant, READ, grant_id)),
                    Err(why) => Err((actor::PERMD, why)),
                },
                Fate::Wrap { action, row, end } => match ends.get(end) {
                    Some(&control) => {
                        used[end] = true;
                        match self.wrap(client.pid, control, action, row) {
                            Ok((grant, grant_id)) => Ok((grant, READ | WRITE, grant_id)),
                            Err(why) => Err((actor::PERMD, why)),
                        }
                    }
                    None => Err((actor::PERMD, reason::BUSY)),
                },
            };
            match issued {
                // The handle arrives with exactly these rights: without
                // `TRANSFER` the client cannot pass it on.
                Ok((handle, rights, grant_id)) => {
                    statuses[index] = Status::Ok as u32;
                    (items[made], ids[made], places[made]) = (HandleItem { handle, rights }, grant_id, index);
                    granted.push(line.action, line.target);
                    made += 1;
                }
                Err((by, why)) => {
                    self.note_line(AUDIT_DENIED, client.pid, by, why, line.action, line.target);
                    if *fate != Fate::Denied {
                        tally.failed(why);
                    }
                }
            }
        }
        // An end that the answer has no line for.
        ends.iter().zip(used).filter(|(_, used)| !used).for_each(|(&end, _)| _ = handle_close(end));
        let sent = match (given, list.plain) {
            (true, _) if made == 0 => return tally.told(),
            (true, _) => send_assist(client.channel, &Assist::Given { lines: granted.lines() }, &items[..made]),
            (false, true) => send(client.channel, &Msg::Reply { status: statuses[0] }, &items[..made]),
            (false, false) => {
                let reply = Assist::ReplyList { count: list.count() as u32, statuses };
                send_assist(client.channel, &reply, &items[..made])
            }
        };
        for at in 0..made {
            if sent == Status::Ok {
                tally.granted();
                continue;
            }
            // Nobody received the grant: it ends unseen, and the log says
            // why the line came to nothing.
            handle_close(items[at].handle);
            self.give_up(ids[at]);
            let why = if sent == Status::PeerClosed { reason::REQUESTER_EXIT } else { reason::BUSY };
            if let Some(line) = list.lines().get(places[at]) {
                self.note_line(AUDIT_DENIED, client.pid, actor::PERMD, why, line.action, line.target);
            }
            tally.failed(why);
        }
        tally.told()
    }

    /// A list of lines from the client at `place` (docs/13 section 9.2).
    /// `plain`: it came as a request for one file, and is answered as one.
    fn request_list(&mut self, place: usize, lines: Lines<'_>, plain: bool) {
        let Some(client) = self.clients.get(place).copied() else {
            return;
        };
        let outside = self.entries.outside(client.registry_id);
        match self.clients.request_list(place, clock(), outside, lines, plain) {
            ListStep::Malformed => _ = send(client.channel, &Msg::Reply { status: Status::InvalidArgs as u32 }, &[]),
            ListStep::Refuse(why) => {
                // One entry for the whole list, which names its first line.
                match lines.iter().find(|line| action::name(line.action).is_some()) {
                    Some(line) => self.note_line(AUDIT_DENIED, client.pid, actor::PERMD, why, line.action, line.target),
                    None => self.note(AUDIT_DENIED, client.pid, actor::PERMD, why, b"-"),
                }
                self.reply_none(client.channel, lines.count(), plain);
            }
            ListStep::Reply(list) => {
                self.note_refusals(client.pid, &list);
                self.reply_none(client.channel, list.count() as u32, plain);
            }
            ListStep::Ask { request_id, list } => {
                self.note_refusals(client.pid, &list);
                for line in list.asked().filter_map(|(index, _)| list.lines().get(index)) {
                    self.note_line(AUDIT_ASKED, client.pid, actor::PERMD, reason::NONE, line.action, line.target);
                }
                let asked = list.asked_lines();
                let ask = Assist::AskList {
                    request_id,
                    pid: client.pid,
                    registry_id: client.registry_id,
                    outside: 1,
                    lines: asked.lines(),
                };
                // Only `desktop` has a sheet for a list. Under a test policy
                // and at the shell nobody can be asked.
                let put = self.desktop
                    && self.policy.is_none()
                    && self.prompt.is_some_and(|prompt| send_assist(prompt, &ask, &[]) == Status::Ok);
                if !put {
                    self.refuse_list(place, actor::PERMD, reason::BUSY);
                }
            }
        }
    }

    /// The person's answer to the list `request_id`, with the control ends
    /// that came for the lines over apps. An answer to a list that no longer
    /// waits changes nothing, and its ends are closed.
    fn answered_list(&mut self, request_id: u64, allow: u32, unserved: u32, ends: &[u32]) {
        let waited = self.clients.by_list(request_id).and_then(|place| {
            let client = self.clients.get(place).copied()?;
            Some((client, self.clients.decided_list(place)?))
        });
        let Some((client, waiting)) = waited else {
            return ends.iter().for_each(|&end| _ = handle_close(end));
        };
        let fates = waiting.list.answered(allow, unserved, ends.len());
        // What became of what the person allowed, for the person.
        let told = match self.settle(client, waiting.list, &fates, ends, false) {
            Told::Nothing => return,
            Told::Granted => Msg::Outcome { request_id, outcome: OUTCOME_GRANTED },
            Told::NoFile => Msg::Outcome { request_id, outcome: OUTCOME_NO_FILE },
            Told::Failed => Msg::Cancel { request_id },
        };
        let _ = self.tell(&told);
    }

    /// The access sheet: the person ticked these lines for the process
    /// `pid`, which must be a client declared Outside. Nobody asked, so
    /// there is no `asked` entry; the grants are issued as an answer's are.
    fn give(&mut self, pid: u64, lines: Lines<'_>, ends: &[u32]) {
        let client = self.clients.iter().map(|(_, client)| *client).find(|client| client.pid == pid);
        let client = client.filter(|client| self.entries.outside(client.registry_id));
        let (Some(client), Some(list)) = (client, List::of(lines, false)) else {
            return ends.iter().for_each(|&end| _ = handle_close(end));
        };
        self.note_refusals(client.pid, &list);
        let fates = list.answered(u32::MAX, 0, ends.len());
        self.settle(client, list, &fates, ends, true);
    }

    /// The access sheet: the ticks of these grants were removed.
    fn take(&mut self, ids: &[u64]) {
        for &grant_id in ids {
            if let Some(entry) = self.issued.get(grant_id).copied() {
                let _ = grant_revoke(entry.control, actor::PROMPT);
                self.give_up(grant_id);
            }
        }
    }

    /// Hands-off (docs/13 section 8.6): every grant of a client declared
    /// Outside is revoked in `desktop`'s name, files included, every list
    /// of such a client that waits is refused, and `desktop` is told how
    /// many grants were revoked.
    fn hands_off(&mut self) {
        let mut revoked = 0u32;
        for place in 0..CLIENTS_MAX {
            let client = self.clients.get(place).copied().filter(|client| self.entries.outside(client.registry_id));
            let Some(client) = client else {
                continue;
            };
            while let Some(entry) = self.issued.take_of(client.pid) {
                // A grant the client has let go of is over already.
                if grant_revoke(entry.control, actor::DESKTOP) == Status::Ok {
                    revoked += 1;
                }
                handle_close(entry.control);
            }
            self.refuse_list(place, actor::DESKTOP, reason::HANDS_OFF);
        }
        if let Some(prompt) = self.prompt {
            let _ = send_assist(prompt, &Assist::HandsOffDone { revoked }, &[]);
        }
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
        while let Some((place, _)) = self.clients.next_list(0) {
            self.refuse_list(place, actor::PERMD, reason::BUSY);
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
        let (len, count) = match channel_read(prompt, &mut self.message[..], &mut handles) {
            Ok(read) => read,
            Err(failed) if failed.status == Status::PeerClosed => return self.nobody_decides(),
            Err(_) => return,
        };
        let came = &handles[..count];
        let bytes = &self.message[..len];
        // The lines of a `Give` are copied out of the buffer, which the next
        // read uses.
        let mut lines = LinesBuf::new(LINES_MAX);
        let told = match (Msg::decode(bytes), Assist::decode(bytes)) {
            // An answer brings no handle.
            (Some(Msg::Answer { request_id, allow }), _) if count == 0 => {
                FromPrompt::Answer { request_id, allow: allow != 0 }
            }
            // Only `desktop` says these.
            (_, Some(said)) if self.desktop => match said {
                Assist::AnswerList { request_id, allow, unserved } => {
                    FromPrompt::AnswerList { request_id, allow, unserved }
                }
                Assist::Give { pid, lines: given } => {
                    given.iter().for_each(|line| _ = lines.push(line.action, line.target));
                    FromPrompt::Give { pid }
                }
                Assist::Take { count: taken, ids } if count == 0 => FromPrompt::Take { count: taken as usize, ids },
                Assist::HandsOff if count == 0 => FromPrompt::HandsOff,
                _ => FromPrompt::Nothing,
            },
            _ => FromPrompt::Nothing,
        };
        match told {
            FromPrompt::Answer { request_id, allow } => self.answered(request_id, allow),
            FromPrompt::AnswerList { request_id, allow, unserved } => {
                self.answered_list(request_id, allow, unserved, came)
            }
            FromPrompt::Give { pid } => self.give(pid, lines.lines(), came),
            FromPrompt::Take { count, ids } => self.take(&ids[..count.min(TAKE_MAX)]),
            FromPrompt::HandsOff => self.hands_off(),
            // Anything else is dropped, and what it brought is closed.
            FromPrompt::Nothing => came.iter().for_each(|&handle| _ = handle_close(handle)),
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
        // A list that waits is cancelled line by line.
        if let Some(waiting) = client.waiting_list() {
            let list = waiting.list;
            for line in list.asked().filter_map(|(index, _)| list.lines().get(index)) {
                let why = reason::REQUESTER_EXIT;
                self.note_line(AUDIT_DENIED, client.pid, actor::PERMD, why, line.action, line.target);
            }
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
        let (len, count) = match channel_read(channel, &mut self.message[..], &mut handles) {
            Ok(read) => read,
            Err(failed) if failed.status == Status::PeerClosed => return self.client_gone(place),
            Err(_) => return,
        };
        // A request brings no handle.
        handles[..count].iter().for_each(|&handle| _ = handle_close(handle));
        let bytes = &self.message[..len];
        // What is asked is copied out of the buffer, which the next read
        // uses: the path of a request as a list of one line.
        let mut lines = LinesBuf::new(LINES_MAX);
        let asked = match (Msg::decode(bytes), Assist::decode(bytes)) {
            // Not a request: dropped, with no answer.
            _ if count != 0 => Asked::Nothing,
            (Some(Msg::Request { action: action::READ, path }), _) if lines.push(action::READ, path) => Asked::Path,
            (Some(Msg::Request { .. }), _) => Asked::Bad,
            (_, Some(Assist::RequestList { lines: sent })) => {
                sent.iter().for_each(|line| _ = lines.push(line.action, line.target));
                Asked::List
            }
            // It says it is a list and is none: more lines than eight, or
            // targets that are too long together.
            _ if bytes.get(..4) == Some(&T_REQUEST_LIST.to_le_bytes()[..]) => Asked::Bad,
            _ => Asked::Nothing,
        };
        let outside = self.clients.get(place).is_some_and(|client| self.entries.outside(client.registry_id));
        match (asked, lines.lines().get(0)) {
            // A request of a program declared Outside is a list of one line.
            (Asked::Path, Some(_)) if outside => self.request_list(place, lines.lines(), true),
            (Asked::Path, Some(line)) => self.request(place, line.target),
            (Asked::List, _) => self.request_list(place, lines.lines(), false),
            (Asked::Bad, _) => _ = send(channel, &Msg::Reply { status: Status::InvalidArgs as u32 }, &[]),
            (Asked::Path | Asked::Nothing, _) => {}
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
            // One call waits on 32. With more, each 32 get a tick in turn.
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
    let root = Dir::of(handles[0]);
    // As `init` looks them up: the entry of each row's image.
    let entries = Entries::of(|image| {
        let stat = root.file(image.as_bytes(), READ).and_then(|file| file_stat(file.value()));
        stat.ok().map(|stat| stat.entry)
    });
    let mut broker = Broker {
        root,
        diag: handles[1],
        entries,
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
