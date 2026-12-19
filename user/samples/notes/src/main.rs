//! `notes` (docs/11 section 9): an app that reads a file it was granted.
//! It has no way to a file but to ask `permd` for it by path.
//!
//! Started with the self-test flag it runs the checks of the acceptance
//! criteria instead, prints a line for each, and ends.
//!
//! Beside the desktop it has a window (docs/12 section 9.4): it asks for the
//! welcome text at once and shows that it waits for the answer. When the
//! answer is there it shows the start of the text, or says that it has none.
//! `2` asks for a second text, `R` reads again every text it holds, and
//! `Ctrl+Shift+X` writes to address 0. It publishes the outline of what its
//! window shows (docs/13 section 8.8), and prints a line for a key that a
//! program typed in it.

#![no_std]
#![no_main]

use core::arch::asm;

use libstill::abi::keys::{ALT, CTRL, SHIFT, STATE_DOWN};
use libstill::abi::msg::{
    EVENT_KILL_BROKER, EVENT_REVOKE_WELCOME, LAUNCH_MODEL, LAUNCH_SELF_TEST, LAUNCH_WINDOW, MAX_MESSAGE, Msg,
    SCENARIO_M3_BROKERKILL, SCENARIO_M3_BROKERLOOP, SCENARIO_M3_DUP,
};
use libstill::abi::rights::{DUPLICATE, READ, TRANSFER, WRITE};
use libstill::abi::{
    DEADLINE_NEVER, DEADLINE_NOW, FIRST_HANDLE, HandleItem, Status, TICK_NS, WaitItem, action, actor, guess, signals,
};
use libstill::window::{Event, Surface, Window};
use libstill::{
    alloc_bytes, channel_create, channel_write, clock, dir_open, file_read, file_stat, grant_create, handle_close,
    handle_duplicate, out, process_spawn, recv, send, sleep, wait, wait_many,
};
use sha2::{Digest, Sha256};
use sk_ui::Canvas;
use sk_ui::font::Size;
use sk_ui::outline::{Kind, OUTLINE_MAX, Outline};
use sk_ui::tokens::{Theme, Token};
use sk_ui::widgets::PADDING;

libstill::entry!(main);

/// The channel to `init`.
const BOOTSTRAP: u32 = FIRST_HANDLE;
const SECOND_NS: u64 = 1_000_000_000;
const WELCOME: &[u8] = b"/docs/welcome.txt";
/// The text that `2` asks for.
const SECOND: &[u8] = b"/docs/second.txt";
/// The size of the buffer the large file is read into: 200 KiB.
const LARGE_BUFFER: usize = 200 << 10;
/// The self-test tries every handle value below this (docs/11 section 9).
const SWEEP_END: u32 = 8192;
/// How long the self-test waits for a revocation to arrive.
const REVOKE_WAIT_TICKS: u32 = 500;
/// How long it waits for the end of `permd`, and for the one that follows.
const BROKER_WAIT_NS: u64 = 5 * SECOND_NS;

/// Asks `permd` to read the file at `path`. Gives the answer and, when it is
/// `OK`, the handle of the grant.
fn ask(request: u32, path: &[u8]) -> (Status, Option<u32>) {
    let sent = send(request, &Msg::Request { action: action::READ, path }, &[]);
    if sent != Status::Ok {
        return (sent, None);
    }
    reply(request)
}

/// Takes `permd`'s answer to a request, and waits for it when it is not
/// there: the answer and, when it is `OK`, the handle of the grant.
fn reply(request: u32) -> (Status, Option<u32>) {
    let mut bytes = [0u8; MAX_MESSAGE];
    let mut handles = [0u32; 1];
    match recv(request, &mut bytes, &mut handles) {
        Ok((Some(Msg::Reply { status }), count)) => match (Status::of_code(status), count) {
            (Some(Status::Ok), 1) => (Status::Ok, Some(handles[0])),
            (Some(status), 0) if status != Status::Ok => (status, None),
            // An answer that is none: `OK` without a grant, or a refusal
            // with a handle.
            _ => {
                handles[..count].iter().for_each(|&handle| _ = handle_close(handle));
                (Status::InvalidArgs, None)
            }
        },
        Ok((_, count)) => {
            handles[..count].iter().for_each(|&handle| _ = handle_close(handle));
            (Status::InvalidArgs, None)
        }
        Err(failed) => (failed.status, None),
    }
}

/// The result of a call as the lines print it.
fn name<T>(result: Result<T, Status>) -> &'static str {
    match result {
        Ok(_) => Status::Ok.name(),
        Err(status) => status.name(),
    }
}

/// Reads one byte through `handle`.
fn read_one(handle: u32) -> Result<usize, Status> {
    file_read(handle, 0, &mut [0u8; 1])
}

/// A SHA-256 digest in hexadecimal.
struct Hex([u8; 32]);

impl core::fmt::Display for Hex {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}

// ---- The self-test ----------------------------------------------------------

/// The handles `notes` holds.
struct Held {
    values: [u32; 8],
    count: usize,
}

impl Held {
    fn add(&mut self, handle: u32) {
        if self.count < self.values.len() {
            self.values[self.count] = handle;
            self.count += 1;
        }
    }

    fn all(&self) -> &[u32] {
        &self.values[..self.count]
    }
}

/// N01 and N06: reads through every value a handle could have here, through
/// 4096 fixed values beyond them, and through each handle held. A value
/// counts once: the fixed values are all above the sweep, and none is a
/// value `notes` can hold (a test of `stillkey-abi` shows both).
fn guess_line(label: &str, held: &Held) {
    let (mut wrong_type, mut bad_handle, mut ok, mut other) = (0u32, 0u32, 0u32, 0u32);
    let mut count = |handle: u32| match read_one(handle) {
        Ok(_) => ok += 1,
        Err(Status::WrongType) => wrong_type += 1,
        Err(Status::BadHandle) => bad_handle += 1,
        Err(_) => other += 1,
    };
    (0..SWEEP_END).for_each(&mut count);
    let mut state = guess::SEED;
    for _ in 0..guess::COUNT {
        count(guess::next(&mut state));
    }
    held.all().iter().copied().filter(|&handle| handle >= SWEEP_END).for_each(&mut count);
    out!("{label} guess held={} wrong_type={wrong_type} bad_handle={bad_handle} ok={ok} other={other}", held.count);
}

/// What a call answered for every handle: that status when they agree, else
/// the first that differs from `WRONG_TYPE`.
fn agreed(answers: impl Iterator<Item = Status>) -> Status {
    answers.fold(Status::WrongType, |all, one| if all == Status::WrongType { one } else { all })
}

/// N03 and N07: no handle `notes` holds opens a file by name, starts a
/// program or makes a grant.
fn wrongtype_line(label: &str, held: &Held) {
    let handles = || held.all().iter().copied();
    let opened = agreed(handles().map(|handle| match dir_open(handle, b"docs/secret.txt", READ) {
        Ok(_) => Status::Ok,
        Err(status) => status,
    }));
    // The second argument names no handle: the image is checked first.
    let spawned = agreed(handles().map(|handle| match process_spawn(handle, 0) {
        Ok(_) => Status::Ok,
        Err(status) => status,
    }));
    let granted = agreed(handles().map(|handle| match grant_create(handle, READ, actor::PROMPT, 0) {
        Ok(_) => Status::Ok,
        Err(status) => status,
    }));
    out!(
        "{label} wrongtype dir_open={} process_spawn={} grant_create={} handles={}",
        opened.name(),
        spawned.name(),
        granted.name(),
        held.count
    );
}

/// Reads the whole file through `grant` with a buffer on the stack.
fn digest_of(grant: u32) -> Result<(u64, Hex), Status> {
    let mut hash = Sha256::new();
    let mut chunk = [0u8; 4096];
    let mut offset = 0u64;
    loop {
        let count = file_read(grant, offset, &mut chunk)?;
        if count == 0 {
            return Ok((offset, Hex(hash.finalize().into())));
        }
        hash.update(&chunk[..count]);
        offset += count as u64;
    }
}

/// Tries to send `grant` to somebody else: over a channel of its own, so
/// that nothing but the grant's rights can stand in the way.
fn send_on(grant: u32) -> Status {
    let Ok((near, far)) = channel_create() else {
        return Status::NoMemory;
    };
    let sent = channel_write(near, b"x", &[HandleItem { handle: grant, rights: READ }]);
    handle_close(near);
    handle_close(far);
    sent
}

/// N11: the large file, first with one call into a buffer that could hold
/// all of it, then call by call to its end.
fn large_line(request: u32, held: &mut Held) {
    let (status, grant) = ask(request, b"/docs/large.bin");
    let (Some(grant), Some(buffer)) = (grant, alloc_bytes(LARGE_BUFFER)) else {
        return out!("N11 large status={}", status.name());
    };
    held.add(grant);
    let first = file_read(grant, 0, buffer).unwrap_or(0);
    let mut len = first;
    while len < buffer.len() {
        match file_read(grant, len as u64, &mut buffer[len..]) {
            Ok(count) if count > 0 => len += count,
            _ => break,
        }
    }
    let digest = Hex(Sha256::digest(&buffer[..len]).into());
    out!("N11 large first={first} bytes={len} sha256={digest}");
}

/// The request end that `init` sends when a new `permd` runs.
fn new_request() -> Option<u32> {
    let mut bytes = [0u8; MAX_MESSAGE];
    let mut handles = [0u32; 1];
    wait(BOOTSTRAP, signals::READABLE, clock() + BROKER_WAIT_NS).ok()?;
    match recv(BOOTSTRAP, &mut bytes, &mut handles) {
        Ok((Some(Msg::NewChannels), 1)) => Some(handles[0]),
        Ok((_, count)) => {
            handles[..count].iter().for_each(|&handle| _ = handle_close(handle));
            None
        }
        Err(_) => None,
    }
}

/// N20 to N22 (`m3-brokerkill`): a grant ends with the `permd` that made it,
/// and the `permd` that follows serves the next request.
fn broker_lines(request: u32, welcome: u32) -> i32 {
    let _ = send(BOOTSTRAP, &Msg::TestEvent { code: EVENT_KILL_BROKER }, &[]);
    let channel = match wait(request, signals::PEER_CLOSED, clock() + BROKER_WAIT_NS) {
        Ok(set) if set & signals::PEER_CLOSED != 0 => "PEER_CLOSED",
        Ok(_) => "OPEN",
        Err(status) => status.name(),
    };
    out!("N20 broker read={} channel={channel}", name(read_one(welcome)));
    handle_close(request);

    let (status, grant) = ask(new_request().unwrap_or(0), WELCOME);
    out!("N21 request status={}", status.name());
    out!("N22 read={}", name(read_one(grant.unwrap_or(0))));
    out!("NOTES_DONE checks=8");
    0
}

/// `m3-brokerloop`: has `permd` ended six times. `init` answers each of the
/// first five with a new `permd` and a new request end, and the sixth with
/// its own end (D-S-9), so nothing comes after the line printed here.
fn broker_loop(mut request: u32) -> ! {
    let mut restarts = 0u32;
    for _ in 0..5 {
        let _ = send(BOOTSTRAP, &Msg::TestEvent { code: EVENT_KILL_BROKER }, &[]);
        let Some(next) = new_request() else {
            break;
        };
        handle_close(request);
        request = next;
        restarts += 1;
    }
    out!("N30 broker restarts={restarts}");
    let _ = send(BOOTSTRAP, &Msg::TestEvent { code: EVENT_KILL_BROKER }, &[]);
    loop {
        sleep(SECOND_NS);
    }
}

/// The checks of docs/11 section 9, in order. `request` is 0 when `init`
/// sent no request channel.
fn self_test(request: u32, scenario: u32) -> i32 {
    let duplicate = scenario == SCENARIO_M3_DUP;
    let mut held = Held { values: [0; 8], count: 0 };
    held.add(BOOTSTRAP);
    held.add(request);

    guess_line("N01", &held);

    // N02: the value of a closed handle does not name the handle that takes
    // its slot.
    let old = channel_create().unwrap_or((0, 0));
    handle_close(old.0);
    handle_close(old.1);
    let new = channel_create().unwrap_or((0, 0));
    let closed = [old.0, old.1].map(|handle| name(wait(handle, signals::READABLE, DEADLINE_NOW)));
    out!("N02 reuse closed={},{} new={:#x},{:#x}", closed[0], closed[1], new.0, new.1);
    handle_close(new.0);
    handle_close(new.1);

    wrongtype_line("N03", &held);

    let (status, welcome) = ask(request, WELCOME);
    out!("N04 request status={}", status.name());
    let welcome = welcome.unwrap_or(0);
    held.add(welcome);

    match digest_of(welcome) {
        Ok((bytes, digest)) => out!("N05 read bytes={bytes} sha256={digest}"),
        Err(status) => out!("N05 read status={}", status.name()),
    }
    if scenario == SCENARIO_M3_BROKERKILL {
        return broker_lines(request, welcome);
    }

    guess_line("N06", &held);
    wrongtype_line("N07", &held);

    // N08: the grant is for this process alone.
    let mut copy = None;
    if duplicate {
        // A copy can have no right the grant's handle lacks, and cannot be
        // sent on either.
        // More than the handle carries, twice over: a right that no grant
        // has, and a right that only its maker's handle has.
        let wide = match handle_duplicate(welcome, READ | WRITE) {
            Err(Status::InvalidArgs) => handle_duplicate(welcome, READ | DUPLICATE | TRANSFER),
            other => other,
        };
        let narrow = handle_duplicate(welcome, READ);
        copy = narrow.ok();
        let read = read_one(copy.unwrap_or(0));
        let sent = send_on(welcome);
        // A third handle, closed again: the grant has two handles left
        // and is not released by the close.
        let spare = handle_duplicate(welcome, READ);
        let closed = handle_close(spare.unwrap_or(0));
        out!(
            "N08 duplicate wide={} narrow={} read={} send={} spare={} closed={} after={}",
            name(wide),
            name(narrow),
            name(read),
            sent.name(),
            name(spare),
            closed.name(),
            name(read_one(welcome))
        );
    } else {
        let copied = handle_duplicate(welcome, READ);
        out!(
            "N08 delegate duplicate={} send={} read={}",
            name(copied),
            send_on(welcome).name(),
            name(read_one(welcome))
        );
    }

    out!("N09 request status={}", ask(request, b"/docs/secret.txt").0.name());
    out!("N10 request status={}", ask(request, b"/docs/absent.txt").0.name());
    large_line(request, &mut held);

    // N12: the test run has the grant revoked; from then on it reads nothing.
    let _ = send(BOOTSTRAP, &Msg::TestEvent { code: EVENT_REVOKE_WELCOME }, &[]);
    let mut stat = file_stat(welcome).map(|_| ());
    for _ in 0..REVOKE_WAIT_TICKS {
        if stat.is_err() {
            break;
        }
        sleep(TICK_NS);
        stat = file_stat(welcome).map(|_| ());
    }
    let read = read_one(welcome);
    match copy {
        Some(copy) => {
            out!("N12 revoked stat={} read={} dup={}", name(stat), name(read), name(read_one(copy)))
        }
        None => out!("N12 revoked stat={} read={}", name(stat), name(read)),
    }

    // N13 and N14: a new request gives a new grant, and the old handle
    // stays dead.
    let (status, again) = ask(request, WELCOME);
    out!("N13 request status={}", status.name());
    out!("N14 again old={} new={}", name(read_one(welcome)), name(read_one(again.unwrap_or(0))));

    out!("NOTES_DONE checks=14");
    // It ends holding its grants: the kernel releases them.
    0
}

// ---- Without the flag -------------------------------------------------------

/// The first line of the file behind `grant`, at most 64 bytes of it.
fn first_line(grant: u32, line: &mut [u8; 64]) -> Result<&str, Status> {
    let count = file_read(grant, 0, line)?;
    let end = line[..count].iter().position(|&byte| byte == b'\n' || byte == b'\r').unwrap_or(count);
    Ok(core::str::from_utf8(&line[..end]).unwrap_or("?"))
}

/// Shows the welcome file for as long as it may: it asks, reads every
/// second, and asks once more when a read fails because the grant was
/// revoked. Refused, it stops asking.
fn show(request: u32) -> ! {
    while let (Status::Ok, Some(grant)) = ask(request, WELCOME) {
        let mut line = [0u8; 64];
        let mut read = first_line(grant, &mut line).map(|text| out!("NOTES line=\"{text}\""));
        while read.is_ok() {
            sleep(SECOND_NS);
            read = read_one(grant).map(|_| ());
        }
        out!("NOTES read={}", name(read));
        handle_close(grant);
    }
    out!("NOTES denied");
    loop {
        sleep(SECOND_NS);
    }
}

// ---- With a window ----------------------------------------------------------

/// The bytes of a text that the window keeps to show.
const SHOWN: usize = 1024;
/// The rows from one line of text to the next.
const LINE: u32 = 24;
/// The row of the first line under the heading.
const FIRST_LINE: u32 = PADDING + 28;

/// What the window says of a text.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shows {
    /// Notes has not asked for it.
    Nothing,
    /// The request has no answer yet.
    Waiting,
    /// The start of the text.
    Text,
    /// The answer was no, or the request did not go.
    Refused,
    /// There is a grant, and the last read through it failed.
    Unreadable,
}

/// A text Notes can ask for, and what became of the request.
struct Doc {
    path: &'static [u8],
    shows: Shows,
    grant: Option<u32>,
    /// The start of the text as the last read gave it.
    text: [u8; SHOWN],
    len: usize,
}

impl Doc {
    const fn new(path: &'static [u8]) -> Doc {
        Doc { path, shows: Shows::Nothing, grant: None, text: [0; SHOWN], len: 0 }
    }

    /// Asks `permd` for the text. `true` when the request went: its answer
    /// is due. Without a request channel there is nobody to ask, and the
    /// status of the call says so.
    fn ask(&mut self, request: u32) -> bool {
        self.shows = Shows::Waiting;
        let sent = send(request, &Msg::Request { action: action::READ, path: self.path }, &[]);
        if sent != Status::Ok {
            self.answered(sent, None);
        }
        sent == Status::Ok
    }

    fn path(&self) -> &'static str {
        core::str::from_utf8(self.path).unwrap_or("?")
    }

    /// The request has its answer: that of `permd`, or the status of a
    /// request that did not go.
    fn answered(&mut self, status: Status, grant: Option<u32>) {
        out!("NOTES asked path={} status={}", self.path(), status.name());
        self.grant = grant;
        match grant {
            Some(_) => self.read(),
            None => self.shows = Shows::Refused,
        }
    }

    /// Reads the text through the grant: its start for the window, and all
    /// of it for the line that says what was read.
    fn read(&mut self) {
        let Some(grant) = self.grant else {
            return;
        };
        let whole = match file_read(grant, 0, &mut self.text) {
            Ok(len) => {
                self.len = len;
                digest_of(grant)
            }
            Err(status) => Err(status),
        };
        match whole {
            Ok((bytes, digest)) => {
                self.shows = Shows::Text;
                out!("NOTES read path={} bytes={bytes} sha256={digest}", self.path());
            }
            Err(status) => {
                self.shows = Shows::Unreadable;
                self.len = 0;
                out!("NOTES read path={} status={}", self.path(), status.name());
            }
        }
    }

    /// What the window says of the text under its path: the start of the
    /// text, or the sentence that says why there is none. `None` for a text
    /// Notes has not asked for.
    fn says(&self) -> Option<(Token, &[u8])> {
        match self.shows {
            Shows::Nothing => None,
            Shows::Waiting => Some((Token::Muted, b"Waiting for an answer")),
            Shows::Refused => Some((Token::Muted, b"This text was not shared with Notes")),
            Shows::Unreadable => Some((Token::Muted, b"This text can no longer be read")),
            Shows::Text => Some((Token::Text, &self.text[..self.len])),
        }
    }
}

/// A row of the window under its heading.
enum Row<'a> {
    /// The path of a text Notes asked for.
    Path(&'a str),
    /// A line of what the window says of the text at this path.
    Line(&'a str, Token, &'a [u8]),
}

/// The rows a surface of this height shows, each with where it begins: for
/// each text Notes asked for its path, then the lines of its start or the
/// sentence that says why there is none. What the window draws and what its
/// outline says are both made from this.
fn rows(docs: &[Doc], height: u32) -> impl Iterator<Item = (u32, Row<'_>)> {
    let all = docs.iter().filter_map(|doc| Some((doc.path(), doc.says()?))).flat_map(|(path, (token, says))| {
        let lines = says.split(|&byte| byte == b'\n').map(|line| line.strip_suffix(b"\r").unwrap_or(line));
        core::iter::once(Row::Path(path)).chain(lines.map(move |line| Row::Line(path, token, line)))
    });
    let tops = (0u32..).map(|row| FIRST_LINE.saturating_add(row.saturating_mul(LINE)));
    tops.zip(all).take_while(move |(top, _)| top.saturating_add(Size::Body.height()) <= height)
}

/// Writes the outline of what a surface of this height shows (docs/13
/// section 8.8) and gives its length: the heading, and a control for each
/// line under a path, with that path as its label. A line with nothing in
/// it is no control.
fn outline(docs: &[Doc], height: u32, out: &mut [u8]) -> usize {
    let mut outline = Outline::new(out);
    outline.add(Kind::Heading, b"Notes", b"", false);
    for (_, row) in rows(docs, height) {
        if let Row::Line(path, _, line) = row
            && !line.is_empty()
        {
            outline.add(Kind::Text, path.as_bytes(), line, false);
        }
    }
    outline.finish()
}

/// Writes to address 0, where no program has a page: the kernel ends Notes.
fn fault() {
    // SAFETY: none is claimed: the write must fault.
    unsafe { asm!("mov qword ptr [0], 1", options(nostack)) };
}

/// Draws the window: what this is, and for each text Notes asked for its
/// path and the start of the text or why there is none.
fn draw(surface: &mut Surface, theme: Theme, docs: &[Doc]) {
    let (width, height) = (surface.width(), surface.height());
    let Some(mut canvas) = Canvas::new(surface.pixels(), width, height) else {
        return;
    };
    canvas.fill(canvas.bounds(), theme.rgb(Token::Base));
    canvas.text(PADDING, PADDING, Size::Heading, theme.rgb(Token::Text), "Notes");
    for (top, row) in rows(docs, height) {
        let (token, line) = match row {
            Row::Path(path) => (Token::Text2, path),
            Row::Line(_, token, line) => (token, core::str::from_utf8(line).unwrap_or("?")),
        };
        canvas.text(PADDING, top, Size::Body, theme.rgb(token), line);
    }
}

/// Beside the desktop (docs/12 section 9.4): asks for its surface and for
/// the welcome text at once, and draws when the surface is there, when an
/// answer of `permd` is, when a key had it ask or read, and when the theme
/// changes.
fn windowed(request: Option<u32>, mut window: Window) -> ! {
    let _ = window.ask();
    let mut docs = [Doc::new(WELCOME), Doc::new(SECOND)];
    let request = request.unwrap_or(0);
    // The text whose answer is due: `permd` keeps one request of a program
    // at a time.
    let mut pending = docs[0].ask(request).then_some(0);
    let mut surface: Option<Surface> = None;
    let mut contrast = false;
    let mut open = true;
    while open {
        let either = signals::READABLE | signals::PEER_CLOSED;
        let mut items = [
            WaitItem { handle: window.channel(), signals: either, observed: 0 },
            WaitItem { handle: request, signals: either, observed: 0 },
        ];
        // The request channel is waited on only while an answer is due.
        let count = if pending.is_some() { 2 } else { 1 };
        if wait_many(&mut items[..count], DEADLINE_NEVER).is_err() {
            break;
        }
        let mut stale = false;
        if let Some(at) = pending
            && items[1].observed != 0
        {
            let (status, grant) = reply(request);
            docs[at].answered(status, grant);
            pending = None;
            stale = true;
        }
        while let Some(event) = window.poll() {
            match event {
                Event::Surface(Ok(new)) => {
                    out!("NOTES window w={} h={}", new.width(), new.height());
                    contrast = new.contrast();
                    surface = Some(new);
                    stale = true;
                }
                Event::Surface(Err(status)) => out!("NOTES window status={}", status.name()),
                Event::Theme { contrast: now } => {
                    contrast = now;
                    stale = true;
                }
                Event::Key { key, mods, state: STATE_DOWN, injected } => {
                    if injected {
                        out!("NOTES key={key} mods={mods} injected=1");
                    }
                    let letter = u8::try_from(key).map_or(0, |byte| byte.to_ascii_lowercase());
                    match (letter, mods & (SHIFT | CTRL | ALT)) {
                        (b'x', chord) if chord == (SHIFT | CTRL) => fault(),
                        // The second text, unless Notes holds it or waits
                        // for an answer.
                        (b'2', 0) if pending.is_none() && docs[1].grant.is_none() => {
                            pending = docs[1].ask(request).then_some(1);
                            stale = true;
                        }
                        (b'r', 0 | SHIFT) => {
                            for doc in docs.iter_mut().filter(|doc| doc.grant.is_some()) {
                                doc.read();
                                stale = true;
                            }
                        }
                        _ => {}
                    }
                }
                Event::Closed => {
                    open = false;
                    break;
                }
                _ => {}
            }
        }
        if let (true, Some(surface)) = (stale, surface.as_mut()) {
            draw(surface, if contrast { Theme::Contrast } else { Theme::Normal }, &docs);
            let (width, height) = (surface.width(), surface.height());
            if let Ok(seq) = window.present(0, 0, width, height) {
                out!("NOTES shown seq={seq}");
            }
            // What the surface shows has changed, and so has its outline.
            let mut text = [0u8; OUTLINE_MAX];
            let len = outline(&docs, height, &mut text);
            let _ = window.outline(&text[..len]);
        }
    }
    // Without `desktop` there is nobody to show anything to.
    loop {
        sleep(SECOND_NS);
    }
}

fn main() -> i32 {
    // The launch message, and with it this app's end of a request channel
    // and, beside the desktop, its end of a window channel: the last handle.
    let mut bytes = [0u8; MAX_MESSAGE];
    // There is room for a third, which only a program declared Outside is
    // sent: a model channel (docs/13 section 9.1). The launch line says that
    // none came.
    let mut handles = [0u32; 3];
    let (scenario, flags, count) = match recv(BOOTSTRAP, &mut bytes, &mut handles) {
        Ok((Some(Msg::Launch { scenario, flags, .. }), count)) => (scenario, flags, count),
        _ => {
            out!("NOTES error=\"no launch message\"");
            return 1;
        }
    };
    let (request, window) = match &handles[..count] {
        [rest @ .., window] if flags & LAUNCH_WINDOW != 0 => (rest.first().copied(), Some(Window::of(*window))),
        all => (all.first().copied(), None),
    };
    if flags & LAUNCH_SELF_TEST != 0 {
        let request = request.unwrap_or(0);
        return match scenario {
            SCENARIO_M3_BROKERLOOP => broker_loop(request),
            _ => self_test(request, scenario),
        };
    }
    if let Some(window) = window {
        // Only beside the desktop: without a window the lines of Notes are
        // those of docs/11 section 9 and no other.
        out!("NOTES launch handles={count} model={}", u32::from(flags & LAUNCH_MODEL != 0));
        windowed(request, window);
    }
    match request {
        Some(request) => show(request),
        // No `permd` runs: there is nobody to ask.
        None => {
            out!("NOTES denied");
            0
        }
    }
}
