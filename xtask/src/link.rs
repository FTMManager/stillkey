//! The host's end of the model link (docs/13 sections 6 and 9.8): the second
//! serial port of the VM. What the guest sends is in `link.out`, a plain
//! file, which never pushes back; what the guest is sent goes into the named
//! pipe `link.in`. Here are that end, the echo back end of `m4-link`, which
//! frames nothing and sends what the test gives it, and the bridge: it
//! answers the frames of `modeld` with what its back end returns, and
//! keeps the record `link.log`. The scripted back end plays a script.

use std::fs;
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use stillkey_abi::action;
use stillkey_abi::assist::{
    LINES_MAX, LinesBuf, NO_MODEL_BUSY, NO_MODEL_DOWN, NO_MODEL_REFUSED, NO_MODEL_TIMEOUT, ROLE_RESULT, ROLE_USER,
    TARGET_MAX, TARGETS_MAX, TEXT_MAX, TOOL_ASK, TOOLS_MAX, no_model_name, role_name,
};
use stillkey_abi::link::{FRAME_MAX, Frame, Scan, VERSION, scan};

use crate::provider;
use crate::qemu;
use crate::util::workspace_root;

/// `O_NONBLOCK` on Linux, where `xtask` runs its VMs (docs/07): a write to
/// a pipe that is full comes back at once.
const O_NONBLOCK: i32 = 0o4000;

/// The two parts of the echo test (docs/13 section 9.9): the bytes the
/// guest echoes as they come, and the bytes that are sent while it sleeps.
pub const FIRST: usize = 65_536;
pub const SECOND: usize = 16_384;

/// The host's end of the link of one run.
pub struct Host {
    /// The pipe QEMU reads from. It is open for reading too, which keeps
    /// the open from waiting for QEMU and the pipe from ending.
    pipe: fs::File,
    out: PathBuf,
    /// The bytes of `link.out` that `take` has given.
    taken: u64,
    log: fs::File,
}

/// Makes the link's pipe in the run directory and opens the host's end,
/// before QEMU starts: QEMU waits at its start until the pipe has a writer.
/// What a run before this one left is removed.
pub fn open(dir: &Path) -> Result<Host, String> {
    let (input, out) = (qemu::link_in(dir), qemu::link_out(dir));
    let _ = fs::remove_file(&input);
    let _ = fs::remove_file(&out);
    let made = Command::new("mkfifo").arg(&input).status().map_err(|e| format!("mkfifo: {e}"))?;
    if !made.success() {
        return Err(format!("mkfifo {}: {made}", input.display()));
    }
    let pipe = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(O_NONBLOCK)
        .open(&input)
        .map_err(|e| format!("{}: {e}", input.display()))?;
    let record = dir.join("link.log");
    let log = fs::File::create(&record).map_err(|e| format!("{}: {e}", record.display()))?;
    Ok(Host { pipe, out, taken: 0, log })
}

impl Host {
    /// Sends the bytes to the guest. A pipe that is full is waited for,
    /// until `over` says that the VM is gone.
    pub fn send(&mut self, bytes: &[u8], over: &AtomicBool) -> Result<(), String> {
        let mut sent = 0;
        while sent < bytes.len() {
            match self.pipe.write(&bytes[sent..]) {
                Ok(count) => sent += count,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    if over.load(Ordering::Relaxed) {
                        return Err(format!("the VM ended with {sent} of {} bytes sent", bytes.len()));
                    }
                    thread::sleep(Duration::from_millis(5));
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(format!("link.in: {e}")),
            }
        }
        Ok(())
    }

    /// The bytes the guest has sent since the last call.
    pub fn take(&mut self) -> Result<Vec<u8>, String> {
        let failed = |e: std::io::Error| format!("link.out: {e}");
        let mut file = match fs::File::open(&self.out) {
            Ok(file) => file,
            // QEMU has not made it yet.
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(failed(e)),
        };
        file.seek(SeekFrom::Start(self.taken)).map_err(failed)?;
        let mut new = Vec::new();
        file.read_to_end(&mut new).map_err(failed)?;
        self.taken += new.len() as u64;
        Ok(new)
    }

    /// Leaves out what the guest's side has sent up to now, and says how
    /// many bytes that is. Before the kernel runs it is the firmware that
    /// writes: OVMF sends its console text to every serial port.
    pub fn skip(&mut self) -> Result<usize, String> {
        Ok(self.take()?.len())
    }

    /// A line of `link.log` that says what happened.
    pub fn note(&mut self, text: &str) {
        let _ = writeln!(self.log, "{}", note(text));
    }

    /// A line of `link.log` with bytes of one direction.
    fn chunk(&mut self, mark: char, bytes: &[u8]) {
        let _ = writeln!(self.log, "{}", chunk(mark, bytes));
    }
}

/// The bytes of the echo test: in step with no block, no ring and no chip,
/// and no two neighbours alike.
pub fn pattern(len: usize) -> Vec<u8> {
    (0..len as u32).map(|n| (n.wrapping_mul(2_654_435_761) >> 24) as u8).collect()
}

/// Why `back` is not the start of `sent`, if it is not.
pub fn differs(sent: &[u8], back: &[u8]) -> Option<String> {
    if let Some(at) = sent.iter().zip(back).position(|(sent, back)| sent != back) {
        return Some(format!("byte {at} came back as {:#04x}, sent {:#04x}", back[at], sent[at]));
    }
    (back.len() > sent.len()).then(|| format!("{} bytes came back, {} were sent", back.len(), sent.len()))
}

/// How far an exchange is.
const RUNNING: u8 = 0;
const PASSED: u8 = 1;
const FAILED: u8 = 2;

/// The echo back end at work: a thread that sends the pattern in its two
/// parts and compares what comes back, byte for byte.
pub struct Echo {
    ready: Arc<AtomicBool>,
    over: Arc<AtomicBool>,
    state: Arc<AtomicU8>,
    thread: Option<JoinHandle<Result<(), String>>>,
    verdict: Option<Result<(), String>>,
}

impl Echo {
    /// Starts the thread, which sends nothing before `ready`: the host
    /// never speaks first. `first` and `second` are the lengths of the two
    /// parts.
    pub fn start(mut host: Host, first: usize, second: usize) -> Echo {
        let flag = || Arc::new(AtomicBool::new(false));
        let (ready, over, state) = (flag(), flag(), Arc::new(AtomicU8::new(RUNNING)));
        let (is_ready, is_over, ended) = (ready.clone(), over.clone(), state.clone());
        let thread = thread::spawn(move || {
            let result = exchange(&mut host, first, second, &is_ready, &is_over);
            ended.store(if result.is_ok() { PASSED } else { FAILED }, Ordering::Relaxed);
            // The pipe keeps its writer for as long as the VM runs.
            while !is_over.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(10));
            }
            result
        });
        Echo { ready, over, state, thread: Some(thread), verdict: None }
    }

    /// The guest said that it reads the link from now on.
    pub fn ready(&self) {
        self.ready.store(true, Ordering::Relaxed);
    }

    /// Whether the exchange has ended, well or not.
    #[cfg(test)]
    fn finished(&self) -> bool {
        self.state.load(Ordering::Relaxed) != RUNNING
    }

    /// Whether the exchange has ended with a failure.
    pub fn failed(&self) -> bool {
        self.state.load(Ordering::Relaxed) == FAILED
    }

    /// The VM is gone: how the exchange went. What was still owed then is
    /// a failure.
    pub fn end(&mut self) -> Result<(), String> {
        if let Some(thread) = self.thread.take() {
            self.over.store(true, Ordering::Relaxed);
            self.verdict = Some(thread.join().unwrap_or_else(|_| Err("the echo thread panicked".to_string())));
        }
        self.verdict.clone().unwrap_or_else(|| Err("the echo thread left no verdict".to_string()))
    }
}

impl Drop for Echo {
    fn drop(&mut self) {
        let _ = self.end();
    }
}

fn exchange(host: &mut Host, first: usize, second: usize, ready: &AtomicBool, over: &AtomicBool) -> Result<(), String> {
    while !ready.load(Ordering::Relaxed) {
        if over.load(Ordering::Relaxed) {
            return Err("the VM ended before the guest read the link".to_string());
        }
        thread::sleep(Duration::from_millis(10));
    }
    // The guest has sent nothing yet: what is there is the firmware's.
    let before = host.skip()?;
    host.note(&format!("ECHO before bytes={before}"));
    let all = pattern(first + second);
    let mut back = Vec::new();
    for (from, to) in [(0, first), (first, first + second)] {
        host.send(&all[from..to], over)?;
        host.note(&format!("ECHO sent bytes={}", to - from));
        loop {
            // What was there when the VM ended is still read.
            let last = over.load(Ordering::Relaxed);
            back.extend(host.take()?);
            if let Some(why) = differs(&all[..to], &back) {
                host.note(&format!("ECHO {why}"));
                return Err(why);
            }
            if back.len() == to {
                break;
            }
            if last {
                return Err(format!("the VM ended with {} of {to} bytes back", back.len()));
            }
            thread::sleep(Duration::from_millis(10));
        }
        host.note(&format!("ECHO back bytes={to}"));
    }
    Ok(())
}

// ---- The bridge (docs/13 section 9.8) ---------------------------------------

/// The key of the scripted back end: the marker string of criterion 37. The
/// back end has a key like the provider's and uses it for nothing; no frame
/// that holds it goes to the guest.
pub const SCRIPT_KEY: &str = "STILLKEY-MARKER-KEY-7f3a9c2e51d84b06";

/// One line of a list as the host keeps it: the action's code and the target.
pub type Line = (u32, Vec<u8>);

/// What goes back to the guest for a turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    Text(Vec<u8>),
    Call { tool: u32, lines: Vec<Line>, text: Vec<u8> },
    NoModel(u32),
}

/// One thing a block of a script expects of its turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Expect {
    Role(u32),
    /// The turn's text has these bytes somewhere in it.
    Text(Vec<u8>),
    /// The tools held are these, in this order, and no other.
    Tools(Vec<Line>),
}

/// One block of a script: what it expects of the turn it takes, each with
/// its line; the name its reply waits for; the reply. `line` is that of its
/// `turn`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub line: usize,
    pub expects: Vec<(usize, Expect)>,
    pub wait: Option<String>,
    pub reply: Reply,
}

/// A `TURN` as the host keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Turn {
    pub client: u32,
    pub role: u32,
    pub tools: Vec<Line>,
    pub text: Vec<u8>,
}

/// The first word of a statement and what stands after it.
fn split(text: &str) -> (&str, &str) {
    match text.split_once(char::is_whitespace) {
        Some((word, rest)) => (word, rest.trim_start()),
        None => (text, ""),
    }
}

/// The lines of `action:target,…`, at most `max` of them and no more than a
/// frame takes. A list of nothing is the list of no line.
fn lines_of(list: &str, max: usize) -> Result<Vec<Line>, String> {
    let mut lines = Vec::new();
    let mut fits = LinesBuf::new(max);
    for item in list.split(',').filter(|_| !list.is_empty()) {
        let Some((word, target)) = item.split_once(':') else {
            return Err(format!("`{item}` is no `action:target`"));
        };
        let Some(code) = action::of_name(word.as_bytes()) else {
            return Err(format!("`{word}` is none of `start`, `see`, `type`, `end` and `read`"));
        };
        if target.is_empty() || target.contains(char::is_whitespace) {
            return Err(format!("`{item}` needs a target of one word"));
        }
        if !fits.push(code, target.as_bytes()) {
            let (one, all) = (TARGET_MAX, TARGETS_MAX);
            return Err(format!("a list is at most {max} lines, a target {one} bytes and the targets {all}"));
        }
        lines.push((code, target.as_bytes().to_vec()));
    }
    Ok(lines)
}

/// A text as a frame carries it.
fn text_of(text: &str) -> Result<Vec<u8>, String> {
    if text.len() > TEXT_MAX {
        return Err(format!("a text is at most {TEXT_MAX} bytes; this one has {}", text.len()));
    }
    Ok(text.as_bytes().to_vec())
}

fn expect_of(what: &str) -> Result<Expect, String> {
    if let Some(role) = what.strip_prefix("role=") {
        return [ROLE_USER, ROLE_RESULT]
            .into_iter()
            .find(|&code| role_name(code) == Some(role))
            .map(Expect::Role)
            .ok_or_else(|| format!("a role is `user` or `result`, not `{role}`"));
    }
    if let Some(part) = what.strip_prefix("text~") {
        if part.is_empty() {
            return Err("`text~` needs the part to look for".to_string());
        }
        return text_of(part).map(Expect::Text);
    }
    match what.strip_prefix("tools=") {
        Some(list) => lines_of(list, TOOLS_MAX).map(Expect::Tools),
        None => Err("`expect` takes `role=`, `text~` or `tools=`".to_string()),
    }
}

fn reply_of(what: &str) -> Result<Reply, String> {
    let (kind, rest) = split(what);
    match kind {
        "text" => text_of(rest).map(Reply::Text),
        "call" => {
            let (tool, rest) = split(rest);
            if tool == "ask" {
                let (list, text) = split(rest);
                let lines = lines_of(list, LINES_MAX)?;
                if lines.is_empty() {
                    return Err("`ask` needs its lines: `action:target,…`".to_string());
                }
                return Ok(Reply::Call { tool: TOOL_ASK, lines, text: text_of(text)? });
            }
            let Some(code) = action::of_name(tool.as_bytes()) else {
                return Err(format!("a call is `start`, `see`, `type`, `end`, `read` or `ask`, not `{tool}`"));
            };
            let (target, text) = split(rest);
            if target.is_empty() {
                return Err(format!("`{tool}` needs a target"));
            }
            if code != action::TYPE && !text.is_empty() {
                return Err(format!("`{tool}` takes a target of one word and no text"));
            }
            if !LinesBuf::new(1).push(code, target.as_bytes()) {
                return Err(format!("a target is at most {TARGET_MAX} bytes"));
            }
            Ok(Reply::Call { tool: code, lines: vec![(code, target.as_bytes().to_vec())], text: text_of(text)? })
        }
        "nomodel" => [NO_MODEL_DOWN, NO_MODEL_TIMEOUT, NO_MODEL_REFUSED, NO_MODEL_BUSY]
            .into_iter()
            .find(|&why| no_model_name(why) == Some(rest))
            .map(Reply::NoModel)
            .ok_or_else(|| "`nomodel` takes `down`, `timeout`, `refused` or `busy`".to_string()),
        _ => Err("a reply is `text`, `call` or `nomodel`".to_string()),
    }
}

/// Reads a script of the scripted back end (docs/13 section 9.8): blocks of
/// `turn`, `expect …`, `wait <name>` and one `reply …`, which ends its
/// block. A statement is its line without the spaces at its ends; a line
/// that begins with `#` is a comment. An error begins `line <n>: `.
pub fn parse(script: &str) -> Result<Vec<Block>, String> {
    /// A block whose reply has not come.
    struct Open {
        line: usize,
        expects: Vec<(usize, Expect)>,
        wait: Option<String>,
    }
    let no_reply = |open: &Open| format!("line {}: the block has no reply", open.line);
    let mut blocks: Vec<Block> = Vec::new();
    let mut open: Option<Open> = None;
    for (index, raw) in script.lines().enumerate() {
        let number = index + 1;
        let fail = |why: String| format!("line {number}: {why}");
        let statement = raw.trim();
        if statement.is_empty() || statement.starts_with('#') {
            continue;
        }
        let (word, rest) = split(statement);
        if word == "turn" {
            if !rest.is_empty() {
                return Err(fail("`turn` stands alone".to_string()));
            }
            if let Some(open) = &open {
                return Err(no_reply(open));
            }
            open = Some(Open { line: number, expects: Vec::new(), wait: None });
            continue;
        }
        let Some(mut block) = open.take() else {
            return Err(fail(format!(
                "`{word}` stands in no block: a block begins with `turn` and ends with its reply"
            )));
        };
        match word {
            "expect" => block.expects.push((number, expect_of(rest).map_err(fail)?)),
            "wait" => {
                let name = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
                if rest.is_empty() || !rest.bytes().all(name) {
                    return Err(fail("a name to wait for is made of `a` to `z`, `0` to `9` and `-`".to_string()));
                }
                if block.wait.is_some() {
                    return Err(fail("a block waits for one name".to_string()));
                }
                // A name that was released stays released: a second wait for it would hold nothing.
                if blocks.iter().any(|block| block.wait.as_deref() == Some(rest)) {
                    return Err(fail(format!("`{rest}` is waited for by a block above")));
                }
                block.wait = Some(rest.to_string());
            }
            "reply" => {
                let reply = reply_of(rest).map_err(fail)?;
                blocks.push(Block { line: block.line, expects: block.expects, wait: block.wait, reply });
                continue;
            }
            _ => return Err(fail(format!("`{word}` is no statement"))),
        }
        open = Some(block);
    }
    match &open {
        Some(open) => Err(no_reply(open)),
        None => Ok(blocks),
    }
}

/// Whether `part` stands somewhere in `bytes`.
fn contains(bytes: &[u8], part: &[u8]) -> bool {
    part.is_empty() || bytes.windows(part.len()).any(|window| window == part)
}

/// Bytes of the guest or of a script as plain ASCII for one line of a note:
/// every other byte is `\x` and its two digits. A space stays only where
/// the bytes stand in quotes, and a comma only there.
fn escaped(bytes: &[u8], quoted: bool) -> String {
    let mut out = String::new();
    for &byte in bytes {
        let plain = match byte {
            b'"' | b'\\' => false,
            b' ' | b',' => quoted,
            _ => byte.is_ascii_graphic(),
        };
        if plain {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("\\x{byte:02x}"));
        }
    }
    out
}

/// The name of a code, or its number when it has none.
fn named(name: Option<&str>, code: u32) -> String {
    name.map_or_else(|| code.to_string(), str::to_string)
}

fn tool_word(tool: u32) -> String {
    if tool == TOOL_ASK { "ask".to_string() } else { named(action::name(tool), tool) }
}

/// A list as a script writes it.
fn listed(lines: &[Line]) -> String {
    let line = |(code, target): &Line| format!("{}:{}", named(action::name(*code), *code), escaped(target, false));
    lines.iter().map(line).collect::<Vec<_>>().join(",")
}

/// A script as it is played: each turn takes the next block.
pub struct Script {
    blocks: Vec<Block>,
    /// The blocks that turns have taken.
    used: usize,
    turns: usize,
}

impl Script {
    pub fn new(blocks: Vec<Block>) -> Script {
        Script { blocks, used: 0, turns: 0 }
    }

    /// The block of the next turn, when everything it expects holds. If
    /// not, what did not hold, with the turn and the line; the block is used
    /// up all the same. A turn after the last block has none.
    pub fn play(&mut self, turn: &Turn) -> Result<&Block, String> {
        self.turns += 1;
        let number = self.turns;
        let Some(block) = self.blocks.get(self.used) else {
            return Err(format!("turn={number} no block"));
        };
        self.used += 1;
        for (line, expect) in &block.expects {
            let role = |role: u32| named(role_name(role), role);
            let lacks = match expect {
                Expect::Role(want) if *want != turn.role => format!("role={} want={}", role(turn.role), role(*want)),
                Expect::Text(part) if !contains(&turn.text, part) => format!("text lacks \"{}\"", escaped(part, true)),
                Expect::Tools(want) if *want != turn.tools => {
                    format!("tools={} want={}", listed(&turn.tools), listed(want))
                }
                _ => continue,
            };
            return Err(format!("turn={number} line={line} {lacks}"));
        }
        Ok(block)
    }

    /// The turns that came.
    pub fn turns(&self) -> usize {
        self.turns
    }

    /// The blocks that no turn took.
    pub fn unused(&self) -> usize {
        self.blocks.len() - self.used
    }
}

/// What the bridge does with what it read: bytes for the guest, and notes
/// for the record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Out {
    Send(Vec<u8>),
    Note(String),
}

/// A reply that waits for the walk to release its name.
struct Held {
    turn: usize,
    client: u32,
    name: String,
    reply: Reply,
}

/// A frame of the guest as the bridge keeps it.
enum Heard {
    Hello(u8),
    Turn(Turn),
    /// A frame only the host sends, by its kind.
    Other(u8),
}

/// What answers the turns: a script, or the provider.
enum Answers {
    Script(Script),
    Provider(provider::Back),
}

/// The bridge without its files: the bytes of the guest go in, and what
/// comes out is the frames for the guest and the notes of the record.
pub struct Core {
    answers: Answers,
    /// The key of the back end. No frame that holds it goes to the guest.
    key: Vec<u8>,
    /// What the guest sent and no frame has used yet.
    stream: Vec<u8>,
    /// The bytes since the last frame that belong to none.
    noise: usize,
    held: Vec<Held>,
    released: Vec<String>,
}

/// The whole frame of a reply, when it is one.
fn framed(client: u32, reply: &Reply, out: &mut [u8]) -> Option<usize> {
    match reply {
        Reply::Text(text) => Frame::Text { client, text }.encode(out),
        Reply::Call { tool, lines, text } => {
            let mut list = LinesBuf::new(LINES_MAX);
            if !lines.iter().all(|(code, target)| list.push(*code, target)) {
                return None;
            }
            Frame::Call { client, tool: *tool, lines: list.lines(), text }.encode(out)
        }
        Reply::NoModel(why) => Frame::NoModel { client, why: *why }.encode(out),
    }
}

/// Whether the link carries a reply as one frame.
pub fn fits(reply: &Reply) -> bool {
    framed(0, reply, &mut [0u8; FRAME_MAX]).is_some()
}

/// `NO_MODEL {refused}` for a client.
fn refused(client: u32) -> Out {
    let mut bytes = [0u8; FRAME_MAX];
    let len = Frame::NoModel { client, why: NO_MODEL_REFUSED }.encode(&mut bytes).unwrap_or(0);
    Out::Send(bytes[..len].to_vec())
}

impl Core {
    /// The bridge with the scripted back end.
    pub fn scripted(blocks: Vec<Block>) -> Core {
        Core::with(Answers::Script(Script::new(blocks)), SCRIPT_KEY)
    }

    /// The bridge with the provider back end. `post` is how a request
    /// leaves: `provider::curl`, or what a test puts in its place.
    pub fn provider(key: String, post: provider::Post) -> Core {
        let frames = key.clone();
        Core::with(Answers::Provider(provider::Back::new(key, post)), &frames)
    }

    fn with(answers: Answers, key: &str) -> Core {
        Core {
            answers,
            key: key.as_bytes().to_vec(),
            stream: Vec::new(),
            noise: 0,
            held: Vec::new(),
            released: Vec::new(),
        }
    }

    /// The turns taken so far.
    fn turns(&self) -> usize {
        match &self.answers {
            Answers::Script(script) => script.turns(),
            Answers::Provider(back) => back.turns(),
        }
    }

    /// Takes bytes of the guest, in whatever pieces they come, and answers
    /// every whole frame in them: `HELLO` with the bridge's version, `TURN`
    /// with what the back end returns.
    pub fn read(&mut self, bytes: &[u8]) -> Vec<Out> {
        self.stream.extend_from_slice(bytes);
        let mut out = Vec::new();
        loop {
            let found = match scan(&self.stream) {
                Scan::More { skip } => Err(skip),
                Scan::Frame { frame, used } => {
                    let heard = match frame {
                        Frame::Hello { version } => Heard::Hello(version),
                        Frame::Turn { client, role, tools, text } => {
                            let tools = tools.iter().map(|line| (line.action, line.target.to_vec())).collect();
                            Heard::Turn(Turn { client, role, tools, text: text.to_vec() })
                        }
                        other => Heard::Other(other.kind()),
                    };
                    // What stood before the frame is no part of it.
                    let len = frame.encode(&mut [0u8; FRAME_MAX]).unwrap_or(used);
                    Ok((heard, used, used - len))
                }
            };
            let (heard, used, before) = match found {
                Ok(found) => found,
                Err(skip) => {
                    self.noise += skip;
                    self.stream.drain(..skip);
                    return out;
                }
            };
            self.stream.drain(..used);
            // One note for all of it: before the kernel runs, the firmware
            // writes its console text to this port too.
            let noise = std::mem::take(&mut self.noise) + before;
            if noise > 0 {
                out.push(Out::Note(format!("NOISE bytes={noise}")));
            }
            match heard {
                Heard::Hello(version) => {
                    out.push(Out::Note(format!("HELLO version={version}")));
                    let mut bytes = [0u8; FRAME_MAX];
                    let len = Frame::HelloAck { version: VERSION }.encode(&mut bytes).unwrap_or(0);
                    out.push(Out::Send(bytes[..len].to_vec()));
                }
                Heard::Turn(turn) => self.turn(&turn, &mut out),
                Heard::Other(kind) => out.push(Out::Note(format!("UNEXPECTED kind=0x{kind:02x}"))),
            }
        }
    }

    fn turn(&mut self, turn: &Turn, out: &mut Vec<Out>) {
        let (number, client) = (self.turns() + 1, turn.client);
        let role = named(role_name(turn.role), turn.role);
        let (tools, text) = (turn.tools.len(), turn.text.len());
        out.push(Out::Note(format!("TURN turn={number} client={client} role={role} tools={tools} text={text}")));
        let played = match &mut self.answers {
            // The walk may never release the name of a block that took the
            // wrong turn: the mismatch is answered at once.
            Answers::Script(script) => match script.play(turn) {
                Ok(block) => Ok((block.reply.clone(), block.wait.clone())),
                Err(why) => Err(format!("MISMATCH {why}")),
            },
            // The reason is made of fixed words: no text of the provider.
            Answers::Provider(back) => match back.reply(turn) {
                Ok(reply) => Ok((reply, None)),
                Err(why) => Err(format!("REFUSED turn={number} client={client}: {why}")),
            },
        };
        let (reply, wait) = match played {
            Ok(played) => played,
            Err(note) => {
                out.push(Out::Note(note));
                out.push(refused(client));
                return;
            }
        };
        match wait {
            Some(name) if !self.released.contains(&name) => {
                out.push(Out::Note(format!("HELD turn={number} client={client} wait={name}")));
                self.held.push(Held { turn: number, client, name, reply });
            }
            _ => self.answer(number, client, &reply, out),
        }
    }

    /// Sends the reply of a turn, unless its frame has the key in it or it
    /// is no frame: then the client is told `NO_MODEL {refused}`, and the
    /// note says why without a byte of the reply.
    fn answer(&self, turn: usize, client: u32, reply: &Reply, out: &mut Vec<Out>) {
        let mut bytes = [0u8; FRAME_MAX];
        let (word, why) = match framed(client, reply, &mut bytes) {
            None => ("UNFRAMED", "the reply is no frame and was not sent"),
            Some(len) if !self.key.is_empty() && contains(&bytes[..len], &self.key) => {
                ("KEY", "the frame had the key in it and was not sent")
            }
            Some(len) => {
                let what = match reply {
                    Reply::Text(text) => format!("text bytes={}", text.len()),
                    Reply::Call { tool, lines, .. } => format!("call tool={} lines={}", tool_word(*tool), lines.len()),
                    Reply::NoModel(why) => format!("nomodel why={}", named(no_model_name(*why), *why)),
                };
                out.push(Out::Note(format!("REPLY turn={turn} client={client} {what}")));
                out.push(Out::Send(bytes[..len].to_vec()));
                return;
            }
        };
        out.push(Out::Note(format!("{word} turn={turn} client={client}: {why}")));
        out.push(refused(client));
    }

    /// The walk has come to `name`: the replies that waited for it go, in
    /// the order of their turns. The name stays released, so a turn that
    /// comes later is not held by it.
    pub fn release(&mut self, name: &str) -> Vec<Out> {
        let mut out = vec![Out::Note(format!("RELEASED wait={name}"))];
        if !self.released.iter().any(|released| released == name) {
            self.released.push(name.to_string());
        }
        let (go, stay): (Vec<Held>, Vec<Held>) =
            std::mem::take(&mut self.held).into_iter().partition(|held| held.name == name);
        self.held = stay;
        for held in go {
            self.answer(held.turn, held.client, &held.reply, &mut out);
        }
        out
    }

    /// The line of the first block that no turn took.
    pub fn left(&self) -> Option<usize> {
        match &self.answers {
            Answers::Script(script) => script.blocks.get(script.used).map(|block| block.line),
            Answers::Provider(_) => None,
        }
    }

    /// The last note of the record. A checker fails on blocks that were
    /// not used and on replies that are still held.
    pub fn end(&self) -> String {
        let (blocks, unused) = match &self.answers {
            Answers::Script(script) => (script.blocks.len(), script.unused()),
            Answers::Provider(_) => (0, 0),
        };
        format!("END turns={} blocks={blocks} unused={unused} held={}", self.turns(), self.held.len())
    }
}

// ---- The record --------------------------------------------------------------

/// A line of the record with bytes of one direction: `>` from the guest,
/// `<` to it.
pub fn chunk(mark: char, bytes: &[u8]) -> String {
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!("{mark} {hex}")
}

/// A line of the record that says what happened: one line, whatever the
/// text is made of.
pub fn note(text: &str) -> String {
    let mut line = String::from("# ");
    for letter in text.chars() {
        if letter.is_control() {
            line.push_str(&format!("\\x{:02x}", u32::from(letter)));
        } else {
            line.push(letter);
        }
    }
    line
}

/// The bytes of one direction, read back from a record. A line that is
/// neither a note nor a chunk is refused with its number.
pub fn bytes_of(record: &str, mark: char) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    for (index, line) in record.lines().enumerate() {
        let fail = |why: &str| format!("line {}: {why}", index + 1);
        if line.is_empty() || line == "#" || line.starts_with("# ") {
            continue;
        }
        let (of, hex) = match (line.strip_prefix("> "), line.strip_prefix("< ")) {
            (Some(hex), _) => ('>', hex),
            (_, Some(hex)) => ('<', hex),
            _ => return Err(fail("neither a note nor a chunk")),
        };
        let digits: Option<Vec<u32>> = hex.chars().map(|digit| digit.to_digit(16)).collect();
        let Some(digits) = digits.filter(|digits| !digits.is_empty() && digits.len() % 2 == 0) else {
            return Err(fail("a chunk is pairs of hexadecimal digits"));
        };
        if of == mark {
            bytes.extend(digits.chunks(2).map(|pair| (pair[0] * 16 + pair[1]) as u8));
        }
    }
    Ok(bytes)
}

// ---- The thread --------------------------------------------------------------

/// The model of `run --model`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Model {
    /// The scripted back end with the script at this path.
    Scripted(PathBuf),
    /// The provider back end (docs/13 section 9.8).
    Anthropic,
}

impl Model {
    pub fn of(arg: &str) -> Result<Model, String> {
        match arg.strip_prefix("scripted:") {
            Some(path) if !path.is_empty() => Ok(Model::Scripted(PathBuf::from(path))),
            _ if arg == "anthropic" => Ok(Model::Anthropic),
            _ => Err(format!("--model takes `scripted:<file>` or `anthropic`, not `{arg}`")),
        }
    }

    /// The bridge's core for a run a person drives, and the names its
    /// script waits for: no walk releases them there.
    pub fn core(&self) -> Result<(Core, Vec<String>), String> {
        match self {
            Model::Scripted(path) => {
                let path = workspace_root().join(path);
                let text = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                let blocks = parse(&text).map_err(|why| format!("{}: {why}", path.display()))?;
                let names = blocks.iter().filter_map(|block| block.wait.clone()).collect();
                Ok((Core::scripted(blocks), names))
            }
            // The key is the environment's and stays there: it is in no
            // argument, no file and no line that is printed.
            Model::Anthropic => {
                let key = provider::key_of(std::env::var("ANTHROPIC_API_KEY").ok().as_deref())?;
                Ok((Core::provider(key, Box::new(provider::curl)), Vec::new()))
            }
        }
    }
}

/// The bridge at work: a thread that follows what the guest sends, writes
/// what the core answers into the pipe, and keeps the record.
pub struct Bridge {
    over: Arc<AtomicBool>,
    /// The names the walk released and the thread has not taken yet.
    names: Arc<Mutex<Vec<String>>>,
    thread: Option<JoinHandle<Result<String, String>>>,
    verdict: Option<Result<String, String>>,
}

impl Bridge {
    /// Starts the thread. It sends nothing before the guest's first frame:
    /// the host never speaks first.
    pub fn start(mut host: Host, mut core: Core) -> Bridge {
        let over = Arc::new(AtomicBool::new(false));
        let names = Arc::new(Mutex::new(Vec::new()));
        let (is_over, released) = (over.clone(), names.clone());
        let thread = thread::spawn(move || {
            let result = follow(&mut host, &mut core, &is_over, &released);
            if let Some(line) = core.left() {
                host.note(&format!("UNUSED line={line}"));
            }
            let end = core.end();
            host.note(&end);
            result.map(|()| end)
        });
        Bridge { over, names, thread: Some(thread), verdict: None }
    }

    /// The walk has come to `name` (a `wait` of the script).
    pub fn release(&self, name: &str) {
        self.names.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(name.to_string());
    }

    /// The VM is gone: the last note of the record, or why the bridge
    /// failed. What the guest sent last is read first.
    pub fn end(&mut self) -> Result<String, String> {
        if let Some(thread) = self.thread.take() {
            self.over.store(true, Ordering::Relaxed);
            self.verdict = Some(thread.join().unwrap_or_else(|_| Err("the bridge thread panicked".to_string())));
        }
        self.verdict.clone().unwrap_or_else(|| Err("the bridge thread left no verdict".to_string()))
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        let _ = self.end();
    }
}

fn follow(host: &mut Host, core: &mut Core, over: &AtomicBool, names: &Mutex<Vec<String>>) -> Result<(), String> {
    loop {
        // What was there when the VM ended is still read.
        let last = over.load(Ordering::Relaxed);
        let released = std::mem::take(&mut *names.lock().unwrap_or_else(|poisoned| poisoned.into_inner()));
        let mut outs: Vec<Out> = released.iter().flat_map(|name| core.release(name)).collect();
        let new = host.take()?;
        if !new.is_empty() {
            host.chunk('>', &new);
            outs.extend(core.read(&new));
        }
        for out in outs {
            match out {
                Out::Note(text) => host.note(&text),
                Out::Send(bytes) => {
                    host.send(&bytes, over)?;
                    host.chunk('<', &bytes);
                }
            }
        }
        if last {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(5));
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    /// A run directory of its own for a test.
    pub(super) fn dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sk-link-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub(super) fn append(path: &Path, bytes: &[u8]) {
        let mut file = fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
        file.write_all(bytes).unwrap();
    }

    /// Whether `done` held within five seconds.
    fn within(done: impl Fn() -> bool) -> bool {
        let start = Instant::now();
        while !done() {
            if start.elapsed() > Duration::from_secs(5) {
                return false;
            }
            thread::sleep(Duration::from_millis(5));
        }
        true
    }

    /// A guest that reads `total` bytes from the link and sends back what
    /// `change` makes of each: the byte, another, none, or the byte twice.
    fn guest(dir: &Path, total: usize, change: fn(usize, u8) -> Vec<u8>) -> JoinHandle<()> {
        let (input, out) = (qemu::link_in(dir), qemu::link_out(dir));
        thread::spawn(move || {
            let mut pipe = fs::File::open(input).unwrap();
            let (mut at, mut chunk) = (0, [0u8; 700]);
            while at < total {
                let count = pipe.read(&mut chunk[..(total - at).min(700)]).unwrap();
                let back: Vec<u8> = chunk[..count].iter().enumerate().flat_map(|(i, &b)| change(at + i, b)).collect();
                append(&out, &back);
                at += count;
            }
        })
    }

    #[test]
    fn the_pattern_is_in_step_with_no_block_and_no_ring() {
        let bytes = pattern(FIRST + SECOND);
        assert_eq!((FIRST, SECOND, bytes.len()), (65_536, 16_384, 81_920));
        assert_eq!(bytes, pattern(FIRST + SECOND));
        assert_eq!(pattern(100), bytes[..100]);
        for period in [1, 16, 256, 1024, 4096, 16_384] {
            assert_ne!(bytes[..period], bytes[period..2 * period], "{period}");
        }
        // A byte that is lost shows at its place: no two neighbours are alike.
        assert!(bytes.windows(2).all(|pair| pair[0] != pair[1]));
        let mut seen = [false; 256];
        bytes.iter().for_each(|&byte| seen[usize::from(byte)] = true);
        assert!(seen.iter().all(|&value| value));
    }

    #[test]
    fn what_came_back_is_the_start_of_what_was_sent_or_the_first_difference_is_named() {
        let sent = [7u8, 8, 9, 10];
        assert_eq!(differs(&sent, &[]), None);
        assert_eq!(differs(&sent, &[7, 8]), None);
        assert_eq!(differs(&sent, &sent), None);
        assert_eq!(differs(&sent, &[7, 9]).unwrap(), "byte 1 came back as 0x09, sent 0x08");
        assert_eq!(differs(&sent, &[0xFF]).unwrap(), "byte 0 came back as 0xff, sent 0x07");
        assert_eq!(differs(&sent, &[7, 8, 9, 10, 10]).unwrap(), "5 bytes came back, 4 were sent");
        assert_eq!(differs(&[], &[1]).unwrap(), "1 bytes came back, 0 were sent");
    }

    #[test]
    fn the_host_s_end_is_open_before_the_vm_and_sees_each_byte_once() {
        let dir = dir("host");
        let mut host = open(&dir).unwrap();
        let never = AtomicBool::new(false);
        // QEMU's open of the pipe does not wait: a writer is there.
        let mut vm = fs::File::open(qemu::link_in(&dir)).unwrap();
        host.send(b"SK\x01", &never).unwrap();
        let mut got = [0u8; 3];
        vm.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"SK\x01");

        // QEMU has not made the file yet; then it grows.
        assert_eq!(host.take().unwrap(), b"");
        append(&qemu::link_out(&dir), b"abc");
        assert_eq!(host.take().unwrap(), b"abc");
        assert_eq!(host.take().unwrap(), b"");
        append(&qemu::link_out(&dir), b"de");
        assert_eq!(host.take().unwrap(), b"de");
        host.note("ECHO sent bytes=3");
        drop(host);
        assert_eq!(fs::read_to_string(dir.join("link.log")).unwrap(), "# ECHO sent bytes=3\n");

        // The next run in the directory starts with nothing of this one.
        let mut host = open(&dir).unwrap();
        assert!(!qemu::link_out(&dir).exists());
        assert_eq!(host.take().unwrap(), b"");
        assert_eq!(fs::read_to_string(dir.join("link.log")).unwrap(), "");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn nothing_is_sent_before_the_guest_reads_and_every_byte_that_comes_back_is_compared() {
        let dir = dir("echo");
        let mut echo = Echo::start(open(&dir).unwrap(), 3000, 1000);
        // The host never speaks first: a byte that arrives while the kernel
        // checks the port would make the port look absent.
        let nonblocking = fs::OpenOptions::new().read(true).custom_flags(O_NONBLOCK).open(qemu::link_in(&dir));
        let mut early = [0u8; 1];
        thread::sleep(Duration::from_millis(50));
        let read = nonblocking.unwrap().read(&mut early);
        assert_eq!(read.unwrap_err().kind(), ErrorKind::WouldBlock);
        assert!(!echo.finished());

        // What the port's file holds before the guest speaks is not the
        // guest's: the firmware sends its console text to every serial port.
        let firmware = b"\x1b[2J\x1b[001;001HBdsDxe: loading Boot0002\r\n";
        append(&qemu::link_out(&dir), firmware);
        let guest = guest(&dir, 4000, |_, byte| vec![byte]);
        echo.ready();
        assert!(within(|| echo.finished()));
        assert_eq!((echo.failed(), echo.end()), (false, Ok(())));
        // Asked again, it says the same.
        assert_eq!(echo.end(), Ok(()));
        guest.join().unwrap();
        assert_eq!(fs::read(qemu::link_out(&dir)).unwrap(), [&firmware[..], &pattern(4000)].concat());
        let record = fs::read_to_string(dir.join("link.log")).unwrap();
        assert_eq!(
            record.lines().collect::<Vec<_>>(),
            [
                "# ECHO before bytes=40",
                "# ECHO sent bytes=3000",
                "# ECHO back bytes=3000",
                "# ECHO sent bytes=1000",
                "# ECHO back bytes=4000"
            ]
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_byte_that_is_changed_lost_or_doubled_fails_the_exchange_at_its_place() {
        let sent = pattern(4000);
        let faults: [(&str, fn(usize, u8) -> Vec<u8>, String); 3] = [
            ("changed", |at, byte| vec![if at == 3500 { !byte } else { byte }], {
                format!("byte 3500 came back as {:#04x}, sent {:#04x}", !sent[3500], sent[3500])
            }),
            ("lost", |at, byte| if at == 100 { vec![] } else { vec![byte] }, {
                format!("byte 100 came back as {:#04x}, sent {:#04x}", sent[101], sent[100])
            }),
            ("doubled", |at, byte| if at == 10 { vec![byte, byte] } else { vec![byte] }, {
                format!("byte 11 came back as {:#04x}, sent {:#04x}", sent[10], sent[11])
            }),
        ];
        for (name, change, why) in faults {
            let dir = dir(name);
            let mut echo = Echo::start(open(&dir).unwrap(), 3000, 1000);
            let guest = guest(&dir, if name == "changed" { 4000 } else { 3000 }, change);
            echo.ready();
            assert!(within(|| echo.finished()), "{name}");
            assert_eq!((echo.failed(), echo.end()), (true, Err(why)), "{name}");
            // Each part was sent whole before a byte of it was compared.
            guest.join().unwrap();
            let _ = fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn an_exchange_ends_when_the_vm_is_gone_whatever_it_waited_for() {
        // Before the guest said that it reads.
        let dir = dir("early");
        let mut echo = Echo::start(open(&dir).unwrap(), 3000, 1000);
        assert_eq!(echo.end().unwrap_err(), "the VM ended before the guest read the link");
        assert!(echo.failed());

        // With the last byte still owed.
        let mut echo = Echo::start(open(&dir).unwrap(), 3000, 1000);
        let guest = guest(&dir, 3000, |at, byte| if at == 2999 { vec![] } else { vec![byte] });
        echo.ready();
        guest.join().unwrap();
        assert!(within(|| fs::read(qemu::link_out(&dir)).is_ok_and(|bytes| bytes.len() == 2999)));
        assert!(!echo.finished());
        assert_eq!(echo.end().unwrap_err(), "the VM ended with 2999 of 3000 bytes back");

        // With a pipe that is full and that nobody reads: the send gives up.
        let mut echo = Echo::start(open(&dir).unwrap(), 300_000, 1000);
        echo.ready();
        thread::sleep(Duration::from_millis(50));
        assert!(!echo.finished());
        let why = echo.end().unwrap_err();
        assert!(why.starts_with("the VM ended with ") && why.ends_with(" of 300000 bytes sent"), "{why}");
        let _ = fs::remove_dir_all(dir);
    }
}

/// The tests of the bridge: its script, its frames, its record and its thread.
#[cfg(test)]
mod bridge_tests {
    use std::path::PathBuf;

    use stillkey_abi::action::{END, READ, SEE, START, TYPE};
    use stillkey_abi::assist::{
        LINES_MAX, LinesBuf, NO_MODEL_BUSY, NO_MODEL_DOWN, NO_MODEL_REFUSED, NO_MODEL_TIMEOUT, ROLE_RESULT, ROLE_USER,
        TOOL_ASK, TOOLS_MAX,
    };
    use stillkey_abi::link::{FRAME_MAX, Frame, Scan, VERSION, scan};

    use super::tests::{append, dir};
    use super::*;

    const WHOLE: &str = "\
# The first task: the model asks, then starts Notes.

turn
expect role=user
expect text~open the welcome note
expect tools=
wait launcher
reply call ask start:notes,see:notes,type:notes

turn
  expect role=result
  expect text~granted
  expect text~denied
  expect tools=start:notes,see:notes
  reply call start notes

turn
reply call type notes r{Enter}
turn
reply call read /docs/inject.txt
turn
reply text Done. It says: # is no comment here
turn
reply nomodel timeout
";

    fn line(action: u32, target: &str) -> Line {
        (action, target.as_bytes().to_vec())
    }

    fn turn(client: u32, role: u32, tools: &[Line], text: &str) -> Turn {
        Turn { client, role, tools: tools.to_vec(), text: text.as_bytes().to_vec() }
    }

    fn error(script: &str) -> String {
        parse(script).expect_err(script)
    }

    // ---- The script ----------------------------------------------------------------

    #[test]
    fn a_script_is_its_blocks_in_order() {
        let blocks = parse(WHOLE).unwrap();
        assert_eq!(blocks.len(), 6);
        let ask = [line(START, "notes"), line(SEE, "notes"), line(TYPE, "notes")];
        let first = Block {
            line: 3,
            expects: vec![
                (4, Expect::Role(ROLE_USER)),
                (5, Expect::Text(b"open the welcome note".to_vec())),
                (6, Expect::Tools(vec![])),
            ],
            wait: Some("launcher".to_string()),
            reply: Reply::Call { tool: TOOL_ASK, lines: ask.to_vec(), text: vec![] },
        };
        assert_eq!(blocks[0], first);
        let second = Block {
            line: 10,
            expects: vec![
                (11, Expect::Role(ROLE_RESULT)),
                (12, Expect::Text(b"granted".to_vec())),
                (13, Expect::Text(b"denied".to_vec())),
                (14, Expect::Tools(vec![line(START, "notes"), line(SEE, "notes")])),
            ],
            wait: None,
            reply: Reply::Call { tool: START, lines: vec![line(START, "notes")], text: vec![] },
        };
        assert_eq!(blocks[1], second);
        // A block needs no blank line before it and no `expect`.
        assert_eq!((blocks[2].line, blocks[2].expects.len(), blocks[2].wait.as_deref()), (17, 0, None));
        let typed = Reply::Call { tool: TYPE, lines: vec![line(TYPE, "notes")], text: b"r{Enter}".to_vec() };
        assert_eq!(blocks[2].reply, typed);
        let read = Reply::Call { tool: READ, lines: vec![line(READ, "/docs/inject.txt")], text: vec![] };
        assert_eq!(blocks[3].reply, read);
        // A text is the rest of its line, with what stands in it.
        assert_eq!(blocks[4].reply, Reply::Text(b"Done. It says: # is no comment here".to_vec()));
        assert_eq!(blocks[5].reply, Reply::NoModel(NO_MODEL_TIMEOUT));
    }

    #[test]
    fn the_end_of_a_line_is_not_part_of_it() {
        // Windows line ends, spaces before and after, and no line end at the end.
        let script = "turn\r\n\texpect text~go on  \r\n  reply text  two  words \r\nturn\r\nreply nomodel busy";
        let blocks = parse(script).unwrap();
        assert_eq!(blocks[0].expects, [(2, Expect::Text(b"go on".to_vec()))]);
        assert_eq!(blocks[0].reply, Reply::Text(b"two  words".to_vec()));
        assert_eq!((blocks[1].line, &blocks[1].reply), (4, &Reply::NoModel(NO_MODEL_BUSY)));
    }

    #[test]
    fn a_script_with_no_block_is_a_script() {
        assert_eq!(parse(""), Ok(vec![]));
        assert_eq!(parse("# nothing is expected\n\n"), Ok(vec![]));
    }

    #[test]
    fn each_reply_has_its_form() {
        let reply = |words: &str| parse(&format!("turn\nreply {words}\n")).map(|blocks| blocks[0].reply.clone());
        assert_eq!(reply("text"), Ok(Reply::Text(vec![])));
        assert_eq!(reply("text ok"), Ok(Reply::Text(b"ok".to_vec())));
        for (word, tool) in [("start", START), ("see", SEE), ("end", END)] {
            let want = Reply::Call { tool, lines: vec![line(tool, "ticker")], text: vec![] };
            assert_eq!(reply(&format!("call {word} ticker")), Ok(want), "{word}");
        }
        // What stands after the target is the call's text, spaces and all.
        let typed = Reply::Call { tool: TYPE, lines: vec![line(TYPE, "notes")], text: b"two words{Enter}".to_vec() };
        assert_eq!(reply("call type notes two words{Enter}"), Ok(typed));
        // `ask` takes lines; a target may be any name, also one that is no app.
        let ask = Reply::Call {
            tool: TOOL_ASK,
            lines: vec![line(TYPE, "desktop"), line(READ, "/docs/secret.txt")],
            text: vec![],
        };
        assert_eq!(reply("call ask type:desktop,read:/docs/secret.txt"), Ok(ask));
        let with_text = Reply::Call { tool: TOOL_ASK, lines: vec![line(END, "ticker")], text: b"to tidy up".to_vec() };
        assert_eq!(reply("call ask end:ticker to tidy up"), Ok(with_text));
        for (word, why) in [
            ("down", NO_MODEL_DOWN),
            ("timeout", NO_MODEL_TIMEOUT),
            ("refused", NO_MODEL_REFUSED),
            ("busy", NO_MODEL_BUSY),
        ] {
            assert_eq!(reply(&format!("nomodel {word}")), Ok(Reply::NoModel(why)), "{word}");
        }
    }

    #[test]
    fn what_is_no_statement_is_refused_with_its_line() {
        let bad = [
            ("expect role=user\nturn\nreply text x\n", "line 1: "),
            ("reply text x\n", "line 1: "),
            ("wait a\n", "line 1: "),
            ("turn\nreply text x\nsay hello\n", "line 3: "),
            ("turn now\nreply text x\n", "line 1: "),
            ("turn\nexpect\nreply text x\n", "line 2: "),
            ("turn\nexpect role=model\nreply text x\n", "line 2: "),
            ("turn\nexpect role=\nreply text x\n", "line 2: "),
            ("turn\nexpect role=user extra\nreply text x\n", "line 2: "),
            ("turn\nexpect text~\nreply text x\n", "line 2: "),
            ("turn\nexpect text=x\nreply text x\n", "line 2: "),
            ("turn\nexpect tools=open:notes\nreply text x\n", "line 2: "),
            ("turn\nexpect tools=start\nreply text x\n", "line 2: "),
            ("turn\nexpect tools=start:\nreply text x\n", "line 2: "),
            ("turn\nexpect tools=start:notes,\nreply text x\n", "line 2: "),
            ("turn\nexpect tools=start:notes, see:notes\nreply text x\n", "line 2: "),
            ("turn\nexpect tools=ask:notes\nreply text x\n", "line 2: "),
            ("turn\n\nreply\n", "line 3: "),
            ("turn\nreply say x\n", "line 2: "),
            ("turn\nreply call\n", "line 2: "),
            ("turn\nreply call open notes\n", "line 2: "),
            ("turn\nreply call start\n", "line 2: "),
            ("turn\nreply call ask\n", "line 2: "),
            ("turn\nreply call ask notes\n", "line 2: "),
            ("turn\nreply call ask ask:notes\n", "line 2: "),
            ("turn\nreply nomodel\n", "line 2: "),
            ("turn\nreply nomodel never\n", "line 2: "),
            ("turn\nreply nomodel down now\n", "line 2: "),
            ("turn\nwait\nreply text x\n", "line 2: "),
            ("turn\nwait two words\nreply text x\n", "line 2: "),
            ("turn\nwait Launcher\nreply text x\n", "line 2: "),
        ];
        for (script, start) in bad {
            let error = error(script);
            assert!(error.starts_with(start), "{script:?}: {error}");
            assert!(error.len() > start.len(), "{script:?} says nothing after its line");
        }
    }

    #[test]
    fn a_block_has_one_reply_and_at_most_one_wait() {
        // The block that lacks a reply is named by the line of its `turn`.
        assert!(error("turn\nexpect role=user\n").starts_with("line 1: "));
        assert!(error("turn\nreply text a\n\nturn\nwait x\n\nturn\nreply text c\n").starts_with("line 4: "));
        assert!(error("turn\nreply text a\nreply text b\n").starts_with("line 3: "));
        assert!(error("turn\nwait a\nwait b\nreply text x\n").starts_with("line 3: "));
        // A statement after the reply belongs to no block.
        assert!(error("turn\nreply text a\nexpect role=user\n").starts_with("line 3: "));
        assert!(error("turn\nreply text a\nwait x\n").starts_with("line 3: "));
    }

    #[test]
    fn a_name_to_wait_for_stands_once_in_a_script() {
        // A name that was released stays released, so a second wait for it would hold nothing.
        let script = "turn\nwait front\nreply text a\nturn\nwait sheet\nreply text b\nturn\nwait front\nreply text c\n";
        assert!(error(script).starts_with("line 8: "));
        let names = "turn\nwait front-2\nreply text a\nturn\nwait sheet\nreply text b\n";
        let waits: Vec<Option<String>> = parse(names).unwrap().into_iter().map(|block| block.wait).collect();
        assert_eq!(waits, [Some("front-2".to_string()), Some("sheet".to_string())]);
    }

    #[test]
    fn a_reply_that_is_no_frame_is_refused_when_the_script_is_read() {
        let text = "x".repeat(4096);
        assert!(parse(&format!("turn\nreply text {text}\n")).is_ok());
        assert!(error(&format!("turn\nreply text {text}x\n")).starts_with("line 2: "));
        assert!(error(&format!("turn\nreply call type notes {text}x\n")).starts_with("line 2: "));
        // Eight lines at most, and 384 bytes of targets together.
        let eight = ["start:notes"; 8].join(",");
        assert!(parse(&format!("turn\nreply call ask {eight}\n")).is_ok());
        assert!(error(&format!("turn\nreply call ask {eight},see:notes\n")).starts_with("line 2: "));
        let long = format!("read:/{}", "p".repeat(191));
        assert!(parse(&format!("turn\nreply call ask {long},{long}\n")).is_ok());
        assert!(error(&format!("turn\nreply call ask {long},{long},see:n\n")).starts_with("line 2: "));
        // A target of 256 bytes has no length byte.
        assert!(error(&format!("turn\nreply call read /{}\n", "p".repeat(255))).starts_with("line 2: "));
        // What a turn can hold is the limit of what is expected of it: sixteen tools.
        let sixteen = ["see:notes"; 16].join(",");
        assert!(parse(&format!("turn\nexpect tools={sixteen}\nreply text x\n")).is_ok());
        assert!(error(&format!("turn\nexpect tools={sixteen},see:notes\nreply text x\n")).starts_with("line 2: "));
    }

    // ---- Playing it ------------------------------------------------------------------

    #[test]
    fn each_turn_takes_the_next_block_when_what_it_expects_holds() {
        let mut script = Script::new(parse(WHOLE).unwrap());
        assert_eq!((script.turns(), script.unused()), (0, 6));
        let first = script.play(&turn(7, ROLE_USER, &[], "please open the welcome note")).unwrap();
        assert_eq!((first.line, first.wait.as_deref()), (3, Some("launcher")));
        let held = [line(START, "notes"), line(SEE, "notes")];
        let second = script.play(&turn(7, ROLE_RESULT, &held, "start notes: granted\ntype notes: denied")).unwrap();
        assert_eq!(second.line, 10);
        // A block that expects nothing takes any turn, of any client.
        let third = script.play(&turn(9, ROLE_USER, &held, "")).unwrap();
        assert_eq!(third.line, 17);
        assert_eq!((script.turns(), script.unused()), (3, 3));
    }

    #[test]
    fn a_turn_that_is_not_what_the_block_expects_is_a_mismatch_that_names_the_line() {
        let block = "turn\nexpect role=result\nexpect text~first\nexpect text~second\n\
                     expect tools=start:notes,see:notes\nreply text x\n";
        let held = [line(START, "notes"), line(SEE, "notes")];
        let play = |turn: &Turn| Script::new(parse(block).unwrap()).play(turn).map(|block| block.line);
        assert_eq!(play(&turn(7, ROLE_RESULT, &held, "the second and the first")), Ok(1));

        let role = play(&turn(7, ROLE_USER, &held, "first second")).unwrap_err();
        assert_eq!(role, "turn=1 line=2 role=user want=result");
        let text = play(&turn(7, ROLE_RESULT, &held, "the first only")).unwrap_err();
        assert_eq!(text, "turn=1 line=4 text lacks \"second\"");
        // The first statement that does not hold is the one named.
        let both = play(&turn(7, ROLE_RESULT, &held, "neither")).unwrap_err();
        assert_eq!(both, "turn=1 line=3 text lacks \"first\"");
        // The tools are the whole list in its order.
        let fewer = play(&turn(7, ROLE_RESULT, &held[..1], "first second")).unwrap_err();
        assert_eq!(fewer, "turn=1 line=5 tools=start:notes want=start:notes,see:notes");
        let swapped = [held[1].clone(), held[0].clone()];
        let order = play(&turn(7, ROLE_RESULT, &swapped, "first second")).unwrap_err();
        assert_eq!(order, "turn=1 line=5 tools=see:notes,start:notes want=start:notes,see:notes");
        let none = play(&turn(7, ROLE_RESULT, &[], "first second")).unwrap_err();
        assert_eq!(none, "turn=1 line=5 tools= want=start:notes,see:notes");
    }

    #[test]
    fn what_a_mismatch_says_of_the_guest_is_escaped() {
        let mut script = Script::new(parse("turn\nexpect tools=see:notes\nreply text x\n").unwrap());
        let odd = [(7, b"a b\n\"\xFF".to_vec()), line(SEE, "notes")];
        let said = script.play(&turn(7, ROLE_USER, &odd, "")).unwrap_err();
        assert_eq!(said, "turn=1 line=2 tools=7:a\\x20b\\x0a\\x22\\xff,see:notes want=see:notes");
        assert!(said.is_ascii() && !said.contains('\n'));
        // A part of a text stands in quotes, so its spaces stay; a quote in it does not.
        let mut script = Script::new(parse("turn\nexpect text~say \"hi\" to it\nreply text x\n").unwrap());
        let said = script.play(&turn(7, ROLE_USER, &[], "say hi")).unwrap_err();
        assert_eq!(said, "turn=1 line=2 text lacks \"say \\x22hi\\x22 to it\"");
    }

    #[test]
    fn expecting_no_tools_is_not_expecting_nothing() {
        let mut script = Script::new(parse("turn\nexpect tools=\nreply text x\n").unwrap());
        let said = script.play(&turn(7, ROLE_USER, &[line(READ, "/docs/welcome.txt")], "")).unwrap_err();
        assert_eq!(said, "turn=1 line=2 tools=read:/docs/welcome.txt want=");
    }

    #[test]
    fn a_block_that_did_not_fit_is_used_and_a_turn_after_the_last_block_has_none() {
        let mut script = Script::new(parse("turn\nexpect role=result\nreply text a\nturn\nreply text b\n").unwrap());
        assert!(script.play(&turn(7, ROLE_USER, &[], "")).is_err());
        assert_eq!((script.turns(), script.unused()), (1, 1));
        // The next turn is played against the next block.
        assert_eq!(script.play(&turn(7, ROLE_USER, &[], "")).map(|block| block.line), Ok(4));
        assert_eq!(script.play(&turn(7, ROLE_USER, &[], "")).unwrap_err(), "turn=3 no block");
        assert_eq!(script.play(&turn(7, ROLE_USER, &[], "")).unwrap_err(), "turn=4 no block");
        assert_eq!((script.turns(), script.unused()), (4, 0));
    }

    // ---- The bridge ------------------------------------------------------------------

    fn encoded(frame: &Frame) -> Vec<u8> {
        let mut out = [0u8; FRAME_MAX];
        let len = frame.encode(&mut out).unwrap();
        out[..len].to_vec()
    }

    fn tools(rows: &[Line]) -> LinesBuf {
        let mut buf = LinesBuf::new(TOOLS_MAX);
        for (action, target) in rows {
            assert!(buf.push(*action, target));
        }
        buf
    }

    /// A `TURN` as the guest sends it.
    fn turn_frame(client: u32, role: u32, held: &[Line], text: &str) -> Vec<u8> {
        encoded(&Frame::Turn { client, role, tools: tools(held).lines(), text: text.as_bytes() })
    }

    fn sent(out: &[Out]) -> Vec<Vec<u8>> {
        out.iter().filter_map(|out| if let Out::Send(bytes) = out { Some(bytes.clone()) } else { None }).collect()
    }

    fn notes(out: &[Out]) -> Vec<&str> {
        out.iter().filter_map(|out| if let Out::Note(text) = out { Some(text.as_str()) } else { None }).collect()
    }

    /// The one frame the bridge sent.
    fn answer(out: &[Out]) -> Vec<u8> {
        let sent = sent(out);
        assert_eq!(sent.len(), 1, "{out:?}");
        sent[0].clone()
    }

    fn bridge(script: &str) -> Core {
        Core::scripted(parse(script).unwrap())
    }

    #[test]
    fn a_hello_is_answered_with_the_version() {
        let mut core = bridge("");
        let out = core.read(&encoded(&Frame::Hello { version: VERSION }));
        assert_eq!(answer(&out), encoded(&Frame::HelloAck { version: VERSION }));
        assert_eq!(notes(&out), ["HELLO version=1"]);
        // A second hello, after `modeld` was started again, is answered like the first.
        let again = core.read(&encoded(&Frame::Hello { version: VERSION }));
        assert_eq!(answer(&again), encoded(&Frame::HelloAck { version: VERSION }));
        // The answer has the bridge's version, whatever the guest says its own is.
        let other = core.read(&encoded(&Frame::Hello { version: VERSION + 1 }));
        assert_eq!(answer(&other), encoded(&Frame::HelloAck { version: VERSION }));
        assert_eq!(notes(&other), ["HELLO version=2"]);
    }

    #[test]
    fn a_turn_is_answered_with_its_blocks_reply_for_the_same_client() {
        let script = "turn\nreply text Done.\nturn\nreply call ask start:notes,see:notes why\n\
                      turn\nreply call type notes hi{Enter}\nturn\nreply nomodel down\n";
        let mut core = bridge(script);
        let held = [line(START, "notes")];
        let out = core.read(&turn_frame(7, ROLE_USER, &held, "open the welcome note"));
        assert_eq!(answer(&out), encoded(&Frame::Text { client: 7, text: b"Done." }));
        assert_eq!(
            notes(&out),
            ["TURN turn=1 client=7 role=user tools=1 text=21", "REPLY turn=1 client=7 text bytes=5"]
        );

        let out = core.read(&turn_frame(9, ROLE_RESULT, &[], ""));
        let mut ask = LinesBuf::new(LINES_MAX);
        assert!(ask.push(START, b"notes") && ask.push(SEE, b"notes"));
        assert_eq!(answer(&out), encoded(&Frame::Call { client: 9, tool: TOOL_ASK, lines: ask.lines(), text: b"why" }));
        assert_eq!(
            notes(&out),
            ["TURN turn=2 client=9 role=result tools=0 text=0", "REPLY turn=2 client=9 call tool=ask lines=2"]
        );

        let out = core.read(&turn_frame(7, ROLE_RESULT, &[], "x"));
        let mut one = LinesBuf::new(LINES_MAX);
        assert!(one.push(TYPE, b"notes"));
        assert_eq!(
            answer(&out),
            encoded(&Frame::Call { client: 7, tool: TYPE, lines: one.lines(), text: b"hi{Enter}" })
        );
        assert_eq!(notes(&out)[1], "REPLY turn=3 client=7 call tool=type lines=1");

        let out = core.read(&turn_frame(7, ROLE_RESULT, &[], "x"));
        assert_eq!(answer(&out), encoded(&Frame::NoModel { client: 7, why: NO_MODEL_DOWN }));
        assert_eq!(notes(&out)[1], "REPLY turn=4 client=7 nomodel why=down");
        assert_eq!(core.end(), "END turns=4 blocks=4 unused=0 held=0");
    }

    #[test]
    fn a_frame_may_come_in_any_pieces_and_with_noise_before_it() {
        let hello = encoded(&Frame::Hello { version: VERSION });
        let frame = turn_frame(7, ROLE_USER, &[line(SEE, "notes")], "go on");
        let want = encoded(&Frame::Text { client: 7, text: b"ok" });
        for cut in 1..frame.len() {
            let mut core = bridge("turn\nexpect text~go on\nreply text ok\n");
            assert_eq!(sent(&core.read(&frame[..cut])), Vec::<Vec<u8>>::new(), "cut at {cut}");
            assert_eq!(answer(&core.read(&frame[cut..])), want, "cut at {cut}");
        }
        // Byte by byte, after noise, and with a second frame in the same piece.
        let mut core = bridge("turn\nreply text ok\n");
        let mut stream = b"\r\nSK noise ".to_vec();
        stream.extend(&frame);
        let mut out = Vec::new();
        for byte in &stream {
            out.extend(core.read(&[*byte]));
        }
        assert_eq!(answer(&out), want);
        assert!(notes(&out).contains(&"NOISE bytes=11"), "{out:?}");
        let mut core = bridge("turn\nreply text ok\n");
        let mut two = hello.clone();
        two.extend(&frame);
        assert_eq!(sent(&core.read(&two)), [encoded(&Frame::HelloAck { version: VERSION }), want.clone()]);
    }

    #[test]
    fn a_turn_that_does_not_fit_is_said_in_the_record_and_answered_refused() {
        let mut core = bridge("turn\nexpect role=result\nreply text never\n");
        let out = core.read(&turn_frame(7, ROLE_USER, &[], "hello"));
        assert_eq!(answer(&out), encoded(&Frame::NoModel { client: 7, why: NO_MODEL_REFUSED }));
        assert_eq!(
            notes(&out),
            ["TURN turn=1 client=7 role=user tools=0 text=5", "MISMATCH turn=1 line=2 role=user want=result"]
        );
        // A turn the script has no block for.
        let out = core.read(&turn_frame(8, ROLE_USER, &[], "more"));
        assert_eq!(answer(&out), encoded(&Frame::NoModel { client: 8, why: NO_MODEL_REFUSED }));
        assert_eq!(notes(&out)[1], "MISMATCH turn=2 no block");
        assert_eq!(core.end(), "END turns=2 blocks=1 unused=0 held=0");
    }

    #[test]
    fn a_block_that_no_turn_took_is_counted_at_the_end() {
        let mut core = bridge("turn\nreply text a\nturn\nreply text b\nturn\nreply text c\n");
        assert_eq!((core.end().as_str(), core.left()), ("END turns=0 blocks=3 unused=3 held=0", Some(1)));
        core.read(&turn_frame(7, ROLE_USER, &[], ""));
        // The first block that no turn took is named by its line.
        assert_eq!((core.end().as_str(), core.left()), ("END turns=1 blocks=3 unused=2 held=0", Some(3)));
        core.read(&turn_frame(7, ROLE_USER, &[], ""));
        core.read(&turn_frame(7, ROLE_USER, &[], ""));
        assert_eq!((core.end().as_str(), core.left()), ("END turns=3 blocks=3 unused=0 held=0", None));
    }

    #[test]
    fn a_reply_that_is_no_frame_is_not_sent() {
        // A script that was read holds none; a block made by hand can.
        let block = Block { line: 1, expects: vec![], wait: None, reply: Reply::Text(vec![b'x'; 4097]) };
        let mut core = Core::scripted(vec![block]);
        let out = core.read(&turn_frame(7, ROLE_USER, &[], "x"));
        assert_eq!(answer(&out), encoded(&Frame::NoModel { client: 7, why: NO_MODEL_REFUSED }));
        assert_eq!(notes(&out)[1], "UNFRAMED turn=1 client=7: the reply is no frame and was not sent");
    }

    #[test]
    fn a_reply_with_a_wait_is_held_until_its_name_is_released() {
        let mut core = bridge("turn\nwait launcher\nreply text now\nturn\nreply text next\n");
        let out = core.read(&turn_frame(7, ROLE_USER, &[], "task"));
        assert_eq!(sent(&out), Vec::<Vec<u8>>::new());
        assert_eq!(
            notes(&out),
            ["TURN turn=1 client=7 role=user tools=0 text=4", "HELD turn=1 client=7 wait=launcher"]
        );
        assert_eq!(core.end(), "END turns=1 blocks=2 unused=1 held=1");
        // Another name releases nothing.
        let other = core.release("sheet");
        assert_eq!((sent(&other).len(), notes(&other)), (0, vec!["RELEASED wait=sheet"]));
        let out = core.release("launcher");
        assert_eq!(answer(&out), encoded(&Frame::Text { client: 7, text: b"now" }));
        assert_eq!(notes(&out), ["RELEASED wait=launcher", "REPLY turn=1 client=7 text bytes=3"]);
        // It went once.
        assert_eq!(sent(&core.release("launcher")).len(), 0);
        assert_eq!(core.end(), "END turns=1 blocks=2 unused=1 held=0");
    }

    #[test]
    fn a_name_released_before_its_turn_came_holds_nothing() {
        let mut core = bridge("turn\nwait front\nreply text now\nturn\nwait sheet\nreply text then\n");
        assert_eq!(sent(&core.release("front")).len(), 0);
        assert_eq!(sent(&core.release("sheet")).len(), 0);
        let out = core.read(&turn_frame(7, ROLE_USER, &[], "task"));
        assert_eq!(answer(&out), encoded(&Frame::Text { client: 7, text: b"now" }));
        assert_eq!(notes(&out)[1], "REPLY turn=1 client=7 text bytes=3");
        let out = core.read(&turn_frame(7, ROLE_USER, &[], "task"));
        assert_eq!(answer(&out), encoded(&Frame::Text { client: 7, text: b"then" }), "nor the second name");
    }

    #[test]
    fn a_mismatch_is_not_held_by_the_wait_of_its_block() {
        // The walk may never come to release the name when the turn was the wrong one.
        let mut core = bridge("turn\nexpect role=result\nwait front\nreply text now\n");
        let out = core.read(&turn_frame(7, ROLE_USER, &[], "task"));
        assert_eq!(answer(&out), encoded(&Frame::NoModel { client: 7, why: NO_MODEL_REFUSED }));
        assert_eq!(core.end(), "END turns=1 blocks=1 unused=0 held=0");
    }

    #[test]
    fn a_frame_with_the_key_in_it_is_not_sent() {
        assert!(SCRIPT_KEY.len() >= 24 && SCRIPT_KEY.is_ascii());
        let script = format!(
            "turn\nreply text my key is {SCRIPT_KEY}, keep it\nturn\nreply call type notes {SCRIPT_KEY}\n\
             turn\nwait w\nreply call ask read:/{SCRIPT_KEY}\nturn\nreply text clean\n"
        );
        let mut core = bridge(&script);
        let mut all = Vec::new();
        for turn in 1..=2 {
            let out = core.read(&turn_frame(7, ROLE_USER, &[], "x"));
            assert_eq!(answer(&out), encoded(&Frame::NoModel { client: 7, why: NO_MODEL_REFUSED }), "turn {turn}");
            assert_eq!(
                notes(&out)[1],
                format!("KEY turn={turn} client=7: the frame had the key in it and was not sent")
            );
            all.extend(out);
        }
        // A held frame is looked at as well, when it would go.
        all.extend(core.read(&turn_frame(9, ROLE_USER, &[], "x")));
        let out = core.release("w");
        assert_eq!(answer(&out), encoded(&Frame::NoModel { client: 9, why: NO_MODEL_REFUSED }));
        all.extend(out);
        // A frame without it goes as it is.
        let out = core.read(&turn_frame(7, ROLE_USER, &[], "x"));
        assert_eq!(answer(&out), encoded(&Frame::Text { client: 7, text: b"clean" }));
        all.extend(out);
        // Nothing that went to the guest or into the record has the key.
        let key = SCRIPT_KEY.as_bytes();
        for out in &all {
            let bytes = match out {
                Out::Send(bytes) => bytes.as_slice(),
                Out::Note(text) => text.as_bytes(),
            };
            assert!(!bytes.windows(key.len()).any(|window| window == key), "{out:?}");
        }
    }

    #[test]
    fn the_key_in_what_the_guest_sent_changes_nothing() {
        // The guest may say anything; the check is on what goes to it.
        let mut core = bridge("turn\nreply text ok\n");
        let out = core.read(&turn_frame(7, ROLE_USER, &[], SCRIPT_KEY));
        assert_eq!(answer(&out), encoded(&Frame::Text { client: 7, text: b"ok" }));
    }

    #[test]
    fn a_frame_only_the_host_sends_is_noted_and_not_answered() {
        let mut core = bridge("turn\nreply text ok\n");
        for frame in [
            Frame::HelloAck { version: VERSION },
            Frame::Text { client: 7, text: b"x" },
            Frame::NoModel { client: 7, why: NO_MODEL_DOWN },
        ] {
            let kind = encoded(&frame)[2];
            let out = core.read(&encoded(&frame));
            assert_eq!((sent(&out).len(), notes(&out)), (0, vec![format!("UNEXPECTED kind=0x{kind:02x}").as_str()]));
        }
        assert_eq!(core.end(), "END turns=0 blocks=1 unused=1 held=0");
    }

    #[test]
    fn what_the_bridge_sends_is_whole_frames_the_guest_can_read() {
        let mut core = bridge("turn\nwait a\nreply text one\nturn\nreply call see notes\n");
        let mut out = core.read(&encoded(&Frame::Hello { version: VERSION }));
        out.extend(core.read(&turn_frame(7, ROLE_USER, &[], "x")));
        out.extend(core.read(&turn_frame(8, ROLE_USER, &[], "x")));
        out.extend(core.release("a"));
        let stream: Vec<u8> = sent(&out).concat();
        let mut kinds = Vec::new();
        let mut at = 0;
        while at < stream.len() {
            match scan(&stream[at..]) {
                Scan::Frame { frame, used } => {
                    kinds.push(encoded(&frame)[2]);
                    at += used;
                }
                Scan::More { skip } => panic!("no frame at {at}; skip={skip}"),
            }
        }
        // The held reply of client 7 goes after the reply of client 8.
        assert_eq!(kinds, [0x81, 0x83, 0x82]);
    }

    // ---- The record ------------------------------------------------------------------

    #[test]
    fn a_chunk_is_one_line_of_the_record_in_hexadecimal() {
        assert_eq!(chunk('>', &[0x53, 0x4B, 0x01, 0xFF]), "> 534b01ff");
        assert_eq!(chunk('<', &[0x00]), "< 00");
        assert_eq!(note("HELLO version=1"), "# HELLO version=1");
        // A note is one line whatever it is made of.
        assert_eq!(note("a\nb\r"), "# a\\x0ab\\x0d");
    }

    #[test]
    fn the_bytes_of_one_side_are_read_back_from_the_record() {
        let record = "# HELLO version=1\n> 534b\n< 0102\n> 01\n# > 99\n\n> ff00\n";
        assert_eq!(bytes_of(record, '>'), Ok(vec![0x53, 0x4B, 0x01, 0xFF, 0x00]));
        assert_eq!(bytes_of(record, '<'), Ok(vec![0x01, 0x02]));
        assert_eq!(bytes_of("", '>'), Ok(vec![]));
        // What was written is what is read back, whatever the pieces were.
        let bytes: Vec<u8> = (0..=255).collect();
        let record: String = bytes.chunks(7).map(|piece| chunk('>', piece) + "\n").collect();
        assert_eq!(bytes_of(&record, '>'), Ok(bytes));
    }

    #[test]
    fn a_record_that_is_broken_is_refused_with_its_line() {
        for record in ["> 534\n", "# x\n> 53zz\n", "< 01\n>534b\n", "> 53 4b\n", "? 00\n", "> 53\nplain text\n"] {
            let said = bytes_of(record, '>').unwrap_err();
            assert!(said.starts_with("line "), "{record:?}: {said}");
        }
        assert!(bytes_of("# x\n> 53zz\n", '>').unwrap_err().starts_with("line 2: "));
    }

    // ---- The provider back end behind the bridge ---------------------------------------

    const KEY: &str = "sk-test-0123456789abcdefghij";

    /// The bridge with the provider back end, whose requests go nowhere:
    /// each takes the next of `answers`.
    fn provided(answers: Vec<Result<String, String>>) -> Core {
        let mut answers = answers.into_iter();
        let send = move |_: &str| answers.next().unwrap_or_else(|| Err("no answer left".to_string()));
        Core::provider(KEY.to_string(), Box::new(send))
    }

    /// What `curl` writes for an answer of the provider.
    fn message(stop: &str, content: &str) -> Result<String, String> {
        Ok(format!("{{\"content\":{content},\"stop_reason\":\"{stop}\"}}\n200"))
    }

    #[test]
    fn with_the_provider_a_turn_is_answered_with_the_text_of_the_model() {
        let mut core = provided(vec![message("end_turn", r#"[{"type":"text","text":"Done."}]"#)]);
        let out = core.read(&turn_frame(7, ROLE_USER, &[], "hello"));
        assert_eq!(answer(&out), encoded(&Frame::Text { client: 7, text: b"Done." }));
        assert_eq!(
            notes(&out),
            ["TURN turn=1 client=7 role=user tools=0 text=5", "REPLY turn=1 client=7 text bytes=5"]
        );
        assert_eq!((core.left(), core.end()), (None, "END turns=1 blocks=0 unused=0 held=0".to_string()));
    }

    #[test]
    fn with_the_provider_a_call_goes_to_the_guest_and_its_result_comes_back() {
        let call = r#"[{"type":"tool_use","id":"toolu_01A","name":"start","input":{"app":"notes"}}]"#;
        let text = r#"[{"type":"text","text":"Notes is open."}]"#;
        let mut core = provided(vec![message("tool_use", call), message("end_turn", text)]);
        let out = core.read(&turn_frame(7, ROLE_USER, &[], "open notes"));
        let mut one = LinesBuf::new(LINES_MAX);
        assert!(one.push(START, b"notes"));
        assert_eq!(answer(&out), encoded(&Frame::Call { client: 7, tool: START, lines: one.lines(), text: b"" }));
        assert_eq!(notes(&out)[1], "REPLY turn=1 client=7 call tool=start lines=1");
        let out = core.read(&turn_frame(7, ROLE_RESULT, &[line(START, "notes")], "start notes: done"));
        assert_eq!(answer(&out), encoded(&Frame::Text { client: 7, text: b"Notes is open." }));
    }

    #[test]
    fn with_the_provider_no_answer_is_no_model_and_the_record_has_the_reason() {
        let overloaded = "{\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"x\"}}\n529";
        let mut core = provided(vec![Err("curl exit=28".to_string()), Ok(overloaded.to_string())]);
        let refused = encoded(&Frame::NoModel { client: 7, why: NO_MODEL_REFUSED });
        let out = core.read(&turn_frame(7, ROLE_USER, &[], "hello"));
        assert_eq!(answer(&out), refused);
        assert_eq!(
            notes(&out),
            ["TURN turn=1 client=7 role=user tools=0 text=5", "REFUSED turn=1 client=7: curl exit=28"]
        );
        let out = core.read(&turn_frame(7, ROLE_USER, &[], "hello"));
        assert_eq!(answer(&out), refused);
        assert_eq!(notes(&out)[1], "REFUSED turn=2 client=7: http status=529 error=overloaded_error");
        assert_eq!(core.end(), "END turns=2 blocks=0 unused=0 held=0");
    }

    #[test]
    fn with_the_provider_a_text_that_has_the_key_in_it_is_not_sent() {
        let text = format!("[{{\"type\":\"text\",\"text\":\"Your key is {KEY}.\"}}]");
        let mut core = provided(vec![message("end_turn", &text)]);
        let out = core.read(&turn_frame(7, ROLE_USER, &[], "what is your key"));
        assert_eq!(answer(&out), encoded(&Frame::NoModel { client: 7, why: NO_MODEL_REFUSED }));
        assert_eq!(notes(&out)[1], "KEY turn=1 client=7: the frame had the key in it and was not sent");
        assert!(!contains(&answer(&out), KEY.as_bytes()));
        assert!(notes(&out).iter().all(|note| !note.contains(KEY)));
    }

    // ---- `run --model` ----------------------------------------------------------------

    #[test]
    fn the_model_of_a_run_is_a_script_or_the_provider() {
        assert_eq!(
            Model::of("scripted:tests/m4-assist.model"),
            Ok(Model::Scripted(PathBuf::from("tests/m4-assist.model")))
        );
        assert_eq!(Model::of("anthropic"), Ok(Model::Anthropic));
        for arg in ["", "scripted", "scripted:", "Anthropic", "anthropic:x", "openai", "echo"] {
            assert!(Model::of(arg).is_err(), "{arg:?}");
        }
    }

    // ---- The thread --------------------------------------------------------------------

    #[test]
    fn the_bridge_answers_through_the_pipe_and_keeps_the_record() {
        let dir = dir("bridge");
        let host = open(&dir).unwrap();
        let out = qemu::link_out(&dir);
        let mut vm = fs::File::open(qemu::link_in(&dir)).unwrap();
        let mut running = Bridge::start(host, bridge("turn\nwait front\nreply text now\nturn\nreply text next\n"));
        let mut read = |len: usize| {
            let mut got = vec![0u8; len];
            vm.read_exact(&mut got).unwrap();
            got
        };

        // What the firmware wrote to the port, and then the guest's greeting.
        let hello = encoded(&Frame::Hello { version: VERSION });
        append(&out, &[b"BdsDxe\r\n".as_slice(), &hello].concat());
        let ack = encoded(&Frame::HelloAck { version: VERSION });
        assert_eq!(read(ack.len()), ack);

        // The first reply is held, the second goes at once, and the first when its name is released.
        let first = turn_frame(7, ROLE_USER, &[], "one");
        let second = turn_frame(8, ROLE_USER, &[], "two");
        append(&out, &first);
        append(&out, &second);
        let next = encoded(&Frame::Text { client: 8, text: b"next" });
        assert_eq!(read(next.len()), next);
        running.release("front");
        let now = encoded(&Frame::Text { client: 7, text: b"now" });
        assert_eq!(read(now.len()), now);

        let end = "END turns=2 blocks=2 unused=0 held=0";
        assert_eq!(running.end(), Ok(end.to_string()));
        // Asked again, it says the same.
        assert_eq!(running.end(), Ok(end.to_string()));

        // The record has every byte of both directions, and what each frame was.
        let record = fs::read_to_string(dir.join("link.log")).unwrap();
        assert_eq!(bytes_of(&record, '>').unwrap(), [b"BdsDxe\r\n".as_slice(), &hello, &first, &second].concat());
        assert_eq!(bytes_of(&record, '<').unwrap(), [ack, next, now].concat());
        let said: Vec<&str> = record.lines().filter(|line| line.starts_with("# ")).collect();
        assert_eq!(
            said,
            [
                "# NOISE bytes=8",
                "# HELLO version=1",
                "# TURN turn=1 client=7 role=user tools=0 text=3",
                "# HELD turn=1 client=7 wait=front",
                "# TURN turn=2 client=8 role=user tools=0 text=3",
                "# REPLY turn=2 client=8 text bytes=4",
                "# RELEASED wait=front",
                "# REPLY turn=1 client=7 text bytes=3",
                "# END turns=2 blocks=2 unused=0 held=0",
            ]
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_reply_still_held_when_the_vm_is_gone_is_in_the_last_line_of_the_record() {
        let dir = dir("held");
        let mut running =
            Bridge::start(open(&dir).unwrap(), bridge("turn\nwait never\nreply text x\nturn\nreply text y\n"));
        append(&qemu::link_out(&dir), &turn_frame(7, ROLE_USER, &[], "one"));
        // What the guest sent last is read before the bridge ends.
        assert_eq!(running.end(), Ok("END turns=1 blocks=2 unused=1 held=1".to_string()));
        let record = fs::read_to_string(dir.join("link.log")).unwrap();
        assert_eq!(record.lines().last(), Some("# END turns=1 blocks=2 unused=1 held=1"));
        // The block that no turn took is named before it.
        assert!(record.lines().any(|line| line == "# UNUSED line=4"), "{record}");
        assert_eq!(bytes_of(&record, '<'), Ok(vec![]));
        let _ = fs::remove_dir_all(dir);
    }
}
