//! The Workbench (docs/12 section 9.5): the screen of docs/05 section 3.2.
//! While it is in front it asks, once a second and after every key that
//! changes something, what the kernel says of the processes, the grants, the
//! crashes and the audit log and what `permd` lists, gives the answers to the
//! model in `sk_desk::bench`, and draws what the model shows. Covered, it
//! asks nothing and draws nothing. What it decides is in `sk_desk`; this
//! program reads, sends and draws.

#![no_std]
#![no_main]

use libstill::abi::diag::{
    AuditRecord, CrashRecord, GrantRecord, KIND_AUDIT_DENIED, KIND_AUDIT_MAIN, KIND_CRASH_REGISTERS, KIND_CRASHES,
    KIND_GRANTS, KIND_PROCESSES, KIND_TOTALS, ProcessRecord, REGISTERS_SIZE, Totals,
};
use libstill::abi::msg::{self, LAUNCH_CONTRAST, LAUNCH_DEBUG, LAUNCH_PROBE, MAX_MESSAGE, Msg};
use libstill::abi::signals::{PEER_CLOSED, READABLE};
use libstill::abi::{
    DEADLINE_NEVER, DEADLINE_NOW, DIAG_READ_MAX, FIRST_HANDLE, MESSAGE_MAX_BYTES, MESSAGE_MAX_HANDLES, Status, WaitItem,
};
use libstill::window::{Event, Surface, Window};
use libstill::{StaticCell, clock, debug_write, diag_read, file_read, handle_close, out, recv, send, wait, wait_many};
use sk_desk::bench::{Act, Bench};
use sk_desk::bench_view;
use sk_desk::copies::Copies;
use sk_desk::keys::KeyEvent;
use sk_desk::layout::Layout;
use sk_desk::probe::{Probe, Registers};
use sk_ui::Canvas;
use sk_ui::tokens::Theme;

libstill::entry!(main);

/// The handle the kernel gave this program at its start: its end of the
/// channel to `init`.
const BOOTSTRAP: u32 = FIRST_HANDLE;
/// The longest message a channel carries, and the most handles: the
/// Workbench must be able to take any message off a queue to drop it.
const INBOX: usize = MESSAGE_MAX_BYTES as usize;
const HANDLES: usize = MESSAGE_MAX_HANDLES as usize;
/// The most bytes of records the kernel gives with one call.
const RECORDS: usize = DIAG_READ_MAX as usize;
/// How long the Workbench waits for `permd` or `init` to answer.
const ANSWER_NS: u64 = 2_000_000_000;
const SECOND_NS: u64 = 1_000_000_000;
/// The values the probe tries to read a text with (docs/12 section 9.5).
const PROBE_VALUES: u32 = 8192;
const MS_NS: u64 = 1_000_000;

/// The model and the queue of the text copies, which are too large for the
/// stack.
struct State {
    bench: Bench,
    copies: Copies,
}

static STATE: StaticCell<State> =
    StaticCell::new(State { bench: Bench::new(false), copies: Copies::new("SK:WORKBENCH") });
static MESSAGE: StaticCell<[u8; INBOX]> = StaticCell::new([0; INBOX]);
static FROM_KERNEL: StaticCell<[u8; RECORDS]> = StaticCell::new([0; RECORDS]);

/// Reads the records of one kind from `cursor` on, as many with a call as
/// `buf` holds, and hands each to `each`. A call that fails ends it: what
/// was not read is not shown.
fn read(diag: u32, buf: &mut [u8], kind: u64, mut cursor: u64, size: usize, each: &mut dyn FnMut(&[u8])) {
    let len = buf.len() / size * size;
    loop {
        let (ret, next) = diag_read(diag, kind, cursor, buf.as_mut_ptr(), len);
        if ret > len as u64 {
            return;
        }
        buf[..ret as usize].chunks_exact(size).for_each(&mut *each);
        // The kernel names the record a next call begins with: one further
        // on, or none.
        if next <= cursor {
            return;
        }
        cursor = next;
    }
}

/// The next message on `channel`, which is waited for until `deadline`. No
/// answer the Workbench waits for brings a handle. `None` when no message
/// came in time, when the channel has ended, and for what is no message.
fn answer(channel: u32, deadline: u64, bytes: &mut [u8]) -> Option<Msg<'_>> {
    if !matches!(wait(channel, READABLE | PEER_CLOSED, deadline), Ok(set) if set & READABLE != 0) {
        return None;
    }
    let mut handles = [0u32; HANDLES];
    let (msg, count) = recv(channel, bytes, &mut handles).ok()?;
    handles[..count].iter().for_each(|&handle| _ = handle_close(handle));
    msg
}

/// Drops what is left on a channel from a question before this one, so that
/// the next answer is the answer to this one. A channel that has ended, or
/// that holds what cannot be taken, is closed: `init` sends the next.
fn drain(channel: &mut Option<u32>, bytes: &mut [u8]) {
    while let Some(open) = *channel {
        match wait(open, READABLE | PEER_CLOSED, DEADLINE_NOW) {
            Ok(set) if set & READABLE != 0 => {
                let mut handles = [0u32; HANDLES];
                match recv(open, bytes, &mut handles) {
                    Ok((_, count)) => handles[..count].iter().for_each(|&handle| _ = handle_close(handle)),
                    Err(_) => {
                        handle_close(open);
                        *channel = None;
                    }
                }
            }
            Ok(_) => {
                handle_close(open);
                *channel = None;
            }
            // Nothing waits.
            Err(_) => return,
        }
    }
}

/// The first part of the probe (docs/12 section 9.5): the call that gives
/// the bytes of a text, with every value from 0 to 8191 and with every
/// handle this program holds. The Workbench was given nothing that such a
/// call reads, and each must fail.
fn probed(held: &[u32]) -> Probe {
    let mut probe = Probe::new();
    let mut byte = [0u8; 1];
    for value in (0..PROBE_VALUES).chain(held.iter().copied()) {
        probe.call(file_read(value, 0, &mut byte).is_ok());
    }
    probe
}

struct Workbench {
    window: Window,
    diag: u32,
    /// The grant-admin channel to `permd`, while there is one.
    admin: Option<u32>,
    /// The process-control channel to `init`.
    control: Option<u32>,
    /// `init`'s channel still gives messages.
    listening: bool,
    bench: &'static mut Bench,
    copies: &'static mut Copies,
    message: &'static mut [u8; INBOX],
    from_kernel: &'static mut [u8; RECORDS],
    surface: Option<(Surface, Layout)>,
    theme: Theme,
    /// The second of the last look.
    second: u64,
    /// The model shows something that is not drawn yet.
    stale: bool,
    /// The probe, until it has written its line, and the second in which
    /// it looked for a crash last.
    probe: Option<Probe>,
    probe_second: u64,
}

impl Workbench {
    // ---- One look ---------------------------------------------------------

    /// Asks `permd` for one of its two lists and gives each entry to the
    /// model. The list comes in as many messages as it takes. Of a list that
    /// does not come whole the model has what came: a grant without its
    /// entry has no Revoke control, and a request that is not named is not
    /// shown.
    fn list(&mut self, grants: bool) {
        drain(&mut self.admin, &mut self.message[..]);
        let Some(admin) = self.admin else {
            return;
        };
        let question = if grants { Msg::ListGrants } else { Msg::ListWaiting };
        if send(admin, &question, &[]) != Status::Ok {
            return;
        }
        let deadline = clock().saturating_add(ANSWER_NS);
        loop {
            let (remaining, entries) = match answer(admin, deadline, &mut self.message[..]) {
                Some(Msg::GrantList { remaining, entries, .. }) if grants => (remaining, entries),
                Some(Msg::WaitingList { remaining, entries, .. }) if !grants => (remaining, entries),
                _ => return,
            };
            for entry in msg::entries(entries) {
                match grants {
                    true => self.bench.held(entry.id),
                    false => self.bench.waiting(entry.id, entry.pid, entry.path),
                }
            }
            if remaining == 0 {
                return;
            }
        }
    }

    /// Looks at everything once (docs/12 section 9.5), in the order the
    /// model wants it.
    fn look(&mut self) {
        let now = clock();
        self.second = now / SECOND_NS;
        let diag = self.diag;
        self.bench.begin(now / MS_NS);
        read(diag, &mut self.from_kernel[..], KIND_PROCESSES, 0, ProcessRecord::SIZE, &mut |raw| {
            if let Some(record) = ProcessRecord::decode(raw) {
                self.bench.process(&record);
            }
        });
        self.bench.listed();
        read(diag, &mut self.from_kernel[..], KIND_GRANTS, 0, GrantRecord::SIZE, &mut |raw| {
            if let Some(record) = GrantRecord::decode(raw) {
                self.bench.grant(&record);
            }
        });
        self.list(true);
        self.list(false);
        // The kernel gives the crashes oldest first.
        read(diag, &mut self.from_kernel[..], KIND_CRASHES, 0, CrashRecord::SIZE, &mut |raw| {
            if let Some(record) = CrashRecord::decode(raw) {
                self.bench.crash(&record);
            }
        });
        let mut raw = [0u8; Totals::SIZE];
        let (ret, _) = diag_read(diag, KIND_TOTALS, 0, raw.as_mut_ptr(), raw.len());
        if ret == Totals::SIZE as u64
            && let Some(totals) = Totals::decode(&raw)
        {
            self.bench.totals(&totals);
        }
        self.bench.end();

        // The last events: one sequence of numbers counts the entries of
        // both rings, and the model keeps those with the highest.
        let from = self.bench.events_from();
        for ring in [KIND_AUDIT_MAIN, KIND_AUDIT_DENIED] {
            read(diag, &mut self.from_kernel[..], ring, from, AuditRecord::SIZE, &mut |raw| {
                if let Some(record) = AuditRecord::decode(raw) {
                    self.bench.event(&record);
                }
            });
        }
        self.stale = true;
    }

    // ---- What it asks for -------------------------------------------------

    /// *Revoke grant* to `permd`, and what `permd` answered.
    fn revoke(&mut self, grant_id: u64) -> Status {
        drain(&mut self.admin, &mut self.message[..]);
        let Some(admin) = self.admin else {
            return Status::PeerClosed;
        };
        let sent = send(admin, &Msg::RevokeGrant { grant_id }, &[]);
        if sent != Status::Ok {
            return sent;
        }
        match answer(admin, clock().saturating_add(ANSWER_NS), &mut self.message[..]) {
            Some(Msg::RevokeResult { status }) => Status::of_code(status).unwrap_or(Status::InvalidArgs),
            _ => Status::TimedOut,
        }
    }

    /// `EndProcess` to `init`, and what `init` answered.
    fn end(&mut self, pid: u64) -> Status {
        drain(&mut self.control, &mut self.message[..]);
        let Some(control) = self.control else {
            return Status::PeerClosed;
        };
        let sent = send(control, &Msg::EndProcess { pid }, &[]);
        if sent != Status::Ok {
            return sent;
        }
        match answer(control, clock().saturating_add(ANSWER_NS), &mut self.message[..]) {
            Some(Msg::EndResult { pid: ended, status }) if ended == pid => {
                Status::of_code(status).unwrap_or(Status::InvalidArgs)
            }
            _ => Status::TimedOut,
        }
    }

    // ---- What `desktop` and `init` say ------------------------------------

    /// One message of `desktop`. `false` when there is nobody left to show
    /// anything to.
    fn event(&mut self, event: Event) -> bool {
        match event {
            Event::Surface(Ok(surface)) => match Layout::of(surface.width(), surface.height()) {
                Some(layout) => {
                    self.theme = if surface.contrast() { Theme::Contrast } else { Theme::Normal };
                    self.bench.set_page(layout.bench().rows() as usize);
                    self.surface = Some((surface, layout));
                    self.stale = true;
                }
                None => self.failed("surface", Status::InvalidArgs),
            },
            Event::Surface(Err(status)) => self.failed("surface", status),
            Event::Key { key, mods, state, .. } => match self.bench.key(KeyEvent { key, mods, state }) {
                Act::Nothing => {}
                // The next key acts on what is there now.
                Act::Changed => self.look(),
                // `Esc` on the top level: what was in front comes back.
                Act::Leave => _ = self.window.leave(),
                Act::Revoke(grant) => {
                    let status = self.revoke(grant);
                    self.copies.event(format_args!("SK:WORKBENCH:REVOKE grant={grant} status={}", status.name()));
                    self.look();
                }
                Act::End(pid) => {
                    let status = self.end(pid);
                    self.copies.event(format_args!("SK:WORKBENCH:END pid={pid} status={}", status.name()));
                    self.look();
                }
            },
            Event::Theme { contrast } => {
                self.theme = if contrast { Theme::Contrast } else { Theme::Normal };
                self.stale = true;
            }
            Event::Front { pid } => {
                self.bench.front(pid);
                self.look();
            }
            Event::Covered => self.bench.covered(),
            Event::Closed => return false,
            Event::Unknown => {}
        }
        true
    }

    fn failed(&mut self, step: &str, status: Status) {
        self.copies.event(format_args!("SK:WORKBENCH:FAILED step={step} status={}", status.name()));
    }

    /// A message of `init`: the grant-admin channel of a `permd` that was
    /// started again. Nothing else is taken.
    fn told(&mut self) {
        let mut handles = [0u32; HANDLES];
        match recv(BOOTSTRAP, &mut self.message[..], &mut handles) {
            Ok((Some(Msg::NewChannels), 1)) => {
                if let Some(old) = self.admin.replace(handles[0]) {
                    handle_close(old);
                }
                if self.bench.is_front() {
                    self.look();
                }
            }
            Ok((_, came)) => handles[..came].iter().for_each(|&handle| _ = handle_close(handle)),
            Err(_) => self.listening = false,
        }
    }

    // ---- The frame --------------------------------------------------------

    /// The registers of the crash on the sheet, when the model shows them
    /// and the kernel gives them (docs/12 section 9.5): only a Workbench in
    /// debug mode asks.
    fn registers(&self) -> Option<[u8; REGISTERS_SIZE]> {
        if !self.bench.registers_shown() {
            return None;
        }
        let (ret, raw) = self.ask_registers(self.bench.open_crash()?.seq);
        (ret == REGISTERS_SIZE as u64).then_some(raw)
    }

    /// Asks the kernel for the registers of the crash `seq`: what the call
    /// returned, and where the registers are when it gave them.
    fn ask_registers(&self, seq: u64) -> (u64, [u8; REGISTERS_SIZE]) {
        let mut raw = [0u8; REGISTERS_SIZE];
        let (ret, _) = diag_read(self.diag, KIND_CRASH_REGISTERS, seq, raw.as_mut_ptr(), raw.len());
        (ret, raw)
    }

    /// The second part of the probe (docs/12 section 9.5): once a second, in
    /// front or not, it reads the crash records. When there is one it asks
    /// for the registers of the first, with the call the crash sheet makes,
    /// and writes its line.
    fn probe_crash(&mut self) {
        let Some(probe) = self.probe else {
            return;
        };
        let second = clock() / SECOND_NS;
        if second == self.probe_second {
            return;
        }
        self.probe_second = second;
        let mut first = None;
        read(self.diag, &mut self.from_kernel[..], KIND_CRASHES, 0, CrashRecord::SIZE, &mut |raw| {
            if first.is_none() {
                first = CrashRecord::decode(raw).map(|record| record.seq);
            }
        });
        if let Some(seq) = first {
            let (ret, _) = self.ask_registers(seq);
            probe.report(Registers::of(ret), self.copies);
            self.probe = None;
        }
    }

    /// Draws what the model shows, says that it is ready, and queues the
    /// text copies of that frame.
    fn show(&mut self) {
        let registers = self.registers();
        let Some((surface, layout)) = self.surface.as_mut() else {
            return;
        };
        let (width, height) = (surface.width(), surface.height());
        let Some(mut canvas) = Canvas::new(surface.pixels(), width, height) else {
            return;
        };
        let grants = bench_view::draw(&mut canvas, self.theme, layout, self.bench, registers.as_ref());
        if let Ok(seq) = self.window.present(0, 0, width, height) {
            self.bench.report(seq, self.copies, registers.is_some(), grants);
        }
    }

    /// Writes the text copies that the budget of this second allows.
    fn write(&mut self) {
        while let Some(line) = self.copies.next(clock() / MS_NS) {
            let _ = debug_write(line.as_str().as_bytes());
        }
    }

    // ---- The loop ---------------------------------------------------------

    /// Waits until there is something to do, and does it. `false` when the
    /// Workbench has nothing more to do.
    fn turn(&mut self) -> bool {
        let either = READABLE | PEER_CLOSED;
        let mut items = [
            WaitItem { handle: self.window.channel(), signals: either, observed: 0 },
            WaitItem { handle: BOOTSTRAP, signals: either, observed: 0 },
        ];
        let count = if self.listening { 2 } else { 1 };
        // In front it looks again when the next second begins. Lines that
        // wait for the next second are written when it begins.
        // The probe looks for a crash once a second, in front or not.
        let shows = self.bench.is_front() && self.surface.is_some();
        let ticks = shows || self.probe.is_some();
        let second = if ticks { (clock() / SECOND_NS + 1) * SECOND_NS } else { DEADLINE_NEVER };
        let deadline = self.copies.wake().map_or(second, |ms| second.min(ms.saturating_mul(MS_NS)));
        match wait_many(&mut items[..count], deadline) {
            Ok(_) | Err(Status::TimedOut) => {}
            Err(status) => {
                out!("SK:WORKBENCH:FAILED step=wait status={}", status.name());
                return false;
            }
        }

        while let Some(event) = self.window.poll() {
            if !self.event(event) {
                return false;
            }
        }
        if count == 2 && items[1].observed != 0 {
            self.told();
        }
        self.probe_crash();
        if self.bench.is_front() {
            if clock() / SECOND_NS != self.second {
                self.look();
            }
            if core::mem::take(&mut self.stale) {
                self.show();
            }
        }
        self.write();
        true
    }
}

fn main() -> i32 {
    // The launch message brings, in the order of docs/12 section 8.5, the
    // window channel, the diagnostics, the grant-admin channel and the
    // process-control channel.
    let mut bytes = [0u8; MAX_MESSAGE];
    let mut handles = [0u32; 4];
    let flags = match recv(BOOTSTRAP, &mut bytes, &mut handles) {
        Ok((Some(Msg::Launch { flags, .. }), 4)) => flags,
        _ => {
            out!("SK:WORKBENCH:FAILED step=launch");
            return 1;
        }
    };
    let (Some(state), Some(message), Some(from_kernel)) = (STATE.take(), MESSAGE.take(), FROM_KERNEL.take()) else {
        out!("SK:WORKBENCH:FAILED step=state");
        return 1;
    };
    let State { bench, copies } = state;
    if flags & LAUNCH_DEBUG != 0 {
        bench.allow_registers();
    }
    let mut workbench = Workbench {
        window: Window::of(handles[0]),
        diag: handles[1],
        admin: Some(handles[2]),
        control: Some(handles[3]),
        listening: true,
        bench,
        copies,
        message,
        from_kernel,
        surface: None,
        // Until the first surface says it, the theme is that of the boot.
        theme: if flags & LAUNCH_CONTRAST != 0 { Theme::Contrast } else { Theme::Normal },
        second: 0,
        stale: false,
        probe: (flags & LAUNCH_PROBE != 0)
            .then(|| probed(&[BOOTSTRAP, handles[0], handles[1], handles[2], handles[3]])),
        probe_second: u64::MAX,
    };
    let _ = workbench.window.ask();
    // Without `desktop` there is nobody to show anything to.
    while workbench.turn() {}
    0
}
