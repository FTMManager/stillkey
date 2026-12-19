//! The Assistant's turn loop (docs/13 section 9.5) as a state machine: what
//! it sends, prints and shows for each thing that comes to it. Everything
//! it does to the world goes through `Host`, which the program implements
//! with the calls of the kernel and the host tests with a list.
//!
//! No line it prints has a text the person typed, a text that was typed
//! into an app, a byte of an outline or a file, or more of the model's text
//! than its first `SAID_MAX` bytes.

use core::fmt::{self, Write};

use stillkey_abi::Status;
use stillkey_abi::action::{self, END, READ, SEE, START, TYPE};
use stillkey_abi::assist::{
    CONTROL_DONE, CONTROL_DROPPED, CONTROL_NOT_ALLOWED, CONTROL_NOT_RUNNING, LINES_MAX, Lines, LinesBuf, NO_MODEL_DOWN,
    ROLE_RESULT, ROLE_USER, TARGET_MAX, TEXT_MAX, TOOL_ASK, TOOL_TEXT, TOOLS_MAX, no_model_name, role_name,
};
use stillkey_abi::keys::{STATE_DOWN, STATE_UP};
use stillkey_abi::launcher;

use crate::talk::Kind;
use crate::typed::{self, Stroke};

/// The calls the model has after one text of the person.
pub const CALLS_MAX: usize = 16;
/// The bytes of a text of the model that its line shows.
pub const SAID_MAX: usize = 96;
/// The bytes of a line after `ASSISTANT `: one write is 256 bytes.
pub const LINE_MAX: usize = 246;
/// The bytes of a target that a line shows: with every one of them escaped,
/// the line still has its last word.
pub const TARGET_SHOWN: usize = 48;

/// A message through a grant (docs/13 section 8.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Start,
    Outline,
    End,
    Key { key: u32, mods: u32, state: u32 },
}

/// Everything the Assistant does to the world.
pub trait Host {
    /// A line of the log, after `ASSISTANT `.
    fn line(&mut self, text: &str);
    /// A row of the conversation.
    fn row(&mut self, kind: Kind, text: &[u8]);
    /// `ModelTurn`. `false`: it could not be sent, and there is no model.
    fn turn(&mut self, role: u32, tools: Lines<'_>, text: &[u8]) -> bool;
    /// `RequestList`.
    fn request(&mut self, lines: Lines<'_>) -> Status;
    /// A message through the grant `handle`.
    fn control(&mut self, handle: u32, message: Control) -> Status;
    /// `file_read` through the grant `handle`, from the start of the file.
    fn read(&mut self, handle: u32, buf: &mut [u8]) -> Result<usize, Status>;
    /// A handle the Assistant forgets.
    fn close(&mut self, handle: u32);
}

/// A text of a fixed size that takes what fits.
struct Text<const N: usize> {
    bytes: [u8; N],
    len: usize,
}

impl<const N: usize> Text<N> {
    const fn new() -> Text<N> {
        Text { bytes: [0; N], len: 0 }
    }

    fn push(&mut self, more: &[u8]) {
        let take = more.len().min(N - self.len);
        self.bytes[self.len..self.len + take].copy_from_slice(&more[..take]);
        self.len += take;
    }

    /// Bytes that came from outside as plain ASCII: every other byte is
    /// `\x` and its two digits. A space stays only between quotes. It ends
    /// before a byte that would leave fewer than `after` bytes of room.
    fn escaped(&mut self, bytes: &[u8], quoted: bool, after: usize) {
        for &byte in bytes {
            let plain = match byte {
                b'"' | b'\\' => false,
                b' ' => quoted,
                _ => byte.is_ascii_graphic(),
            };
            if self.len + if plain { 1 } else { 4 } + after > N {
                return;
            }
            if plain {
                self.push(&[byte]);
            } else {
                let _ = write!(self, "\\x{byte:02x}");
            }
        }
    }

    /// A target as a line shows it.
    fn target(&mut self, target: &[u8]) {
        self.escaped(&target[..target.len().min(TARGET_SHOWN)], false, 0);
    }

    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    /// The text of a line, which is ASCII.
    fn as_str(&self) -> &str {
        core::str::from_utf8(self.as_bytes()).unwrap_or("")
    }
}

impl<const N: usize> fmt::Write for Text<N> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.push(text.as_bytes());
        Ok(())
    }
}

/// A line of the log.
type Line = Text<LINE_MAX>;
/// A row the Assistant writes itself, and the first line of a result.
type Words = Text<320>;

/// How a call, or one line of an `ask`, ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    Done,
    Dropped,
    NotAllowed,
    NotRunning,
    Revoked,
    Denied,
    Refused,
    Failed,
    BadText,
    Stopped,
    /// A line of an `ask` that was granted and is held.
    Granted,
    /// One that was granted and given back: sixteen are held.
    Full,
}

impl Outcome {
    /// The word of the `did` line, the word the model reads, and the words
    /// of a row.
    const fn words(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Outcome::Done => ("DONE", "done", "done"),
            Outcome::Dropped => ("DROPPED", "dropped", "dropped"),
            Outcome::NotAllowed => ("NOT_ALLOWED", "not_allowed", "not allowed"),
            Outcome::NotRunning => ("NOT_RUNNING", "not_running", "not running"),
            Outcome::Revoked => ("REVOKED", "revoked", "revoked"),
            Outcome::Denied => ("DENIED", "denied", "denied"),
            Outcome::Refused => ("REFUSED", "refused", "refused"),
            Outcome::Failed => ("FAILED", "failed", "failed"),
            Outcome::BadText => ("BAD_TEXT", "bad_text", "bad text"),
            Outcome::Stopped => ("STOPPED", "stopped", "stopped"),
            Outcome::Granted => ("GRANTED", "granted", "granted"),
            Outcome::Full => ("FULL", "full", "full"),
        }
    }

    /// What `desktop` answered.
    const fn of_control(result: u32) -> Outcome {
        match result {
            CONTROL_DONE => Outcome::Done,
            CONTROL_DROPPED => Outcome::Dropped,
            CONTROL_NOT_ALLOWED => Outcome::NotAllowed,
            CONTROL_NOT_RUNNING => Outcome::NotRunning,
            _ => Outcome::Failed,
        }
    }

    /// How a request for one line ended that brought no handle.
    const fn of_status(status: Option<Status>) -> Outcome {
        match status {
            Some(Status::AccessDenied) => Outcome::Denied,
            _ => Outcome::Refused,
        }
    }
}

/// What a result has after its first line.
enum Body<'a> {
    None,
    /// The first bytes of `Agent::file`.
    File(usize),
    Text(&'a [u8]),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Model {
    /// There is a channel, and `modeld` has not said its state.
    Unsaid,
    None,
    Up,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// The line takes a text, when there is a model.
    Idle,
    /// A turn is out: the model's answer is due.
    Thinking,
    /// A list is out: `permd`'s answer is due.
    Asking,
    /// A message is out through a grant: `desktop`'s answer is due.
    Acting,
}

/// The call under way.
struct Call {
    action: u32,
    target: [u8; TARGET_MAX],
    target_len: usize,
    /// The grant it goes through.
    handle: u32,
    /// `type`: where in the text the next key begins.
    at: usize,
    /// The key whose messages are being sent, and whether the one that is
    /// out is its press.
    stroke: Stroke,
    down: bool,
    /// A key message was sent.
    begun: bool,
    /// The keys whose press was answered `DONE`.
    keys: u32,
    /// The first answer that was not `DONE`.
    first: Option<Outcome>,
}

impl Call {
    const fn none() -> Call {
        Call {
            action: 0,
            target: [0; TARGET_MAX],
            target_len: 0,
            handle: 0,
            at: 0,
            stroke: Stroke { key: 0, mods: 0 },
            down: false,
            begun: false,
            keys: 0,
            first: None,
        }
    }

    fn target(&self) -> &[u8] {
        &self.target[..self.target_len]
    }
}

/// `1 key`, `2 keys`.
fn counted(words: &mut Words, count: u32, one: &str) {
    let _ = write!(words, "{count} {one}{}", if count == 1 { "" } else { "s" });
}

/// The name a person reads for a target: that of the app, or the target as
/// it was written when it is no app.
fn shown(words: &mut Words, target: &[u8]) {
    match launcher::row_of_process(target).and_then(launcher::row) {
        Some(row) => words.push(row.name.as_bytes()),
        None => words.push(target),
    }
}

fn action_word(code: u32) -> &'static str {
    action::name(code).unwrap_or("?")
}

/// The Assistant.
pub struct Agent {
    model: Model,
    phase: Phase,
    /// The model went while a call was under way: its result goes nowhere.
    orphan: bool,
    /// The calls since the person's last text.
    calls: usize,
    /// The grants held, in the order they came, and the handle of each.
    held: LinesBuf,
    handles: [u32; TOOLS_MAX],
    /// The lines of the list that is out, and whether the model asked for
    /// them with `ask`; if not, it is the one line of `call`.
    asked: LinesBuf,
    ask: bool,
    call: Call,
    /// The text of a `type`.
    text: [u8; TEXT_MAX],
    text_len: usize,
    /// What `read` read.
    file: [u8; TEXT_MAX],
    /// A result as the model reads it.
    out: [u8; TEXT_MAX],
}

impl Default for Agent {
    fn default() -> Agent {
        Agent::new()
    }
}

impl Agent {
    pub const fn new() -> Agent {
        Agent {
            model: Model::Unsaid,
            phase: Phase::Idle,
            orphan: false,
            calls: 0,
            held: LinesBuf::new(TOOLS_MAX),
            handles: [0; TOOLS_MAX],
            asked: LinesBuf::new(LINES_MAX),
            ask: false,
            call: Call::none(),
            text: [0; TEXT_MAX],
            text_len: 0,
            file: [0; TEXT_MAX],
            out: [0; TEXT_MAX],
        }
    }

    /// The program has read its launch message. Without a model channel
    /// there is no model; with one, `modeld` says what the state is.
    pub fn start(&mut self, host: &mut impl Host, model_channel: bool) {
        if !model_channel {
            self.none(host);
        }
    }

    /// Whether there is a model: without one the line takes nothing.
    pub fn has_model(&self) -> bool {
        self.model == Model::Up
    }

    /// Whether `Enter` on the line would send its text.
    pub fn can_type(&self) -> bool {
        self.model == Model::Up && self.phase == Phase::Idle
    }

    /// The grant whose answer is due.
    pub fn waits_on(&self) -> Option<u32> {
        (self.phase == Phase::Acting).then_some(self.call.handle)
    }

    /// The lines of the grants held.
    pub fn tools(&self) -> Lines<'_> {
        self.held.lines()
    }

    // ---- The model --------------------------------------------------------

    fn none(&mut self, host: &mut impl Host) {
        if self.model == Model::None {
            return;
        }
        self.model = Model::None;
        host.line("model state=none");
        host.row(Kind::Note, b"No model is connected");
        match self.phase {
            Phase::Idle => {}
            // The answer will not come.
            Phase::Thinking => self.phase = Phase::Idle,
            // The call is finished, and nobody hears of it.
            Phase::Asking | Phase::Acting => self.orphan = true,
        }
    }

    /// `ModelState`.
    pub fn model_state(&mut self, host: &mut impl Host, up: bool) {
        if !up {
            return self.none(host);
        }
        let again = match self.model {
            Model::Up => return,
            Model::Unsaid => false,
            Model::None => true,
        };
        self.model = Model::Up;
        host.line("model state=up");
        if again {
            host.row(Kind::Note, b"The model is connected again");
        }
    }

    /// The model channel was found closed: `modeld` ended.
    pub fn model_closed(&mut self, host: &mut impl Host) {
        self.none(host);
    }

    /// `NoModel`: the turn that is out has no answer.
    pub fn no_model(&mut self, host: &mut impl Host, why: u32) {
        if self.phase == Phase::Thinking {
            let word = no_model_name(why).unwrap_or("?");
            let mut line = Line::new();
            let _ = write!(line, "nomodel why={word}");
            host.line(line.as_str());
            if why != NO_MODEL_DOWN {
                let mut row = Words::new();
                let _ = write!(row, "The model gave no answer: {word}");
                host.row(Kind::Note, row.as_bytes());
                self.phase = Phase::Idle;
            }
        }
        if why == NO_MODEL_DOWN {
            self.none(host);
        }
    }

    // ---- A turn -----------------------------------------------------------

    /// What follows a turn that went or did not.
    fn sent(&mut self, host: &mut impl Host, role: u32, chars: usize, went: bool) {
        if !went {
            self.phase = Phase::Idle;
            return self.none(host);
        }
        let mut line = Line::new();
        let _ = write!(
            line,
            "turn role={} chars={chars} tools={}",
            role_name(role).unwrap_or("?"),
            self.held.lines().count()
        );
        host.line(line.as_str());
        self.phase = Phase::Thinking;
    }

    /// `Enter` on the person's line. `false`: the text was not taken.
    pub fn enter(&mut self, host: &mut impl Host, text: &[u8]) -> bool {
        if !self.can_type() || text.is_empty() || text.len() > TEXT_MAX {
            return false;
        }
        host.row(Kind::You, text);
        self.calls = 0;
        self.orphan = false;
        let went = host.turn(ROLE_USER, self.held.lines(), text);
        self.sent(host, ROLE_USER, text.len(), went);
        true
    }

    /// Sends the first `len` bytes of `out` as the result of the call, when
    /// the model that asked is still there.
    fn result(&mut self, host: &mut impl Host, len: usize) {
        if self.model != Model::Up || self.orphan {
            self.orphan = false;
            self.phase = Phase::Idle;
            return;
        }
        let went = host.turn(ROLE_RESULT, self.held.lines(), &self.out[..len]);
        self.sent(host, ROLE_RESULT, len, went);
    }

    /// `ModelReply`: a text, or one call.
    pub fn reply(&mut self, host: &mut impl Host, tool: u32, lines: Lines<'_>, text: &[u8]) {
        if self.phase != Phase::Thinking {
            return;
        }
        let mut line = Line::new();
        if tool == TOOL_TEXT {
            host.row(Kind::Model, text);
            let _ = write!(line, "said chars={} text=\"", text.len());
            // The quote that ends the text has its place whatever the text is.
            line.escaped(&text[..text.len().min(SAID_MAX)], true, 1);
            line.push(b"\"");
            host.line(line.as_str());
            self.phase = Phase::Idle;
            return;
        }
        let word = if tool == TOOL_ASK { "ask" } else { action_word(tool) };
        let _ = write!(line, "call tool={word} lines={} target=", lines.count());
        line.target(lines.get(0).map_or(&[], |line| line.target));
        host.line(line.as_str());
        if self.calls == CALLS_MAX {
            host.row(Kind::Note, b"Stopped after 16 calls");
            self.phase = Phase::Idle;
            return;
        }
        self.calls += 1;

        let named = |line: stillkey_abi::assist::Line<'_>| action::name(line.action).is_some();
        let is_call = match tool {
            TOOL_ASK => !lines.is_empty() && lines.iter().all(named),
            _ => {
                action::name(tool).is_some()
                    && lines.count() == 1
                    && lines.get(0).is_some_and(|line| line.action == tool)
            }
        };
        if !is_call {
            host.row(Kind::Done, b"Ignored a call that is none");
            let said = b"invalid call";
            self.out[..said.len()].copy_from_slice(said);
            return self.result(host, said.len());
        }
        self.asked.clear();
        for line in lines.iter() {
            self.asked.push(line.action, line.target);
        }
        self.ask = tool == TOOL_ASK;
        if self.ask {
            return self.request(host);
        }
        let target = lines.get(0).map_or(&[][..], |line| line.target);
        self.call = Call::none();
        self.call.action = tool;
        self.call.target[..target.len()].copy_from_slice(target);
        self.call.target_len = target.len();
        if tool == TYPE {
            // A text that cannot be typed is refused before the person is asked for anything.
            if text.len() > TEXT_MAX || typed::strokes(text).is_none() {
                return self.finish(host, Outcome::BadText, Body::None);
            }
            self.text[..text.len()].copy_from_slice(text);
            self.text_len = text.len();
        }
        match self.place_of(tool, target) {
            Some(place) => self.begin(host, self.handles[place]),
            None => self.request(host),
        }
    }

    // ---- Asking -----------------------------------------------------------

    fn request(&mut self, host: &mut impl Host) {
        match host.request(self.asked.lines()) {
            Status::Ok => {
                let mut line = Line::new();
                let _ = write!(line, "asked lines={}", self.asked.lines().count());
                host.line(line.as_str());
                self.phase = Phase::Asking;
            }
            // Nothing was asked: every line is refused.
            status => self.settle(host, |_| Some(status as u32), &[]),
        }
    }

    /// `ReplyList`: a status for each line of the list that is out, and a
    /// handle for each line that was granted, in their order.
    pub fn reply_list(&mut self, host: &mut impl Host, statuses: &[u32], handles: &[u32]) {
        if self.phase != Phase::Asking {
            // Nobody asked: nothing is kept.
            handles.iter().for_each(|&handle| host.close(handle));
            return;
        }
        self.settle(host, |line| statuses.get(line).copied(), handles);
    }

    /// The list that is out was answered as a whole, with one status.
    pub fn refused(&mut self, host: &mut impl Host, status: Status) {
        if self.phase == Phase::Asking {
            self.settle(host, |_| Some(status as u32), &[]);
        }
    }

    /// The list that was asked has its answer: says each line, keeps what
    /// came, and goes on with the call.
    fn settle(&mut self, host: &mut impl Host, code_of: impl Fn(usize) -> Option<u32>, handles: &[u32]) {
        self.phase = Phase::Idle;
        let asked = self.asked;
        let mut outcomes = [Outcome::Refused; LINES_MAX];
        let (mut taken, mut allowed) = (0, 0u32);
        for (at, asked) in asked.lines().iter().enumerate() {
            let code = code_of(at);
            let status = code.and_then(Status::of_code);
            let name = match code {
                None => "NONE",
                Some(_) => status.map_or("?", Status::name),
            };
            let mut line = Line::new();
            let _ = write!(line, "answered i={at} action={} target=", action_word(asked.action));
            line.target(asked.target);
            let _ = write!(line, " status={name}");
            host.line(line.as_str());
            outcomes[at] = match (status, handles.get(taken)) {
                (Some(Status::Ok), Some(&handle)) => {
                    taken += 1;
                    if self.add(host, asked.action, asked.target, handle) {
                        allowed += 1;
                        Outcome::Granted
                    } else {
                        Outcome::Full
                    }
                }
                // Granted, and no handle came with it.
                (Some(Status::Ok), None) => Outcome::Refused,
                _ => Outcome::of_status(status),
            };
        }
        handles[taken..].iter().for_each(|&handle| host.close(handle));
        let count = asked.lines().count();
        let mut row = Words::new();
        row.push(b"Asked for ");
        counted(&mut row, count, "thing");
        let _ = write!(row, ": {allowed} allowed");
        host.row(Kind::Done, row.as_bytes());

        if self.model != Model::Up || self.orphan {
            // What was granted is kept; the call is not begun.
            self.orphan = false;
            return;
        }
        if !self.ask {
            let place = self.place_of(self.call.action, self.call.target());
            return match (outcomes[0], place) {
                (Outcome::Granted, Some(place)) => self.begin(host, self.handles[place]),
                (Outcome::Granted, None) => self.finish(host, Outcome::Failed, Body::None),
                (outcome, _) => self.finish(host, outcome, Body::None),
            };
        }
        let mut len = 0;
        for (at, asked) in asked.lines().iter().enumerate() {
            let mut words = Words::new();
            let _ = write!(words, "{}{} ", if at == 0 { "" } else { "\n" }, action_word(asked.action));
            words.push(asked.target);
            let _ = write!(words, ": {}", outcomes[at].words().1);
            let take = words.len.min(TEXT_MAX - len);
            self.out[len..len + take].copy_from_slice(&words.as_bytes()[..take]);
            len += take;
        }
        self.result(host, len);
    }

    // ---- The grants held --------------------------------------------------

    fn place_of(&self, action: u32, target: &[u8]) -> Option<usize> {
        self.held.lines().iter().position(|line| line.action == action && line.target == target)
    }

    /// Keeps a grant. `false`: it was given back, because its line is none
    /// or sixteen are held.
    fn add(&mut self, host: &mut impl Host, action: u32, target: &[u8], handle: u32) -> bool {
        if action::name(action).is_none() {
            host.close(handle);
            return false;
        }
        if let Some(place) = self.place_of(action, target) {
            // The line is granted again: the new handle takes the place of the old one.
            let old = self.handles[place];
            host.close(old);
            self.handles[place] = handle;
            // A closed handle's number can come to stand for another object:
            // a call that waits on it ends here.
            if self.phase == Phase::Acting && self.call.handle == old {
                self.finish(host, Outcome::Revoked, Body::None);
            }
            return true;
        }
        let place = self.held.lines().count() as usize;
        if !self.held.push(action, target) {
            host.close(handle);
            return false;
        }
        self.handles[place] = handle;
        true
    }

    /// Closes a handle and forgets its grant. `false`: it holds none.
    fn forget(&mut self, host: &mut impl Host, handle: u32) -> bool {
        let count = self.held.lines().count() as usize;
        let Some(gone) = self.handles[..count].iter().position(|&held| held == handle) else {
            return false;
        };
        host.close(handle);
        let old = self.held;
        self.held.clear();
        for (place, line) in old.lines().iter().enumerate().filter(|&(place, _)| place != gone) {
            self.held.push(line.action, line.target);
            self.handles[if place < gone { place } else { place - 1 }] = self.handles[place];
        }
        true
    }

    /// `Given`: what the person gave on the access sheet, a handle for each
    /// line.
    pub fn given(&mut self, host: &mut impl Host, lines: Lines<'_>, handles: &[u32]) {
        for (line, &handle) in lines.iter().zip(handles) {
            self.add(host, line.action, line.target, handle);
        }
        handles.iter().skip(lines.count() as usize).for_each(|&handle| host.close(handle));
    }

    /// The use of a grant said `REVOKED`: it is forgotten, and a call that
    /// waits on it ends.
    pub fn lost(&mut self, host: &mut impl Host, handle: u32) {
        if self.forget(host, handle) && self.phase == Phase::Acting && self.call.handle == handle {
            self.finish(host, Outcome::Revoked, Body::None);
        }
    }

    // ---- A call -----------------------------------------------------------

    /// Carries out the call through its grant.
    fn begin(&mut self, host: &mut impl Host, handle: u32) {
        self.call.handle = handle;
        match self.call.action {
            READ => match host.read(handle, &mut self.file) {
                Ok(len) => self.finish(host, Outcome::Done, Body::File(len.min(TEXT_MAX))),
                Err(Status::Revoked) => {
                    self.forget(host, handle);
                    self.finish(host, Outcome::Revoked, Body::None);
                }
                Err(_) => self.finish(host, Outcome::Failed, Body::None),
            },
            TYPE => self.press(host),
            START => self.act(host, Control::Start),
            SEE => self.act(host, Control::Outline),
            _ => self.act(host, Control::End),
        }
    }

    /// Sends a message through the call's grant, whose answer is then due.
    fn act(&mut self, host: &mut impl Host, message: Control) {
        match host.control(self.call.handle, message) {
            Status::Ok => self.phase = Phase::Acting,
            Status::Revoked => {
                self.forget(host, self.call.handle);
                self.finish(host, Outcome::Revoked, Body::None);
            }
            _ => self.finish(host, Outcome::Failed, Body::None),
        }
    }

    /// Presses the next key of the text, or ends the typing: every key was
    /// typed, or the model is gone and no further key is begun.
    fn press(&mut self, host: &mut impl Host) {
        let gone = self.model != Model::Up || self.orphan;
        match typed::first(&self.text[self.call.at..self.text_len]) {
            None => self.finish(host, self.call.first.unwrap_or(Outcome::Done), Body::None),
            Some(_) if gone => self.finish(host, Outcome::Stopped, Body::None),
            Some((stroke, took)) => {
                self.call.stroke = stroke;
                self.call.at += took;
                self.call.down = true;
                self.call.begun = true;
                self.act(host, Control::Key { key: stroke.key, mods: stroke.mods, state: STATE_DOWN });
            }
        }
    }

    /// The answer to a key message: every message is sent whatever the
    /// answers are, and the first that was not `DONE` is the result.
    fn typed(&mut self, host: &mut impl Host, outcome: Outcome) {
        if outcome != Outcome::Done && self.call.first.is_none() {
            self.call.first = Some(outcome);
        }
        if !self.call.down {
            return self.press(host);
        }
        if outcome == Outcome::Done {
            self.call.keys += 1;
        }
        self.call.down = false;
        let Stroke { key, mods } = self.call.stroke;
        self.act(host, Control::Key { key, mods, state: STATE_UP });
    }

    /// `ControlReply` through the grant `handle`.
    pub fn control_reply(&mut self, host: &mut impl Host, handle: u32, result: u32) {
        if self.waits_on() != Some(handle) {
            return;
        }
        let outcome = Outcome::of_control(result);
        match self.call.action {
            TYPE => self.typed(host, outcome),
            // An outline is the answer that says a `see` was done.
            SEE if outcome == Outcome::Done => self.finish(host, Outcome::Failed, Body::None),
            _ => self.finish(host, outcome, Body::None),
        }
    }

    /// `Outline` through the grant `handle`.
    pub fn outline(&mut self, host: &mut impl Host, handle: u32, text: &[u8]) {
        if self.waits_on() != Some(handle) {
            return;
        }
        match self.call.action {
            SEE => self.finish(host, Outcome::Done, Body::Text(text)),
            TYPE => self.typed(host, Outcome::Failed),
            _ => self.finish(host, Outcome::Failed, Body::None),
        }
    }

    /// The call has ended: its line, its row, and its result for the model.
    fn finish(&mut self, host: &mut impl Host, outcome: Outcome, body: Body<'_>) {
        self.phase = Phase::Idle;
        let (action, keys, begun) = (self.call.action, self.call.keys, self.call.begun);
        let (capitals, word, said) = outcome.words();
        let mut line = Line::new();
        let _ = write!(line, "did action={} target=", action_word(action));
        line.target(self.call.target());
        let _ = write!(line, " result={capitals}");
        if action == TYPE {
            let _ = write!(line, " keys={keys}");
        }
        host.line(line.as_str());

        let mut row = Words::new();
        if outcome == Outcome::Done {
            match action {
                START => row.push(b"Started "),
                END => row.push(b"Ended "),
                SEE => row.push(b"Read the outline of "),
                READ => row.push(b"Read "),
                _ => {
                    row.push(b"Typed ");
                    counted(&mut row, keys, "key");
                    row.push(b" in ");
                }
            }
            shown(&mut row, self.call.target());
        } else {
            row.push(match action {
                START => b"Start ".as_slice(),
                END => b"End ",
                SEE => b"See ",
                READ => b"Read ",
                _ => b"Type in ",
            });
            shown(&mut row, self.call.target());
            let _ = write!(row, ": {said}");
            if action == TYPE && begun {
                row.push(b" after ");
                counted(&mut row, keys, "key");
            }
        }
        host.row(Kind::Done, row.as_bytes());

        // `<action> <target>: <word>`, and what was seen or read after a line break.
        let mut first = Words::new();
        let _ = write!(first, "{} ", action_word(action));
        first.push(self.call.target());
        let _ = write!(first, ": {word}");
        if action == TYPE {
            let _ = write!(first, " keys={keys}");
        }
        let mut len = first.len;
        self.out[..len].copy_from_slice(first.as_bytes());
        let body = match body {
            Body::None => None,
            Body::File(read) => Some(&self.file[..read]),
            Body::Text(text) => Some(text),
        };
        if let Some(body) = body {
            const CUT: &[u8] = b" [cut]";
            self.out[len] = b'\n';
            len += 1;
            let room = TEXT_MAX - len;
            let (kept, mark) = if body.len() > room { (room - CUT.len(), CUT) } else { (body.len(), &[][..]) };
            self.out[len..len + kept].copy_from_slice(&body[..kept]);
            self.out[len + kept..len + kept + mark.len()].copy_from_slice(mark);
            len += kept + mark.len();
        }
        self.result(host, len);
    }
}
