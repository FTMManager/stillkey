//! `shell` (docs/11 section 9): the operator's shell on the serial console.
//! A person types a line; `shell` prints what it read and what came of it.
//! It decides the requests `permd` puts to it, lists and revokes grants,
//! and shows the processes and the audit log.
//!
//! Every line it prints is the text of an `SK:APP:OUT` line. What comes
//! from a program or from the keyboard stands escaped between quotes.

#![no_std]
#![no_main]

use libstill::abi::diag::{self, AuditFields, AuditRecord, Escaped, HandleCounts, ProcessRecord};
use libstill::abi::msg::{self, MAX_MESSAGE, MAX_PATH, Msg, OUTCOME_NO_FILE};
use libstill::abi::signals::{PEER_CLOSED, READABLE};
use libstill::abi::{
    DEADLINE_NEVER, DEADLINE_NOW, FIRST_HANDLE, MESSAGE_MAX_BYTES, MESSAGE_MAX_HANDLES, Status, TICK_NS, WaitItem,
    action, object,
};
use libstill::{StaticCell, clock, console_read, diag_read, handle_close, out, recv, send, sleep, wait, wait_many};
use sk_broker::clients::CLIENTS_MAX;
use sk_broker::operator::{Command, LINE_MAX, LineEditor, Seen, Typed, parse};

libstill::entry!(main);

/// The channel to `init`.
const BOOTSTRAP: u32 = FIRST_HANDLE;
/// The longest message a channel carries, and the most handles: `shell`
/// must be able to take any message off a queue to drop it.
const INBOX: usize = MESSAGE_MAX_BYTES as usize;
const HANDLES: usize = MESSAGE_MAX_HANDLES as usize;
/// The processes a boot can have (D-K-17).
const PROCESSES_MAX: usize = 64;
/// How long `shell` waits for `permd` to answer a question about grants.
const ANSWER_NS: u64 = 2_000_000_000;
/// Records read with one call.
const BATCH: usize = 4;

// Too large for the stack.
static MESSAGE: StaticCell<[u8; INBOX]> = StaticCell::new([0; INBOX]);
static COUNTS: StaticCell<[HandleCounts; PROCESSES_MAX]> =
    StaticCell::new([HandleCounts { pid: 0, counts: [0; 12] }; PROCESSES_MAX]);

/// Reads the records of one kind from `cursor` on, a few at a time, and
/// hands each to `each` until it returns false. Returns false if a call
/// failed.
fn read_from<const N: usize>(
    diag: u32,
    kind: u64,
    mut cursor: u64,
    size: usize,
    each: &mut dyn FnMut(&[u8]) -> bool,
) -> bool {
    let mut buf = [0u8; N];
    loop {
        let (ret, next) = diag_read(diag, kind, cursor, buf.as_mut_ptr(), buf.len());
        if ret > buf.len() as u64 {
            return false;
        }
        if !buf[..ret as usize].chunks_exact(size).all(|raw| each(raw)) || next == 0 {
            return true;
        }
        cursor = next;
    }
}

/// Reads every record of one kind and hands each to `each`. Returns false
/// if a call failed.
fn read_all<const N: usize>(diag: u32, kind: u64, size: usize, each: &mut dyn FnMut(&[u8])) -> bool {
    read_from::<N>(diag, kind, 0, size, &mut |raw| {
        each(raw);
        true
    })
}

fn each_process(diag: u32, each: &mut dyn FnMut(&ProcessRecord)) -> bool {
    read_all::<{ BATCH * ProcessRecord::SIZE }>(diag, diag::KIND_PROCESSES, ProcessRecord::SIZE, &mut |raw| {
        if let Some(record) = ProcessRecord::decode(raw) {
            each(&record);
        }
    })
}

/// The entries of a ring from the one numbered `from` on, until `each`
/// returns false.
fn each_entry(diag: u32, ring: u64, from: u64, each: &mut dyn FnMut(&AuditRecord) -> bool) -> bool {
    read_from::<{ BATCH * AuditRecord::SIZE }>(diag, ring, from, AuditRecord::SIZE, &mut |raw| {
        AuditRecord::decode(raw).is_none_or(|record| each(&record))
    })
}

/// What a process is doing, in one word.
fn state_name(record: &ProcessRecord) -> &'static str {
    match (record.state, record.wait_reason) {
        (diag::STATE_ALIVE, diag::WAIT_NONE) => "running",
        (diag::STATE_ALIVE, diag::WAIT_SLEEP) => "sleeping",
        (diag::STATE_ALIVE, diag::WAIT_CHANNEL) => "waiting-channel",
        (diag::STATE_ALIVE, diag::WAIT_PROCESS) => "waiting-process",
        (diag::STATE_ALIVE, diag::WAIT_CONSOLE) => "waiting-console",
        (diag::STATE_ALIVE, diag::WAIT_INPUT) => "waiting-input",
        (diag::STATE_ALIVE, _) => "waiting",
        (diag::STATE_EXITED, _) => "exited",
        (diag::STATE_CRASHED, _) => "crashed",
        _ => "ended",
    }
}

fn error(text: &str) {
    out!("SK:SHELL:ERROR text=\"{}\"", Escaped(text.as_bytes()));
}

/// The requests that wait for the person's word, oldest first. `permd` has
/// one at most for each of its clients.
struct Asked {
    ids: [u64; CLIENTS_MAX],
    len: usize,
}

impl Asked {
    fn add(&mut self, id: u64) {
        if self.len < self.ids.len() && !self.has(id) {
            self.ids[self.len] = id;
            self.len += 1;
        }
    }

    fn has(&self, id: u64) -> bool {
        self.ids[..self.len].contains(&id)
    }

    fn oldest(&self) -> Option<u64> {
        self.ids[..self.len].first().copied()
    }

    fn remove(&mut self, id: u64) {
        if let Some(at) = self.ids[..self.len].iter().position(|&known| known == id) {
            self.ids.copy_within(at + 1..self.len, at);
            self.len -= 1;
        }
    }
}

/// Where something can come from.
#[derive(Clone, Copy)]
enum Source {
    Init,
    Console,
    Prompt,
    Admin,
}

struct Shell {
    /// `None` once the console cannot be read.
    console: Option<u32>,
    /// Reads the processes and the audit log.
    diag: u32,
    /// `false` once `init`'s end of the bootstrap channel is gone.
    init: bool,
    /// The deciding end of the prompt channel; `None` while no `permd` has
    /// the other end.
    prompt: Option<u32>,
    /// This side of the grant-admin channel.
    admin: Option<u32>,
    editor: LineEditor,
    asked: Asked,
    message: &'static mut [u8; INBOX],
    counts: &'static mut [HandleCounts; PROCESSES_MAX],
}

impl Shell {
    /// The name of the program that runs as `pid`, as the kernel knows it.
    fn name_of(&self, pid: u64) -> [u8; 16] {
        let mut name = [0u8; 16];
        each_process(self.diag, &mut |record| {
            if record.pid == pid {
                name = record.name;
            }
        });
        name
    }

    /// The channels to a `permd` that is gone: what waited there waits no
    /// longer.
    fn broker_gone(&mut self) {
        for handle in [self.prompt.take(), self.admin.take()].into_iter().flatten() {
            handle_close(handle);
        }
        self.asked.len = 0;
    }

    /// Something happened on the channel to `init`. After `permd` was
    /// started again it sends the ends of the new channels.
    fn from_init(&mut self, observed: u32) {
        if observed & READABLE == 0 {
            self.init = false;
            return;
        }
        let mut handles = [0u32; HANDLES];
        match recv(BOOTSTRAP, &mut self.message[..], &mut handles) {
            Ok((Some(Msg::NewChannels), 2)) => {
                self.broker_gone();
                self.prompt = Some(handles[0]);
                self.admin = Some(handles[1]);
            }
            // Anything else is dropped, and what it brought is closed.
            Ok((_, count)) => handles[..count].iter().for_each(|&handle| _ = handle_close(handle)),
            Err(failed) if failed.status == Status::PeerClosed => self.init = false,
            Err(_) => {}
        }
    }

    /// Something happened on the prompt channel: `permd` asks, takes a
    /// question back, or says what came of an allowance.
    fn from_prompt(&mut self, observed: u32) {
        let Some(prompt) = self.prompt else {
            return;
        };
        if observed & READABLE == 0 {
            return self.broker_gone();
        }
        let mut handles = [0u32; HANDLES];
        let mut asked = [0u8; MAX_PATH];
        let ask = match recv(prompt, &mut self.message[..], &mut handles) {
            Ok((msg, count)) => {
                // None of these messages brings a handle.
                handles[..count].iter().for_each(|&handle| _ = handle_close(handle));
                match msg {
                    Some(Msg::Ask { request_id, pid, action, path, .. }) if count == 0 => {
                        asked[..path.len()].copy_from_slice(path);
                        Some((request_id, pid, action, path.len()))
                    }
                    Some(Msg::Cancel { request_id }) if count == 0 => {
                        self.asked.remove(request_id);
                        None
                    }
                    Some(Msg::Outcome { request_id, outcome }) if count == 0 => {
                        if outcome == OUTCOME_NO_FILE {
                            out!("SK:SHELL:ERROR text=\"request {request_id}: no such file\"");
                        }
                        None
                    }
                    _ => None,
                }
            }
            Err(failed) if failed.status == Status::PeerClosed => return self.broker_gone(),
            Err(_) => None,
        };
        if let Some((request_id, pid, what, len)) = ask {
            self.asked.add(request_id);
            let name = self.name_of(pid);
            out!(
                "SK:SHELL:ASK id={} pid={} name={} path=\"{}\" action={}",
                request_id,
                pid,
                match diag::name_of(&name) {
                    "" => "-",
                    name => name,
                },
                Escaped(&asked[..len]),
                action::name(what).unwrap_or("?")
            );
        }
    }

    /// Something happened on the grant-admin channel while no command waits
    /// for an answer there: nothing `shell` asked for, so it is dropped.
    fn from_admin(&mut self, observed: u32) {
        let Some(admin) = self.admin else {
            return;
        };
        if observed & READABLE == 0 {
            return self.broker_gone();
        }
        let mut handles = [0u32; HANDLES];
        match recv(admin, &mut self.message[..], &mut handles) {
            Ok((_, count)) => handles[..count].iter().for_each(|&handle| _ = handle_close(handle)),
            Err(failed) if failed.status == Status::PeerClosed => self.broker_gone(),
            Err(_) => {}
        }
    }

    /// Drops what is left on the grant-admin channel from a command before
    /// this one, so that the next answer is the answer to this one.
    fn drain_admin(&mut self) {
        while let Some(admin) = self.admin {
            match wait(admin, READABLE, DEADLINE_NOW) {
                Ok(set) if set & READABLE != 0 => self.from_admin(READABLE),
                _ => return,
            }
        }
    }

    /// `grants` and `requests`: asks `permd` for the list and prints it. The
    /// list comes in as many messages as it takes; the first says how long
    /// it is.
    fn list(&mut self, grants: bool) {
        self.drain_admin();
        let Some(admin) = self.admin else {
            return error("no broker");
        };
        let (question, head, row) = match grants {
            true => (Msg::ListGrants, "SK:SHELL:GRANTS", "SK:SHELL:GRANT"),
            false => (Msg::ListWaiting, "SK:SHELL:REQUESTS", "SK:SHELL:REQUEST"),
        };
        if send(admin, &question, &[]) != Status::Ok {
            return error("no broker");
        }
        let deadline = clock().saturating_add(ANSWER_NS);
        let mut first = true;
        loop {
            if !matches!(wait(admin, READABLE | PEER_CLOSED, deadline), Ok(set) if set & READABLE != 0) {
                return error("the broker did not send the whole list");
            }
            let mut handles = [0u32; HANDLES];
            let part = match recv(admin, &mut self.message[..], &mut handles) {
                Ok((msg, count)) => {
                    handles[..count].iter().for_each(|&handle| _ = handle_close(handle));
                    match msg {
                        Some(Msg::GrantList { count, remaining, entries }) if grants => {
                            Some((count, remaining, entries))
                        }
                        Some(Msg::WaitingList { count, remaining, entries }) if !grants => {
                            Some((count, remaining, entries))
                        }
                        _ => None,
                    }
                }
                Err(_) => None,
            };
            let Some((count, remaining, entries)) = part else {
                return error("the broker did not send the whole list");
            };
            if core::mem::take(&mut first) {
                out!("{} count={}", head, u64::from(count) + u64::from(remaining));
            }
            for entry in msg::entries(entries) {
                out!("{} id={} pid={} path=\"{}\"", row, entry.id, entry.pid, Escaped(entry.path));
            }
            if remaining == 0 {
                return;
            }
        }
    }

    /// `grant <id>` and `deny [id]`: the person's word on a request. Only a
    /// `deny` comes without an id, and then means the oldest.
    fn decide(&mut self, allow: bool, request: Option<u64>) {
        let id = match request {
            Some(id) if self.asked.has(id) => id,
            Some(_) => return error("no such request"),
            None => match self.asked.oldest() {
                Some(id) => id,
                None => return error("nothing waits"),
            },
        };
        let answer = Msg::Answer { request_id: id, allow: u32::from(allow) };
        match self.prompt.map(|prompt| send(prompt, &answer, &[])) {
            Some(Status::Ok) => self.asked.remove(id),
            _ => error("no broker"),
        }
    }

    /// `revoke <grant id>`.
    fn revoke(&mut self, grant_id: u64) {
        self.drain_admin();
        let Some(admin) = self.admin else {
            return error("no broker");
        };
        if send(admin, &Msg::RevokeGrant { grant_id }, &[]) != Status::Ok {
            return error("no broker");
        }
        let deadline = clock().saturating_add(ANSWER_NS);
        if !matches!(wait(admin, READABLE | PEER_CLOSED, deadline), Ok(set) if set & READABLE != 0) {
            return error("no answer from the broker");
        }
        let mut handles = [0u32; HANDLES];
        let status = match recv(admin, &mut self.message[..], &mut handles) {
            Ok((msg, count)) => {
                handles[..count].iter().for_each(|&handle| _ = handle_close(handle));
                match msg {
                    Some(Msg::RevokeResult { status }) => Status::of_code(status),
                    _ => None,
                }
            }
            Err(_) => None,
        };
        match status {
            Some(Status::Ok) => {}
            Some(Status::NotFound) => error("no such grant"),
            Some(other) => out!("SK:SHELL:ERROR text=\"revoke: {}\"", other.name()),
            None => error("no answer from the broker"),
        }
    }

    /// `ps`: every process the kernel knows, and what handles it holds.
    fn ps(&mut self) {
        let mut known = 0;
        let counts = &mut *self.counts;
        let mut whole = read_all::<{ BATCH * HandleCounts::SIZE }>(
            self.diag,
            diag::KIND_HANDLE_COUNTS,
            HandleCounts::SIZE,
            &mut |raw| {
                if let (Some(record), Some(slot)) = (HandleCounts::decode(raw), counts.get_mut(known)) {
                    *slot = record;
                    known += 1;
                }
            },
        );
        let counts = &self.counts[..known];
        whole &= each_process(self.diag, &mut |p| {
            let held = counts.iter().find(|held| held.pid == p.pid).copied().unwrap_or_default();
            out!(
                "SK:SHELL:PS pid={} name={} class={} state={} handles={} dir={} chan={} grant={} kernel_kib={}",
                p.pid,
                diag::name_of(&p.name),
                if p.class == diag::CLASS_SYSTEM { "System" } else { "App" },
                state_name(p),
                p.handles,
                held.of(object::DIR),
                held.of(object::CHANNEL),
                held.of(object::GRANT),
                p.kernel_kib
            );
        });
        if !whole {
            error("the table could not be read");
        }
    }

    /// `audit [all]`: the entries of the two rings as the kernel wrote them,
    /// the last 20 of each or all, with the count each stands for.
    fn audit(&mut self, all: bool) {
        for ring in [diag::KIND_AUDIT_MAIN, diag::KIND_AUDIT_DENIED] {
            // First what there is, then the printing, which is slow. An
            // entry that comes meanwhile is not shown: programs that keep
            // adding entries would otherwise keep the shell here, where it
            // reads neither the console nor a request.
            let mut seen = Seen::new();
            let mut whole = each_entry(self.diag, ring, 0, &mut |entry| {
                seen.note(entry.seq);
                true
            });
            if let Some((first, last)) = seen.span(all) {
                whole &= each_entry(self.diag, ring, first, &mut |entry| {
                    if entry.seq > last {
                        return false;
                    }
                    out!("SK:SHELL:AUDIT {} count={}", AuditFields(*entry), entry.count);
                    true
                });
            }
            if !whole {
                error("the log could not be read");
            }
        }
    }

    /// One line the person typed.
    fn run(&mut self, line: &[u8]) {
        out!("SK:SHELL:CMD text=\"{}\"", Escaped(line));
        match parse(line) {
            Ok(Command::Ps) => self.ps(),
            Ok(Command::Grants) => self.list(true),
            Ok(Command::Requests) => self.list(false),
            Ok(Command::Decide { allow, request }) => self.decide(allow, request),
            Ok(Command::Revoke { grant }) => self.revoke(grant),
            Ok(Command::Audit { all }) => self.audit(all),
            Err(why) => error(why),
        }
    }

    /// Bytes arrived on the console.
    fn from_console(&mut self) {
        let Some(console) = self.console else {
            return;
        };
        let mut bytes = [0u8; LINE_MAX];
        let count = match console_read(console, &mut bytes) {
            Ok(count) => count,
            Err(status) => {
                out!("SK:SHELL:ERROR text=\"console: {}\"", status.name());
                self.console = None;
                return;
            }
        };
        for &byte in &bytes[..count] {
            let mut line = [0u8; LINE_MAX];
            let len = match self.editor.push(byte) {
                Typed::Nothing => continue,
                Typed::TooLong => {
                    error("line too long");
                    continue;
                }
                Typed::Line(typed) => {
                    line[..typed.len()].copy_from_slice(typed);
                    typed.len()
                }
            };
            self.run(&line[..len]);
        }
    }

    /// Waits on the console, on `permd` and on `init`, and serves whoever
    /// has something.
    fn serve(&mut self) -> ! {
        loop {
            let mut items = [WaitItem::default(); 4];
            let mut total = 0;
            for (_, handle, signals) in self.watched() {
                if let Some(handle) = handle {
                    items[total] = WaitItem { handle, signals, observed: 0 };
                    total += 1;
                }
            }
            if total == 0 || wait_many(&mut items[..total], DEADLINE_NEVER).is_err() {
                sleep(TICK_NS);
                continue;
            }
            // What `wait_many` saw only says that something happened. Serving
            // one source can close or replace the handle of another (new
            // channels from `init`) or read it empty (a command and the
            // grant-admin channel), so each source is looked at afresh, by the
            // handle it has now, right before it is served.
            for at in 0..4 {
                let (source, handle, signals) = self.watched()[at];
                let Some(handle) = handle else {
                    continue;
                };
                let Ok(seen) = wait(handle, signals, DEADLINE_NOW) else {
                    continue;
                };
                match source {
                    _ if seen == 0 => {}
                    Source::Init => self.from_init(seen),
                    Source::Console => self.from_console(),
                    Source::Prompt => self.from_prompt(seen),
                    Source::Admin => self.from_admin(seen),
                }
            }
        }
    }

    /// What `shell` waits on now: each source, its handle if it has one, and
    /// the signals that matter there.
    fn watched(&self) -> [(Source, Option<u32>, u32); 4] {
        let both = READABLE | PEER_CLOSED;
        [
            (Source::Init, self.init.then_some(BOOTSTRAP), both),
            (Source::Console, self.console, READABLE),
            (Source::Prompt, self.prompt, both),
            (Source::Admin, self.admin, both),
        ]
    }
}

fn main() -> i32 {
    // The launch message: the console, the diagnostics, the deciding end of
    // the prompt channel and this side of the grant-admin channel.
    let mut bytes = [0u8; MAX_MESSAGE];
    let mut handles = [0u32; 4];
    match recv(BOOTSTRAP, &mut bytes, &mut handles) {
        Ok((Some(Msg::Launch { .. }), 4)) => {}
        _ => {
            out!("SK:SHELL:ERROR text=\"no launch message\"");
            return 1;
        }
    }
    let (Some(message), Some(counts)) = (MESSAGE.take(), COUNTS.take()) else {
        return 1;
    };
    let mut shell = Shell {
        console: Some(handles[0]),
        diag: handles[1],
        init: true,
        prompt: Some(handles[2]),
        admin: Some(handles[3]),
        editor: LineEditor::new(),
        asked: Asked { ids: [0; CLIENTS_MAX], len: 0 },
        message,
        counts,
    };
    out!("SK:SHELL:READY");
    shell.serve()
}
