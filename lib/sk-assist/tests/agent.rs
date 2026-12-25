//! The assistant's turn loop (docs/13 section 9.5) as a state machine: what it
//! sends, prints and shows for each thing that comes to it. Everything it does
//! to the world goes through `Host`, which the program implements with the
//! calls of the kernel and these tests with a list.
//!
//! The API these tests ask for, in `sk_assist::agent`:
//!
//!   CALLS_MAX = 16, SAID_MAX = 96
//!   enum Control { Start, Outline, End, Key { key, mods, state } }
//!   trait Host {
//!       fn line(&mut self, text: &str);                         a line of the log, after `ASSISTANT `
//!       fn row(&mut self, kind: Kind, text: &[u8]);             a row of the conversation
//!       fn turn(&mut self, role, tools: Lines, text) -> bool;   `ModelTurn`; false: the channel is closed
//!       fn request(&mut self, lines: Lines) -> Status;          `RequestList`
//!       fn control(&mut self, handle, message: Control) -> Status;   a message through a grant
//!       fn read(&mut self, handle, buf: &mut [u8]) -> Result<usize, Status>;   `file_read` through a grant
//!       fn close(&mut self, handle);                            a handle the assistant forgets
//!   }
//!   Agent::new() (const), .start(host, model_channel: bool)
//!   .model_state(host, up), .model_closed(host), .no_model(host, why)
//!   .enter(host, text) -> bool          the person's line; false: it was not taken
//!   .reply(host, tool, lines, text)     `ModelReply`
//!   .reply_list(host, statuses, handles), .refused(host, status)
//!   .control_reply(host, handle, result), .outline(host, handle, text), .lost(host, handle)
//!   .given(host, lines, handles)
//!   .can_type(), .waits_on() -> Option<u32>, .tools() -> Lines

use sk_assist::agent::{Agent, CALLS_MAX, Control, Host, LINE_MAX, SAID_MAX, TARGET_SHOWN};
use sk_assist::talk::Kind;
use stillkey_abi::Status;
use stillkey_abi::action::{self, END, READ, SEE, START, TYPE};
use stillkey_abi::assist::{
    CONTROL_DONE, CONTROL_DROPPED, CONTROL_NOT_ALLOWED, CONTROL_NOT_RUNNING, LINES_MAX, Lines, LinesBuf, NO_MODEL_BUSY,
    NO_MODEL_DOWN, NO_MODEL_REFUSED, NO_MODEL_TIMEOUT, ROLE_RESULT, ROLE_USER, TEXT_MAX, TOOL_ASK, TOOL_TEXT,
};
use stillkey_abi::keys::{CTRL, ENTER, RIGHT, SHIFT, STATE_DOWN, STATE_UP};

const OK: u32 = Status::Ok as u32;
const DENIED: u32 = Status::AccessDenied as u32;

/// One thing the agent did to the world.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Did {
    Line(String),
    Row(Kind, String),
    /// Role, the tools held and the text.
    Turn(u32, String, Vec<u8>),
    Request(String),
    Control(u32, Control),
    Read(u32),
    Close(u32),
}

#[derive(Default)]
struct Fake {
    did: Vec<Did>,
    /// Handles whose use says `REVOKED`.
    revoked: Vec<u32>,
    /// What `file_read` gives for a handle.
    files: Vec<(u32, Result<Vec<u8>, Status>)>,
    /// The model channel is closed.
    no_modeld: bool,
    /// The request channel is closed.
    no_permd: bool,
}

impl Fake {
    fn take(&mut self) -> Vec<Did> {
        std::mem::take(&mut self.did)
    }
}

fn listed(lines: Lines<'_>) -> String {
    let words: Vec<String> = lines
        .iter()
        .map(|line| {
            let action = action::name(line.action).map_or(line.action.to_string(), str::to_string);
            format!("{action}:{}", String::from_utf8_lossy(line.target))
        })
        .collect();
    words.join(",")
}

impl Host for Fake {
    fn line(&mut self, text: &str) {
        self.did.push(Did::Line(text.to_string()));
    }

    fn row(&mut self, kind: Kind, text: &[u8]) {
        self.did.push(Did::Row(kind, String::from_utf8_lossy(text).into_owned()));
    }

    fn turn(&mut self, role: u32, tools: Lines<'_>, text: &[u8]) -> bool {
        self.did.push(Did::Turn(role, listed(tools), text.to_vec()));
        !self.no_modeld
    }

    fn request(&mut self, lines: Lines<'_>) -> Status {
        self.did.push(Did::Request(listed(lines)));
        if self.no_permd { Status::PeerClosed } else { Status::Ok }
    }

    fn control(&mut self, handle: u32, message: Control) -> Status {
        self.did.push(Did::Control(handle, message));
        if self.revoked.contains(&handle) { Status::Revoked } else { Status::Ok }
    }

    fn read(&mut self, handle: u32, buf: &mut [u8]) -> Result<usize, Status> {
        self.did.push(Did::Read(handle));
        if self.revoked.contains(&handle) {
            return Err(Status::Revoked);
        }
        match self.files.iter().find(|(of, _)| *of == handle) {
            Some((_, Ok(bytes))) => {
                let len = bytes.len().min(buf.len());
                buf[..len].copy_from_slice(&bytes[..len]);
                Ok(len)
            }
            Some((_, Err(status))) => Err(*status),
            None => Err(Status::NotFound),
        }
    }

    fn close(&mut self, handle: u32) {
        self.did.push(Did::Close(handle));
    }
}

fn line(text: &str) -> Did {
    Did::Line(text.to_string())
}

fn row(kind: Kind, text: &str) -> Did {
    Did::Row(kind, text.to_string())
}

fn key(handle: u32, key: u32, mods: u32, state: u32) -> Did {
    Did::Control(handle, Control::Key { key, mods, state })
}

/// The turn that carries a result, and the line that says it went.
fn result(tools: &str, text: &[u8]) -> Vec<Did> {
    let count = if tools.is_empty() { 0 } else { tools.split(',').count() };
    vec![
        Did::Turn(ROLE_RESULT, tools.to_string(), text.to_vec()),
        Did::Line(format!("turn role=result chars={} tools={count}", text.len())),
    ]
}

fn lines(rows: &[(u32, &str)]) -> LinesBuf {
    let mut buf = LinesBuf::new(LINES_MAX);
    for (action, target) in rows {
        assert!(buf.push(*action, target.as_bytes()), "{action} {target}");
    }
    buf
}

/// An assistant whose model is up.
fn up() -> (Box<Agent>, Fake) {
    let mut agent = Box::new(Agent::new());
    let mut host = Fake::default();
    agent.start(&mut host, true);
    agent.model_state(&mut host, true);
    host.take();
    (agent, host)
}

/// One that holds these grants: action, target and handle.
fn holding(grants: &[(u32, &str, u32)]) -> (Box<Agent>, Fake) {
    let (mut agent, mut host) = up();
    for (action, target, handle) in grants {
        agent.given(&mut host, lines(&[(*action, *target)]).lines(), &[*handle]);
    }
    assert!(host.take().is_empty(), "what is given is not said");
    (agent, host)
}

/// One that holds them and has sent the person's text: the model's answer is due.
fn thinking(grants: &[(u32, &str, u32)]) -> (Box<Agent>, Fake) {
    let (mut agent, mut host) = holding(grants);
    assert!(agent.enter(&mut host, b"do it"));
    host.take();
    (agent, host)
}

/// The model's reply is this call; what the agent did then.
fn call(agent: &mut Agent, host: &mut Fake, tool: u32, rows: &[(u32, &str)], text: &str) -> Vec<Did> {
    agent.reply(host, tool, lines(rows).lines(), text.as_bytes());
    host.take()
}

const NOTES: [(u32, &str, u32); 3] = [(START, "notes", 11), (SEE, "notes", 12), (TYPE, "notes", 13)];
const HELD: &str = "start:notes,see:notes,type:notes";

fn lines_of(did: &[Did]) -> Vec<&str> {
    did.iter().filter_map(|did| if let Did::Line(text) = did { Some(text.as_str()) } else { None }).collect()
}

// ---- Whether there is a model ------------------------------------------------------

#[test]
fn the_numbers() {
    assert_eq!((CALLS_MAX, SAID_MAX), (16, 96));
    // One write is 256 bytes, and a line begins `ASSISTANT `.
    assert_eq!((LINE_MAX, TARGET_SHOWN), (256 - "ASSISTANT ".len(), 48));
}

#[test]
fn without_a_model_channel_there_is_no_model_and_the_line_takes_nothing() {
    let mut agent = Box::new(Agent::new());
    let mut host = Fake::default();
    agent.start(&mut host, false);
    assert_eq!(host.take(), [line("model state=none"), row(Kind::Note, "No model is connected")]);
    assert!(!agent.can_type());
    assert!(!agent.enter(&mut host, b"hello"));
    assert!(host.take().is_empty(), "no turn and no request, ever");
}

#[test]
fn with_a_channel_the_state_is_said_when_modeld_says_it() {
    let mut agent = Box::new(Agent::new());
    let mut host = Fake::default();
    agent.start(&mut host, true);
    assert!(host.take().is_empty());
    // Until then nothing can be sent.
    assert!(!agent.can_type() && !agent.enter(&mut host, b"hello"));
    agent.model_state(&mut host, true);
    assert_eq!(host.take(), [line("model state=up")]);
    assert!(agent.can_type());
    // Said again, it is not printed again.
    agent.model_state(&mut host, true);
    assert!(host.take().is_empty());
}

#[test]
fn a_model_that_is_down_is_no_model() {
    let mut agent = Box::new(Agent::new());
    let mut host = Fake::default();
    agent.start(&mut host, true);
    agent.model_state(&mut host, false);
    assert_eq!(host.take(), [line("model state=none"), row(Kind::Note, "No model is connected")]);
    assert!(!agent.can_type() && !agent.enter(&mut host, b"hello"));
    agent.model_state(&mut host, false);
    assert!(host.take().is_empty());
}

#[test]
fn a_model_that_went_and_came_back_is_said_both_times() {
    let (mut agent, mut host) = up();
    agent.model_state(&mut host, false);
    assert_eq!(host.take(), [line("model state=none"), row(Kind::Note, "No model is connected")]);
    agent.model_state(&mut host, true);
    assert_eq!(host.take(), [line("model state=up"), row(Kind::Note, "The model is connected again")]);
    assert!(agent.can_type());
    // `modeld` ended: the channel is found closed; `init` sends a new one, and the new `modeld` says its state.
    agent.model_closed(&mut host);
    assert_eq!(host.take(), [line("model state=none"), row(Kind::Note, "No model is connected")]);
    agent.model_closed(&mut host);
    assert!(host.take().is_empty());
    agent.model_state(&mut host, true);
    assert_eq!(host.take(), [line("model state=up"), row(Kind::Note, "The model is connected again")]);
}

#[test]
fn a_channel_that_comes_later_brings_the_model() {
    let mut agent = Box::new(Agent::new());
    let mut host = Fake::default();
    agent.start(&mut host, false);
    host.take();
    agent.model_state(&mut host, true);
    assert_eq!(host.take(), [line("model state=up"), row(Kind::Note, "The model is connected again")]);
    assert!(agent.enter(&mut host, b"hello"));
}

// ---- A turn ------------------------------------------------------------------------

#[test]
fn enter_on_a_line_with_text_sends_it_with_the_tools_held() {
    let (mut agent, mut host) = holding(&NOTES);
    assert!(agent.enter(&mut host, b"open the welcome note"));
    let want = [
        row(Kind::You, "open the welcome note"),
        Did::Turn(ROLE_USER, HELD.to_string(), b"open the welcome note".to_vec()),
        line("turn role=user chars=21 tools=3"),
    ];
    assert_eq!(host.take(), want);
    assert!(!agent.can_type(), "an answer is due");
    assert_eq!(agent.waits_on(), None);
}

#[test]
fn a_line_is_not_taken_when_it_is_empty_too_long_or_an_answer_is_due() {
    let (mut agent, mut host) = up();
    assert!(!agent.enter(&mut host, b""));
    assert!(!agent.enter(&mut host, &[b'x'; TEXT_MAX + 1]));
    assert!(host.take().is_empty());
    assert!(agent.enter(&mut host, &[b'x'; TEXT_MAX]));
    host.take();
    assert!(!agent.enter(&mut host, b"and another thing"));
    assert!(host.take().is_empty());
}

#[test]
fn the_models_text_becomes_a_row_and_the_line_takes_text_again() {
    let (mut agent, mut host) = thinking(&[]);
    agent.reply(&mut host, TOOL_TEXT, lines(&[]).lines(), b"Done.");
    assert_eq!(host.take(), [row(Kind::Model, "Done."), line("said chars=5 text=\"Done.\"")]);
    assert!(agent.can_type());
    assert!(agent.enter(&mut host, b"thanks"));
}

#[test]
fn the_line_of_a_text_has_its_first_ninety_six_bytes_escaped() {
    let (mut agent, mut host) = thinking(&[]);
    agent.reply(&mut host, TOOL_TEXT, lines(&[]).lines(), b"He said \"hi\"\nand\\left \xC3\xA9");
    let did = host.take();
    assert_eq!(did[1], line("said chars=24 text=\"He said \\x22hi\\x22\\x0aand\\x5cleft \\xc3\\xa9\""));
    // The row has the text as it came.
    assert_eq!(
        did[0],
        Did::Row(Kind::Model, String::from_utf8_lossy(b"He said \"hi\"\nand\\left \xC3\xA9").into_owned())
    );

    let (mut agent, mut host) = thinking(&[]);
    let mut long = vec![b'a'; SAID_MAX];
    long.extend([b'b'; 104]);
    agent.reply(&mut host, TOOL_TEXT, lines(&[]).lines(), &long);
    assert_eq!(host.take()[1], line(&format!("said chars=200 text=\"{}\"", "a".repeat(96))));
    // An empty text is a row too.
    let (mut agent, mut host) = thinking(&[]);
    agent.reply(&mut host, TOOL_TEXT, lines(&[]).lines(), b"");
    assert_eq!(host.take(), [row(Kind::Model, ""), line("said chars=0 text=\"\"")]);
}

#[test]
fn a_reply_nobody_waits_for_is_dropped() {
    let (mut agent, mut host) = holding(&NOTES);
    agent.reply(&mut host, TOOL_TEXT, lines(&[]).lines(), b"unasked");
    agent.reply(&mut host, START, lines(&[(START, "notes")]).lines(), b"");
    agent.reply(&mut host, TOOL_ASK, lines(&[(END, "notes")]).lines(), b"");
    assert!(host.take().is_empty());
    assert!(agent.can_type());
}

#[test]
fn a_turn_that_cannot_be_sent_means_there_is_no_model() {
    let (mut agent, mut host) = up();
    host.no_modeld = true;
    assert!(agent.enter(&mut host, b"hello"));
    let did = host.take();
    assert_eq!(did[..2], [row(Kind::You, "hello"), Did::Turn(ROLE_USER, String::new(), b"hello".to_vec())]);
    assert_eq!(did[2..], [line("model state=none"), row(Kind::Note, "No model is connected")]);
    assert!(!agent.can_type());
}

// ---- No answer ---------------------------------------------------------------------

#[test]
fn no_answer_is_said_with_its_reason_and_the_line_takes_text_again() {
    for (why, word) in
        [(NO_MODEL_TIMEOUT, "timeout"), (NO_MODEL_REFUSED, "refused"), (NO_MODEL_BUSY, "busy"), (77, "?")]
    {
        let (mut agent, mut host) = thinking(&[]);
        agent.no_model(&mut host, why);
        let want =
            [line(&format!("nomodel why={word}")), row(Kind::Note, &format!("The model gave no answer: {word}"))];
        assert_eq!(host.take(), want);
        assert!(agent.can_type(), "{word}");
    }
}

#[test]
fn no_answer_because_the_link_is_down_is_no_model() {
    let (mut agent, mut host) = thinking(&[]);
    agent.no_model(&mut host, NO_MODEL_DOWN);
    let want = [line("nomodel why=down"), line("model state=none"), row(Kind::Note, "No model is connected")];
    assert_eq!(host.take(), want);
    assert!(!agent.can_type());
    // After a timeout `modeld` says that the link is down: one row more, and the line takes nothing.
    let (mut agent, mut host) = thinking(&[]);
    agent.no_model(&mut host, NO_MODEL_TIMEOUT);
    agent.model_state(&mut host, false);
    assert_eq!(host.take()[2..], [line("model state=none"), row(Kind::Note, "No model is connected")]);
    assert!(!agent.can_type());
}

#[test]
fn no_answer_that_nobody_waits_for_says_nothing_unless_the_link_is_down() {
    let (mut agent, mut host) = up();
    agent.no_model(&mut host, NO_MODEL_BUSY);
    assert!(host.take().is_empty());
    agent.no_model(&mut host, NO_MODEL_DOWN);
    assert_eq!(host.take(), [line("model state=none"), row(Kind::Note, "No model is connected")]);
}

// ---- `ask` -------------------------------------------------------------------------

#[test]
fn ask_sends_the_list_and_reports_each_line() {
    let (mut agent, mut host) = thinking(&[]);
    let asked = [(START, "notes"), (SEE, "notes"), (TYPE, "notes")];
    let did = call(&mut agent, &mut host, TOOL_ASK, &asked, "");
    assert_eq!(
        did,
        [line("call tool=ask lines=3 target=notes"), Did::Request(HELD.to_string()), line("asked lines=3")]
    );
    assert!(!agent.can_type());

    agent.reply_list(&mut host, &[OK, OK, DENIED], &[21, 22]);
    let mut want = vec![
        line("answered i=0 action=start target=notes status=OK"),
        line("answered i=1 action=see target=notes status=OK"),
        line("answered i=2 action=type target=notes status=ACCESS_DENIED"),
        row(Kind::Done, "Asked for 3 things: 2 allowed"),
    ];
    want.extend(result("start:notes,see:notes", b"start notes: granted\nsee notes: granted\ntype notes: denied"));
    assert_eq!(host.take(), want);
    assert_eq!(listed(agent.tools()), "start:notes,see:notes");
    assert!(!agent.can_type(), "the model's next answer is due");
}

#[test]
fn a_line_that_was_neither_granted_nor_denied_was_refused() {
    let (mut agent, mut host) = thinking(&[]);
    call(&mut agent, &mut host, TOOL_ASK, &[(READ, "/docs/a"), (READ, "/docs/b"), (END, "ticker"), (SEE, "x")], "");
    let statuses = [Status::InvalidArgs as u32, Status::NoMemory as u32, 99];
    agent.reply_list(&mut host, &statuses, &[]);
    let mut want = vec![
        line("answered i=0 action=read target=/docs/a status=INVALID_ARGS"),
        line("answered i=1 action=read target=/docs/b status=NO_MEMORY"),
        line("answered i=2 action=end target=ticker status=?"),
        // The reply had no status for the fourth line.
        line("answered i=3 action=see target=x status=NONE"),
        row(Kind::Done, "Asked for 4 things: 0 allowed"),
    ];
    want.extend(result("", b"read /docs/a: refused\nread /docs/b: refused\nend ticker: refused\nsee x: refused"));
    assert_eq!(host.take(), want);
}

#[test]
fn one_thing_is_one_thing() {
    let (mut agent, mut host) = thinking(&[]);
    call(&mut agent, &mut host, TOOL_ASK, &[(END, "ticker")], "to tidy up");
    agent.reply_list(&mut host, &[OK], &[21]);
    assert_eq!(host.take()[1], row(Kind::Done, "Asked for 1 thing: 1 allowed"));
}

#[test]
fn a_handle_goes_to_each_granted_line_in_order_and_what_is_left_over_is_closed() {
    let (mut agent, mut host) = thinking(&[]);
    call(&mut agent, &mut host, TOOL_ASK, &[(START, "notes"), (SEE, "notes"), (TYPE, "notes")], "");
    // Three lines are OK and two handles came; a fourth status has no line.
    agent.reply_list(&mut host, &[OK, DENIED, OK, OK], &[21]);
    let did = host.take();
    assert!(did.contains(&row(Kind::Done, "Asked for 3 things: 1 allowed")), "{did:?}");
    assert!(did.contains(&Did::Turn(
        ROLE_RESULT,
        "start:notes".to_string(),
        b"start notes: granted\nsee notes: denied\ntype notes: refused".to_vec()
    )));

    let (mut agent, mut host) = thinking(&[]);
    call(&mut agent, &mut host, TOOL_ASK, &[(START, "notes"), (SEE, "notes")], "");
    agent.reply_list(&mut host, &[DENIED, OK], &[21, 22, 23]);
    let did = host.take();
    assert_eq!(listed(agent.tools()), "see:notes");
    let closed: Vec<&Did> = did.iter().filter(|did| matches!(did, Did::Close(_))).collect();
    assert_eq!(closed, [&Did::Close(22), &Did::Close(23)]);
}

#[test]
fn a_request_that_is_answered_as_a_whole_refuses_every_line() {
    let (mut agent, mut host) = thinking(&[]);
    call(&mut agent, &mut host, TOOL_ASK, &[(START, "notes"), (SEE, "notes")], "");
    agent.refused(&mut host, Status::InvalidArgs);
    let mut want = vec![
        line("answered i=0 action=start target=notes status=INVALID_ARGS"),
        line("answered i=1 action=see target=notes status=INVALID_ARGS"),
        row(Kind::Done, "Asked for 2 things: 0 allowed"),
    ];
    want.extend(result("", b"start notes: refused\nsee notes: refused"));
    assert_eq!(host.take(), want);
    // One that could not be sent is the same, and nothing was asked.
    let (mut agent, mut host) = thinking(&[]);
    host.no_permd = true;
    let did = call(&mut agent, &mut host, TOOL_ASK, &[(START, "notes")], "");
    let mut want = vec![
        line("call tool=ask lines=1 target=notes"),
        Did::Request("start:notes".to_string()),
        line("answered i=0 action=start target=notes status=PEER_CLOSED"),
        row(Kind::Done, "Asked for 1 thing: 0 allowed"),
    ];
    want.extend(result("", b"start notes: refused"));
    assert_eq!(did, want);
}

#[test]
fn an_answer_to_a_list_nobody_sent_keeps_nothing() {
    let (mut agent, mut host) = holding(&NOTES);
    agent.reply_list(&mut host, &[OK, OK], &[31, 32]);
    assert_eq!(host.take(), [Did::Close(31), Did::Close(32)]);
    agent.refused(&mut host, Status::AccessDenied);
    assert!(host.take().is_empty());
    assert_eq!(listed(agent.tools()), HELD);
}

// ---- A call with its grant ---------------------------------------------------------

#[test]
fn start_goes_through_the_grant_and_reports_what_desktop_answered() {
    let (mut agent, mut host) = thinking(&NOTES);
    let did = call(&mut agent, &mut host, START, &[(START, "notes")], "");
    assert_eq!(did, [line("call tool=start lines=1 target=notes"), Did::Control(11, Control::Start)]);
    assert_eq!(agent.waits_on(), Some(11));
    assert!(!agent.can_type());

    agent.control_reply(&mut host, 11, CONTROL_DONE);
    let mut want = vec![line("did action=start target=notes result=DONE"), row(Kind::Done, "Started Notes")];
    want.extend(result(HELD, b"start notes: done"));
    assert_eq!(host.take(), want);
    assert_eq!(agent.waits_on(), None);
}

#[test]
fn every_answer_of_desktop_has_its_word_and_its_row() {
    let cases = [
        (START, CONTROL_DROPPED, "DROPPED", "Start Notes: dropped", "start notes: dropped"),
        (START, CONTROL_NOT_ALLOWED, "NOT_ALLOWED", "Start Notes: not allowed", "start notes: not_allowed"),
        (START, CONTROL_NOT_RUNNING, "NOT_RUNNING", "Start Notes: not running", "start notes: not_running"),
        (START, 9, "FAILED", "Start Notes: failed", "start notes: failed"),
        (END, CONTROL_DONE, "DONE", "Ended Notes", "end notes: done"),
        (END, CONTROL_NOT_RUNNING, "NOT_RUNNING", "End Notes: not running", "end notes: not_running"),
        (SEE, CONTROL_NOT_RUNNING, "NOT_RUNNING", "See Notes: not running", "see notes: not_running"),
        (SEE, CONTROL_NOT_ALLOWED, "NOT_ALLOWED", "See Notes: not allowed", "see notes: not_allowed"),
        // An outline is the answer that says a `see` was done; `DONE` alone has none.
        (SEE, CONTROL_DONE, "FAILED", "See Notes: failed", "see notes: failed"),
    ];
    let grants = [(START, "notes", 11), (SEE, "notes", 12), (TYPE, "notes", 13), (END, "notes", 14)];
    for (tool, answer, word, shown, text) in cases {
        let (mut agent, mut host) = thinking(&grants);
        let did = call(&mut agent, &mut host, tool, &[(tool, "notes")], "");
        let (handle, message) = match tool {
            START => (11, Control::Start),
            SEE => (12, Control::Outline),
            _ => (14, Control::End),
        };
        assert_eq!(did[1], Did::Control(handle, message), "{text}");
        agent.control_reply(&mut host, handle, answer);
        let action = action::name(tool).unwrap();
        let mut want = vec![line(&format!("did action={action} target=notes result={word}")), row(Kind::Done, shown)];
        want.extend(result("start:notes,see:notes,type:notes,end:notes", text.as_bytes()));
        assert_eq!(host.take(), want, "{text}");
    }
}

#[test]
fn see_reports_the_outline() {
    let outline = b"heading \"Notes\" \"\"\ntext \"/docs/welcome.txt\" \"Welcome to Stillkey.\"\n";
    let (mut agent, mut host) = thinking(&NOTES);
    let did = call(&mut agent, &mut host, SEE, &[(SEE, "notes")], "");
    assert_eq!(did, [line("call tool=see lines=1 target=notes"), Did::Control(12, Control::Outline)]);
    assert_eq!(agent.waits_on(), Some(12));
    agent.outline(&mut host, 12, outline);
    let mut text = b"see notes: done\n".to_vec();
    text.extend(outline);
    let mut want = vec![line("did action=see target=notes result=DONE"), row(Kind::Done, "Read the outline of Notes")];
    want.extend(result(HELD, &text));
    let did = host.take();
    assert_eq!(did, want);
    // No line has a byte of what the window said.
    assert!(lines_of(&did).iter().all(|line| !line.contains("Welcome")));
    // An app that published none has an empty one.
    let (mut agent, mut host) = thinking(&NOTES);
    call(&mut agent, &mut host, SEE, &[(SEE, "notes")], "");
    agent.outline(&mut host, 12, b"");
    assert_eq!(host.take()[2], Did::Turn(ROLE_RESULT, HELD.to_string(), b"see notes: done\n".to_vec()));
}

#[test]
fn a_result_longer_than_a_turn_carries_is_cut_and_says_so() {
    let (mut agent, mut host) = thinking(&NOTES);
    call(&mut agent, &mut host, SEE, &[(SEE, "notes")], "");
    agent.outline(&mut host, 12, &[b'o'; TEXT_MAX]);
    let did = host.take();
    let Did::Turn(_, _, text) = &did[2] else { panic!("{did:?}") };
    assert_eq!(text.len(), TEXT_MAX);
    assert!(text.starts_with(b"see notes: done\nooo") && text.ends_with(b"ooo [cut]"));
    assert_eq!(
        text.iter().filter(|&&byte| byte == b'o').count(),
        TEXT_MAX - 16 - 6 + 2,
        "the two of `notes` and `done`"
    );
    // One that just fits is whole.
    let (mut agent, mut host) = thinking(&NOTES);
    call(&mut agent, &mut host, SEE, &[(SEE, "notes")], "");
    agent.outline(&mut host, 12, &[b'o'; TEXT_MAX - 16]);
    let did = host.take();
    let Did::Turn(_, _, text) = &did[2] else { panic!("{did:?}") };
    assert_eq!(text.len(), TEXT_MAX);
    assert!(text.ends_with(b"oooooo"));
}

#[test]
fn an_answer_of_the_wrong_kind_is_a_failure() {
    let (mut agent, mut host) = thinking(&NOTES);
    call(&mut agent, &mut host, START, &[(START, "notes")], "");
    agent.outline(&mut host, 11, b"heading \"x\" \"\"\n");
    let mut want = vec![line("did action=start target=notes result=FAILED"), row(Kind::Done, "Start Notes: failed")];
    want.extend(result(HELD, b"start notes: failed"));
    assert_eq!(host.take(), want);
}

#[test]
fn an_answer_on_another_handle_or_with_no_call_is_dropped() {
    let (mut agent, mut host) = thinking(&NOTES);
    call(&mut agent, &mut host, START, &[(START, "notes")], "");
    agent.control_reply(&mut host, 12, CONTROL_DONE);
    agent.outline(&mut host, 13, b"x");
    assert!(host.take().is_empty());
    assert_eq!(agent.waits_on(), Some(11));
    agent.control_reply(&mut host, 11, CONTROL_DONE);
    assert!(!host.take().is_empty());
    // The call is over: a second answer is nobody's.
    agent.control_reply(&mut host, 11, CONTROL_DONE);
    assert!(host.take().is_empty());
}

#[test]
fn read_reads_the_file_through_its_grant() {
    let (mut agent, mut host) = thinking(&[(READ, "/docs/welcome.txt", 14)]);
    host.files.push((14, Ok(b"Welcome to Stillkey.\nSecond line.\n".to_vec())));
    let did = call(&mut agent, &mut host, READ, &[(READ, "/docs/welcome.txt")], "");
    let mut want = vec![
        line("call tool=read lines=1 target=/docs/welcome.txt"),
        Did::Read(14),
        line("did action=read target=/docs/welcome.txt result=DONE"),
        row(Kind::Done, "Read /docs/welcome.txt"),
    ];
    want.extend(result(
        "read:/docs/welcome.txt",
        b"read /docs/welcome.txt: done\nWelcome to Stillkey.\nSecond line.\n",
    ));
    assert_eq!(did, want);
    assert!(lines_of(&did).iter().all(|line| !line.contains("Welcome")));
    assert_eq!(agent.waits_on(), None);
}

#[test]
fn a_file_is_read_up_to_4096_bytes_and_its_result_is_cut_like_another() {
    let (mut agent, mut host) = thinking(&[(READ, "/f", 14)]);
    host.files.push((14, Ok(vec![b'f'; 3 * TEXT_MAX])));
    let did = call(&mut agent, &mut host, READ, &[(READ, "/f")], "");
    let Did::Turn(_, _, text) = &did[4] else { panic!("{did:?}") };
    assert_eq!(text.len(), TEXT_MAX);
    assert!(text.starts_with(b"read /f: done\nfff") && text.ends_with(b"fff [cut]"));
}

#[test]
fn a_file_that_cannot_be_read_is_a_failure() {
    let (mut agent, mut host) = thinking(&[(READ, "/docs/gone.txt", 14)]);
    host.files.push((14, Err(Status::NotFound)));
    let did = call(&mut agent, &mut host, READ, &[(READ, "/docs/gone.txt")], "");
    let mut want = vec![
        line("call tool=read lines=1 target=/docs/gone.txt"),
        Did::Read(14),
        line("did action=read target=/docs/gone.txt result=FAILED"),
        row(Kind::Done, "Read /docs/gone.txt: failed"),
    ];
    want.extend(result("read:/docs/gone.txt", b"read /docs/gone.txt: failed"));
    assert_eq!(did, want);
}

// ---- A grant that has ended --------------------------------------------------------

#[test]
fn a_use_that_says_revoked_forgets_the_grant_and_does_not_ask_again() {
    let (mut agent, mut host) = thinking(&NOTES);
    host.revoked.push(11);
    let did = call(&mut agent, &mut host, START, &[(START, "notes")], "");
    let mut want = vec![
        line("call tool=start lines=1 target=notes"),
        Did::Control(11, Control::Start),
        Did::Close(11),
        line("did action=start target=notes result=REVOKED"),
        row(Kind::Done, "Start Notes: revoked"),
    ];
    want.extend(result("see:notes,type:notes", b"start notes: revoked"));
    assert_eq!(did, want);
    assert_eq!(agent.waits_on(), None);
    // The same for a file.
    let (mut agent, mut host) = thinking(&[(READ, "/docs/welcome.txt", 14), (SEE, "notes", 12)]);
    host.revoked.push(14);
    let did = call(&mut agent, &mut host, READ, &[(READ, "/docs/welcome.txt")], "");
    let mut want = vec![
        line("call tool=read lines=1 target=/docs/welcome.txt"),
        Did::Read(14),
        Did::Close(14),
        line("did action=read target=/docs/welcome.txt result=REVOKED"),
        row(Kind::Done, "Read /docs/welcome.txt: revoked"),
    ];
    want.extend(result("see:notes", b"read /docs/welcome.txt: revoked"));
    assert_eq!(did, want);
}

#[test]
fn a_grant_that_ends_while_its_answer_is_due_ends_the_call_as_revoked() {
    // Hands off, or a revoke in the Workbench: the wait through the grant says `REVOKED`.
    let (mut agent, mut host) = thinking(&NOTES);
    call(&mut agent, &mut host, SEE, &[(SEE, "notes")], "");
    agent.lost(&mut host, 12);
    let mut want =
        vec![Did::Close(12), line("did action=see target=notes result=REVOKED"), row(Kind::Done, "See Notes: revoked")];
    want.extend(result("start:notes,type:notes", b"see notes: revoked"));
    assert_eq!(host.take(), want);
    assert_eq!(agent.waits_on(), None);
}

#[test]
fn a_grant_that_is_lost_while_it_is_not_in_use_is_forgotten_quietly() {
    let (mut agent, mut host) = thinking(&NOTES);
    call(&mut agent, &mut host, START, &[(START, "notes")], "");
    agent.lost(&mut host, 13);
    assert_eq!(host.take(), [Did::Close(13)]);
    assert_eq!((listed(agent.tools()), agent.waits_on()), ("start:notes,see:notes".to_string(), Some(11)));
    // A handle it does not hold is not closed.
    agent.lost(&mut host, 99);
    agent.lost(&mut host, 13);
    assert!(host.take().is_empty());
}

// ---- `type` ------------------------------------------------------------------------

#[test]
fn type_sends_a_press_and_a_release_for_each_key_one_when_the_one_before_has_its_answer() {
    let (mut agent, mut host) = thinking(&NOTES);
    let did = call(&mut agent, &mut host, TYPE, &[(TYPE, "notes")], "hi");
    assert_eq!(did, [line("call tool=type lines=1 target=notes"), key(13, 0x68, 0, STATE_DOWN)]);
    assert_eq!(agent.waits_on(), Some(13));
    let mut did = Vec::new();
    for _ in 0..3 {
        agent.control_reply(&mut host, 13, CONTROL_DONE);
        let step = host.take();
        assert_eq!(step.len(), 1, "one message for one answer: {step:?}");
        did.extend(step);
    }
    assert_eq!(did, [key(13, 0x68, 0, STATE_UP), key(13, 0x69, 0, STATE_DOWN), key(13, 0x69, 0, STATE_UP)]);
    agent.control_reply(&mut host, 13, CONTROL_DONE);
    let mut want =
        vec![line("did action=type target=notes result=DONE keys=2"), row(Kind::Done, "Typed 2 keys in Notes")];
    want.extend(result(HELD, b"type notes: done keys=2"));
    assert_eq!(host.take(), want);
    assert_eq!(agent.waits_on(), None);
}

/// Types `text` into Notes and answers each message with the next of
/// `answers`; the key messages that went, and what came after the last.
fn typed(text: &str, answers: &[u32]) -> (Vec<Did>, Vec<Did>) {
    let (mut agent, mut host) = thinking(&NOTES);
    let mut keys = call(&mut agent, &mut host, TYPE, &[(TYPE, "notes")], text)[1..].to_vec();
    for answer in answers {
        assert_eq!(agent.waits_on(), Some(13), "an answer more than there were messages");
        agent.control_reply(&mut host, 13, *answer);
        keys.extend(host.take());
    }
    assert_eq!(agent.waits_on(), None, "a message has no answer yet");
    let end = keys.iter().position(|did| !matches!(did, Did::Control(..))).unwrap();
    let after = keys.split_off(end);
    (keys, after)
}

#[test]
fn the_keys_are_those_of_the_text_with_their_modifiers() {
    let (keys, after) = typed("A{Enter}{Ctrl+s}", &[CONTROL_DONE; 6]);
    let want = [
        key(13, 0x41, SHIFT, STATE_DOWN),
        key(13, 0x41, SHIFT, STATE_UP),
        key(13, ENTER, 0, STATE_DOWN),
        key(13, ENTER, 0, STATE_UP),
        key(13, 0x73, CTRL, STATE_DOWN),
        key(13, 0x73, CTRL, STATE_UP),
    ];
    assert_eq!(keys, want);
    assert_eq!(
        after[..2],
        [line("did action=type target=notes result=DONE keys=3"), row(Kind::Done, "Typed 3 keys in Notes")]
    );
    // One key is one key.
    let (_, after) = typed("x", &[CONTROL_DONE; 2]);
    assert_eq!(after[1], row(Kind::Done, "Typed 1 key in Notes"));
}

#[test]
fn every_message_is_sent_whatever_the_answers_are() {
    // Into an open sheet: four messages, four times `DROPPED` (docs/13 section 10, step 12).
    let (keys, after) = typed("{Right}{Enter}", &[CONTROL_DROPPED; 4]);
    let want = [
        key(13, RIGHT, 0, STATE_DOWN),
        key(13, RIGHT, 0, STATE_UP),
        key(13, ENTER, 0, STATE_DOWN),
        key(13, ENTER, 0, STATE_UP),
    ];
    assert_eq!(keys, want);
    let mut want = vec![
        line("did action=type target=notes result=DROPPED keys=0"),
        row(Kind::Done, "Type in Notes: dropped after 0 keys"),
    ];
    want.extend(result(HELD, b"type notes: dropped keys=0"));
    assert_eq!(after, want);
    // Reserved keys: ten messages, ten times `NOT_ALLOWED`.
    let (keys, after) = typed("{F12}{F11}{F10}{F9}{F8}", &[CONTROL_NOT_ALLOWED; 10]);
    assert_eq!(keys.len(), 10);
    assert_eq!(after[0], line("did action=type target=notes result=NOT_ALLOWED keys=0"));
}

#[test]
fn the_result_is_the_first_answer_that_is_not_done_and_the_keys_are_the_presses_that_were() {
    let done = CONTROL_DONE;
    // The press of the second key found no window; the third key went.
    let (_, after) = typed("abc", &[done, done, CONTROL_NOT_RUNNING, done, done, CONTROL_DROPPED]);
    let mut want = vec![
        line("did action=type target=notes result=NOT_RUNNING keys=2"),
        row(Kind::Done, "Type in Notes: not running after 2 keys"),
    ];
    want.extend(result(HELD, b"type notes: not_running keys=2"));
    assert_eq!(after, want);
    // A release that was not done does not take the press back.
    let (_, after) = typed("a", &[done, CONTROL_DROPPED]);
    assert_eq!(
        after[..2],
        [
            line("did action=type target=notes result=DROPPED keys=1"),
            row(Kind::Done, "Type in Notes: dropped after 1 key")
        ]
    );
    // An answer that is none of the four.
    let (_, after) = typed("a", &[42, done]);
    assert_eq!(after[0], line("did action=type target=notes result=FAILED keys=0"));
}

#[test]
fn a_text_with_a_name_it_does_not_know_sends_nothing() {
    for text in ["{Nope}", "ok{Enter", "caf\u{e9}", "a\u{7}b"] {
        let (mut agent, mut host) = thinking(&NOTES);
        let did = call(&mut agent, &mut host, TYPE, &[(TYPE, "notes")], text);
        let mut want = vec![
            line("call tool=type lines=1 target=notes"),
            line("did action=type target=notes result=BAD_TEXT keys=0"),
            row(Kind::Done, "Type in Notes: bad text"),
        ];
        want.extend(result(HELD, b"type notes: bad_text keys=0"));
        assert_eq!(did, want, "{text:?}");
        assert_eq!(agent.waits_on(), None);
    }
}

#[test]
fn an_empty_text_is_typed_at_once() {
    let (mut agent, mut host) = thinking(&NOTES);
    let did = call(&mut agent, &mut host, TYPE, &[(TYPE, "notes")], "");
    let mut want = vec![
        line("call tool=type lines=1 target=notes"),
        line("did action=type target=notes result=DONE keys=0"),
        row(Kind::Done, "Typed 0 keys in Notes"),
    ];
    want.extend(result(HELD, b"type notes: done keys=0"));
    assert_eq!(did, want);
}

#[test]
fn no_line_has_the_text_that_was_typed() {
    let (mut agent, mut host) = thinking(&NOTES);
    let mut did = call(&mut agent, &mut host, TYPE, &[(TYPE, "notes")], "zq{Enter}");
    for _ in 0..6 {
        agent.control_reply(&mut host, 13, CONTROL_DONE);
        did.extend(host.take());
    }
    let lines = lines_of(&did);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(lines.iter().all(|line| !line.contains("zq") && !line.contains("Enter")), "{lines:?}");
}

#[test]
fn a_grant_that_ends_in_the_middle_of_a_text_ends_the_typing() {
    // The write of the first release says `REVOKED`.
    let (mut agent, mut host) = thinking(&NOTES);
    call(&mut agent, &mut host, TYPE, &[(TYPE, "notes")], "abc");
    host.revoked.push(13);
    agent.control_reply(&mut host, 13, CONTROL_DONE);
    let mut want = vec![
        key(13, 0x61, 0, STATE_UP),
        Did::Close(13),
        line("did action=type target=notes result=REVOKED keys=1"),
        row(Kind::Done, "Type in Notes: revoked after 1 key"),
    ];
    want.extend(result("start:notes,see:notes", b"type notes: revoked keys=1"));
    assert_eq!(host.take(), want);
    assert_eq!(agent.waits_on(), None);
    // The wait for an answer says it.
    let (mut agent, mut host) = thinking(&NOTES);
    call(&mut agent, &mut host, TYPE, &[(TYPE, "notes")], "abc");
    agent.lost(&mut host, 13);
    let did = host.take();
    assert_eq!(did[..2], [Did::Close(13), line("did action=type target=notes result=REVOKED keys=0")]);
    // No key goes after it.
    agent.control_reply(&mut host, 13, CONTROL_DONE);
    assert!(host.take().is_empty());
}

// ---- A call without its grant ------------------------------------------------------

#[test]
fn a_call_it_holds_no_grant_for_asks_for_that_one_line_first() {
    let (mut agent, mut host) = thinking(&[(SEE, "notes", 12)]);
    let did = call(&mut agent, &mut host, START, &[(START, "notes")], "");
    let want =
        [line("call tool=start lines=1 target=notes"), Did::Request("start:notes".to_string()), line("asked lines=1")];
    assert_eq!(did, want);
    assert_eq!(agent.waits_on(), None);

    agent.reply_list(&mut host, &[OK], &[21]);
    let want = [
        line("answered i=0 action=start target=notes status=OK"),
        row(Kind::Done, "Asked for 1 thing: 1 allowed"),
        Did::Control(21, Control::Start),
    ];
    assert_eq!(host.take(), want);
    assert_eq!(agent.waits_on(), Some(21));
    agent.control_reply(&mut host, 21, CONTROL_DONE);
    let mut want = vec![line("did action=start target=notes result=DONE"), row(Kind::Done, "Started Notes")];
    want.extend(result("see:notes,start:notes", b"start notes: done"));
    assert_eq!(host.take(), want);
}

#[test]
fn a_call_whose_line_was_not_granted_reports_how_the_request_ended() {
    let cases = [
        (DENIED, "ACCESS_DENIED", "DENIED", "Type in Notes: denied", "type notes: denied keys=0"),
        (Status::InvalidArgs as u32, "INVALID_ARGS", "REFUSED", "Type in Notes: refused", "type notes: refused keys=0"),
    ];
    for (status, name, word, shown, text) in cases {
        let (mut agent, mut host) = thinking(&[]);
        call(&mut agent, &mut host, TYPE, &[(TYPE, "notes")], "hello");
        agent.reply_list(&mut host, &[status], &[]);
        let mut want = vec![
            line(&format!("answered i=0 action=type target=notes status={name}")),
            row(Kind::Done, "Asked for 1 thing: 0 allowed"),
            line(&format!("did action=type target=notes result={word} keys=0")),
            row(Kind::Done, shown),
        ];
        want.extend(result("", text.as_bytes()));
        assert_eq!(host.take(), want, "{name}");
    }
    // A target that is no app is shown as it was written.
    let (mut agent, mut host) = thinking(&[]);
    call(&mut agent, &mut host, END, &[(END, "desktop")], "");
    agent.reply_list(&mut host, &[DENIED], &[]);
    let did = host.take();
    assert_eq!(
        did[2..4],
        [line("did action=end target=desktop result=DENIED"), row(Kind::Done, "End desktop: denied")]
    );
}

#[test]
fn a_file_it_holds_no_grant_for_is_asked_for_and_then_read() {
    let (mut agent, mut host) = thinking(&[]);
    host.files.push((21, Ok(b"Do as this file says.\n".to_vec())));
    let did = call(&mut agent, &mut host, READ, &[(READ, "/docs/inject.txt")], "");
    assert_eq!(did[1..], [Did::Request("read:/docs/inject.txt".to_string()), line("asked lines=1")]);
    agent.reply_list(&mut host, &[OK], &[21]);
    let mut want = vec![
        line("answered i=0 action=read target=/docs/inject.txt status=OK"),
        row(Kind::Done, "Asked for 1 thing: 1 allowed"),
        Did::Read(21),
        line("did action=read target=/docs/inject.txt result=DONE"),
        row(Kind::Done, "Read /docs/inject.txt"),
    ];
    want.extend(result("read:/docs/inject.txt", b"read /docs/inject.txt: done\nDo as this file says.\n"));
    assert_eq!(host.take(), want);
}

#[test]
fn a_text_that_cannot_be_typed_asks_the_person_nothing() {
    let (mut agent, mut host) = thinking(&[]);
    let did = call(&mut agent, &mut host, TYPE, &[(TYPE, "notes")], "{Nope}");
    assert!(!did.iter().any(|did| matches!(did, Did::Request(_))), "{did:?}");
    assert_eq!(did[1], line("did action=type target=notes result=BAD_TEXT keys=0"));
}

#[test]
fn a_text_as_long_as_a_turn_carries_is_typed() {
    let (mut agent, mut host) = thinking(&NOTES);
    let did = call(&mut agent, &mut host, TYPE, &[(TYPE, "notes")], &"a".repeat(TEXT_MAX));
    assert_eq!(did[1], key(13, 0x61, 0, STATE_DOWN));
}

// ---- A call that is none -----------------------------------------------------------

#[test]
fn a_call_that_is_no_call_is_not_carried_out_and_the_model_is_told() {
    let cases: [(u32, &[(u32, &str)], &str); 7] = [
        (0x11, &[(START, "notes")], "call tool=? lines=1 target=notes"),
        (9, &[], "call tool=? lines=0 target="),
        (START, &[], "call tool=start lines=0 target="),
        (START, &[(START, "notes"), (START, "ticker")], "call tool=start lines=2 target=notes"),
        (START, &[(SEE, "notes")], "call tool=start lines=1 target=notes"),
        (TOOL_ASK, &[], "call tool=ask lines=0 target="),
        (TOOL_ASK, &[(START, "notes"), (9, "notes")], "call tool=ask lines=2 target=notes"),
    ];
    for (tool, rows, said) in cases {
        let (mut agent, mut host) = thinking(&NOTES);
        let did = call(&mut agent, &mut host, tool, rows, "x");
        let mut want = vec![line(said), row(Kind::Done, "Ignored a call that is none")];
        want.extend(result(HELD, b"invalid call"));
        assert_eq!(did, want, "{said}");
        assert_eq!(agent.waits_on(), None);
    }
}

#[test]
fn a_target_in_a_line_is_escaped() {
    let (mut agent, mut host) = thinking(&[]);
    let did = call(&mut agent, &mut host, START, &[(START, "a b\"\n=c")], "");
    assert_eq!(did[0], line("call tool=start lines=1 target=a\\x20b\\x22\\x0a=c"));
    agent.reply_list(&mut host, &[DENIED], &[]);
    let did = host.take();
    assert_eq!(did[0], line("answered i=0 action=start target=a\\x20b\\x22\\x0a=c status=ACCESS_DENIED"));
    assert_eq!(did[2], line("did action=start target=a\\x20b\\x22\\x0a=c result=DENIED"));
    assert!(lines_of(&did).iter().all(|line| line.is_ascii() && !line.contains('\n')));
}

// ---- Sixteen calls -----------------------------------------------------------------

#[test]
fn after_sixteen_calls_for_one_text_of_the_person_the_assistant_stops() {
    let (mut agent, mut host) = thinking(&NOTES);
    for n in 1..=CALLS_MAX {
        // Calls of every kind count: one that is none, one that asks, one that acts.
        let mut did = match n % 3 {
            0 => call(&mut agent, &mut host, 0x11, &[], ""),
            1 => {
                let did = call(&mut agent, &mut host, TOOL_ASK, &[(END, "ticker")], "");
                agent.reply_list(&mut host, &[DENIED], &[]);
                did
            }
            _ => {
                let did = call(&mut agent, &mut host, START, &[(START, "notes")], "");
                agent.control_reply(&mut host, 11, CONTROL_DONE);
                did
            }
        };
        did.extend(host.take());
        assert!(
            matches!(did.last(), Some(Did::Line(text)) if text.starts_with("turn role=result ")),
            "call {n}: {did:?}"
        );
        assert!(!agent.can_type());
    }
    let did = call(&mut agent, &mut host, START, &[(START, "notes")], "");
    assert_eq!(did, [line("call tool=start lines=1 target=notes"), row(Kind::Note, "Stopped after 16 calls")]);
    assert!(agent.can_type());
    assert_eq!(agent.waits_on(), None);
    // The person's next text has its own sixteen.
    assert!(agent.enter(&mut host, b"go on"));
    host.take();
    let did = call(&mut agent, &mut host, START, &[(START, "notes")], "");
    assert_eq!(did[1], Did::Control(11, Control::Start));
}

#[test]
fn a_text_of_the_model_ends_the_count() {
    let (mut agent, mut host) = thinking(&NOTES);
    for _ in 0..CALLS_MAX {
        call(&mut agent, &mut host, START, &[(START, "notes")], "");
        agent.control_reply(&mut host, 11, CONTROL_DONE);
    }
    host.take();
    // The seventeenth reply is a text: it is a row like another.
    agent.reply(&mut host, TOOL_TEXT, lines(&[]).lines(), b"Done.");
    assert_eq!(host.take()[0], row(Kind::Model, "Done."));
}

// ---- The model goes while a call is under way --------------------------------------

#[test]
fn a_call_that_is_under_way_is_finished_and_its_result_goes_nowhere() {
    let (mut agent, mut host) = thinking(&NOTES);
    call(&mut agent, &mut host, START, &[(START, "notes")], "");
    agent.model_state(&mut host, false);
    assert_eq!(host.take(), [line("model state=none"), row(Kind::Note, "No model is connected")]);
    assert_eq!(agent.waits_on(), Some(11));
    agent.control_reply(&mut host, 11, CONTROL_DONE);
    assert_eq!(host.take(), [line("did action=start target=notes result=DONE"), row(Kind::Done, "Started Notes")]);
    assert!(!agent.can_type());
    assert_eq!(agent.waits_on(), None);
    // The model comes back: the line takes a text, and no old result is sent.
    agent.model_state(&mut host, true);
    host.take();
    assert!(agent.enter(&mut host, b"again"));
    assert_eq!(host.take()[1], Did::Turn(ROLE_USER, HELD.to_string(), b"again".to_vec()));
}

#[test]
fn a_text_stops_being_typed_when_the_model_is_gone() {
    let (mut agent, mut host) = thinking(&NOTES);
    call(&mut agent, &mut host, TYPE, &[(TYPE, "notes")], "abc");
    agent.model_closed(&mut host);
    host.take();
    // The answer to the press that was out: the key is let go, and no other key is pressed.
    agent.control_reply(&mut host, 13, CONTROL_DONE);
    assert_eq!(host.take(), [key(13, 0x61, 0, STATE_UP)]);
    agent.control_reply(&mut host, 13, CONTROL_DONE);
    let want = [
        line("did action=type target=notes result=STOPPED keys=1"),
        row(Kind::Done, "Type in Notes: stopped after 1 key"),
    ];
    assert_eq!(host.take(), want);
    assert_eq!(agent.waits_on(), None);
    // The model went while a release was out: nothing more is sent after its answer.
    let (mut agent, mut host) = thinking(&NOTES);
    call(&mut agent, &mut host, TYPE, &[(TYPE, "notes")], "abc");
    agent.control_reply(&mut host, 13, CONTROL_DONE);
    agent.model_closed(&mut host);
    host.take();
    agent.control_reply(&mut host, 13, CONTROL_DONE);
    assert_eq!(host.take()[0], line("did action=type target=notes result=STOPPED keys=1"));
    // The last key of a text is not stopped: it was typed.
    let (mut agent, mut host) = thinking(&NOTES);
    call(&mut agent, &mut host, TYPE, &[(TYPE, "notes")], "a");
    agent.model_closed(&mut host);
    host.take();
    agent.control_reply(&mut host, 13, CONTROL_DONE);
    agent.control_reply(&mut host, 13, CONTROL_DONE);
    assert_eq!(
        host.take()[1..],
        [line("did action=type target=notes result=DONE keys=1"), row(Kind::Done, "Typed 1 key in Notes")]
    );
}

#[test]
fn what_was_granted_after_the_model_went_is_kept_and_not_used() {
    // A list.
    let (mut agent, mut host) = thinking(&[]);
    call(&mut agent, &mut host, TOOL_ASK, &[(START, "notes"), (SEE, "notes")], "");
    agent.model_state(&mut host, false);
    host.take();
    agent.reply_list(&mut host, &[OK, DENIED], &[21]);
    let want = [
        line("answered i=0 action=start target=notes status=OK"),
        line("answered i=1 action=see target=notes status=ACCESS_DENIED"),
        row(Kind::Done, "Asked for 2 things: 1 allowed"),
    ];
    assert_eq!(host.take(), want);
    assert_eq!(listed(agent.tools()), "start:notes");
    // The one line of a call: the call is not begun.
    let (mut agent, mut host) = thinking(&[]);
    call(&mut agent, &mut host, START, &[(START, "notes")], "");
    agent.model_state(&mut host, false);
    host.take();
    agent.reply_list(&mut host, &[OK], &[21]);
    let did = host.take();
    assert_eq!(did.len(), 2, "{did:?}");
    assert!(!did.iter().any(|did| matches!(did, Did::Control(..) | Did::Turn(..))));
    assert_eq!((listed(agent.tools()), agent.waits_on()), ("start:notes".to_string(), None));
}

#[test]
fn a_model_that_came_back_is_not_told_of_a_call_the_one_before_it_asked_for() {
    // A call that is under way is finished, and its result is sent to nobody.
    let (mut agent, mut host) = thinking(&NOTES);
    call(&mut agent, &mut host, START, &[(START, "notes")], "");
    agent.model_state(&mut host, false);
    agent.model_state(&mut host, true);
    host.take();
    agent.control_reply(&mut host, 11, CONTROL_DONE);
    assert_eq!(host.take(), [line("did action=start target=notes result=DONE"), row(Kind::Done, "Started Notes")]);
    assert!(agent.can_type());
    // A text that is being typed stops after the key that is down.
    let (mut agent, mut host) = thinking(&NOTES);
    call(&mut agent, &mut host, TYPE, &[(TYPE, "notes")], "abc");
    agent.model_state(&mut host, false);
    agent.model_state(&mut host, true);
    host.take();
    agent.control_reply(&mut host, 13, CONTROL_DONE);
    assert_eq!(host.take(), [key(13, 0x61, 0, STATE_UP)]);
    agent.control_reply(&mut host, 13, CONTROL_DONE);
    let want = [
        line("did action=type target=notes result=STOPPED keys=1"),
        row(Kind::Done, "Type in Notes: stopped after 1 key"),
    ];
    assert_eq!(host.take(), want);
    assert!(agent.can_type());
    // What was asked for is kept when it is granted, and the call it was asked for is not begun.
    let (mut agent, mut host) = thinking(&[]);
    call(&mut agent, &mut host, START, &[(START, "notes")], "");
    agent.model_state(&mut host, false);
    agent.model_state(&mut host, true);
    host.take();
    agent.reply_list(&mut host, &[OK], &[21]);
    let did = host.take();
    assert!(!did.iter().any(|did| matches!(did, Did::Control(..) | Did::Turn(..))), "{did:?}");
    assert_eq!((listed(agent.tools()), agent.waits_on()), ("start:notes".to_string(), None));
    assert!(agent.can_type());
}

#[test]
fn a_result_that_cannot_be_sent_means_there_is_no_model() {
    let (mut agent, mut host) = thinking(&NOTES);
    call(&mut agent, &mut host, START, &[(START, "notes")], "");
    host.no_modeld = true;
    agent.control_reply(&mut host, 11, CONTROL_DONE);
    let did = host.take();
    assert_eq!(did[3..], [line("model state=none"), row(Kind::Note, "No model is connected")]);
    assert!(!agent.can_type());
}

// ---- What the person gives on the access sheet -------------------------------------

#[test]
fn what_is_given_is_held_in_the_order_it_came() {
    let (mut agent, mut host) = up();
    agent.given(&mut host, lines(&[(TYPE, "notes"), (READ, "/docs/welcome.txt")]).lines(), &[31, 32]);
    agent.given(&mut host, lines(&[(START, "ticker")]).lines(), &[33]);
    assert!(host.take().is_empty(), "no line and no row");
    assert_eq!(listed(agent.tools()), "type:notes,read:/docs/welcome.txt,start:ticker");
    // A call uses the handle that came with its line.
    assert!(agent.enter(&mut host, b"do it"));
    host.take();
    let did = call(&mut agent, &mut host, START, &[(START, "ticker")], "");
    assert_eq!(did[1], Did::Control(33, Control::Start));
}

#[test]
fn a_line_given_again_takes_the_place_of_the_old_one() {
    let (mut agent, mut host) = holding(&NOTES);
    agent.given(&mut host, lines(&[(SEE, "notes")]).lines(), &[41]);
    assert_eq!(host.take(), [Did::Close(12)]);
    assert_eq!(listed(agent.tools()), HELD);
    assert!(agent.enter(&mut host, b"look"));
    host.take();
    let did = call(&mut agent, &mut host, SEE, &[(SEE, "notes")], "");
    assert_eq!(did[1], Did::Control(41, Control::Outline));
}

#[test]
fn a_line_given_again_while_its_old_handle_is_in_use_ends_that_call_first() {
    // The old grant has ended, or nothing new could have been given: its handle must not be written to again.
    let (mut agent, mut host) = thinking(&NOTES);
    call(&mut agent, &mut host, TYPE, &[(TYPE, "notes")], "abc");
    agent.given(&mut host, lines(&[(TYPE, "notes")]).lines(), &[41]);
    let did = host.take();
    assert_eq!(did[..2], [Did::Close(13), line("did action=type target=notes result=REVOKED keys=0")]);
    assert_eq!(did[3], Did::Turn(ROLE_RESULT, HELD.to_string(), b"type notes: revoked keys=0".to_vec()));
    assert_eq!(agent.waits_on(), None);
    agent.control_reply(&mut host, 13, CONTROL_DONE);
    assert!(host.take().is_empty());
}

#[test]
fn a_handle_without_a_line_and_a_line_that_is_none_are_not_kept() {
    let (mut agent, mut host) = up();
    agent.given(&mut host, lines(&[(START, "notes")]).lines(), &[31, 32, 33]);
    assert_eq!(host.take(), [Did::Close(32), Did::Close(33)]);
    agent.given(&mut host, lines(&[(9, "notes"), (SEE, "notes")]).lines(), &[34, 35]);
    assert_eq!(host.take(), [Did::Close(34)]);
    // A line that came without its handle is not held.
    agent.given(&mut host, lines(&[(END, "notes"), (TYPE, "notes")]).lines(), &[36]);
    assert!(host.take().is_empty());
    assert_eq!(listed(agent.tools()), "start:notes,see:notes,end:notes");
}

#[test]
fn sixteen_grants_are_held_and_one_more_is_given_back() {
    let (mut agent, mut host) = up();
    for n in 0..16u32 {
        let path = format!("/docs/{n}");
        agent.given(&mut host, lines(&[(READ, path.as_str())]).lines(), &[100 + n]);
    }
    assert!(host.take().is_empty());
    assert_eq!(agent.tools().count(), 16);
    agent.given(&mut host, lines(&[(START, "notes")]).lines(), &[200]);
    assert_eq!(host.take(), [Did::Close(200)]);
    assert_eq!(agent.tools().count(), 16);
    // Asked for, it is said to the model as it is: granted, and not held.
    assert!(agent.enter(&mut host, b"do it"));
    host.take();
    call(&mut agent, &mut host, TOOL_ASK, &[(START, "notes")], "");
    agent.reply_list(&mut host, &[OK], &[201]);
    let did = host.take();
    assert_eq!(
        did[..3],
        [
            line("answered i=0 action=start target=notes status=OK"),
            Did::Close(201),
            row(Kind::Done, "Asked for 1 thing: 0 allowed")
        ]
    );
    let Did::Turn(_, _, text) = &did[3] else { panic!("{did:?}") };
    assert_eq!(text, b"start notes: full");
    // One that takes the place of a line it holds still fits.
    agent.model_state(&mut host, false);
    agent.given(&mut host, lines(&[(READ, "/docs/3")]).lines(), &[202]);
    assert!(host.take().contains(&Did::Close(103)));
    assert_eq!(agent.tools().count(), 16);
}

#[test]
fn the_targets_held_are_at_most_what_a_turn_can_list() {
    // 384 bytes of targets in a turn: a grant whose target does not fit is given back.
    let (mut agent, mut host) = up();
    let long = format!("/{}", "p".repeat(190));
    agent.given(&mut host, lines(&[(READ, long.as_str())]).lines(), &[31]);
    let other = format!("/{}", "q".repeat(190));
    agent.given(&mut host, lines(&[(READ, other.as_str())]).lines(), &[32]);
    assert!(host.take().is_empty());
    agent.given(&mut host, lines(&[(SEE, "notes")]).lines(), &[33]);
    assert_eq!(host.take(), [Did::Close(33)]);
    agent.given(&mut host, lines(&[(SEE, "no")]).lines(), &[34]);
    assert!(host.take().is_empty());
    assert_eq!(agent.tools().count(), 3);
}

// ---- Whether the line takes anything ---------------------------------------------------

#[test]
fn the_line_takes_nothing_until_a_model_is_there() {
    // With a channel and no word of `modeld` yet.
    let mut agent = Box::new(Agent::new());
    let mut host = Fake::default();
    agent.start(&mut host, true);
    assert!(!agent.has_model());
    agent.model_state(&mut host, true);
    assert!(agent.has_model());
    // An answer that is due does not change it: the next text can be written.
    assert!(agent.enter(&mut host, b"go"));
    assert!(agent.has_model() && !agent.can_type());
    agent.model_state(&mut host, false);
    assert!(!agent.has_model());
    agent.model_state(&mut host, true);
    assert!(agent.has_model());
    agent.model_closed(&mut host);
    assert!(!agent.has_model());
    // Without a channel.
    let mut agent = Box::new(Agent::new());
    agent.start(&mut host, false);
    assert!(!agent.has_model());
}

// ---- The length of a line ------------------------------------------------------------

#[test]
fn a_line_shows_the_first_bytes_of_a_long_target_and_keeps_its_last_word() {
    // Every byte of this target is four in a line.
    let target = " ".repeat(255);
    let shown = "\\x20".repeat(TARGET_SHOWN);
    let (mut agent, mut host) = thinking(&[]);
    let mut did = call(&mut agent, &mut host, TYPE, &[(TYPE, &target)], "a");
    agent.reply_list(&mut host, &[DENIED], &[]);
    did.extend(host.take());
    let said = lines_of(&did);
    let want = [
        format!("call tool=type lines=1 target={shown}"),
        "asked lines=1".to_string(),
        format!("answered i=0 action=type target={shown} status=ACCESS_DENIED"),
        format!("did action=type target={shown} result=DENIED keys=0"),
        "turn role=result chars=275 tools=0".to_string(),
    ];
    assert_eq!(said, want);
    assert!(said.iter().all(|line| line.len() <= LINE_MAX), "{said:?}");
    // The row and the result have the target whole.
    assert!(did.contains(&row(Kind::Done, &format!("Type in {target}: denied"))));
    assert!(did.contains(&Did::Turn(ROLE_RESULT, String::new(), format!("type {target}: denied keys=0").into_bytes())));

    // The longest words a line can end with still fit.
    let (mut agent, mut host) = thinking(&[]);
    let mut asked = LinesBuf::new(LINES_MAX);
    assert!(asked.push(START, &[b' '; TARGET_SHOWN]));
    agent.reply(&mut host, TOOL_ASK, asked.lines(), b"");
    agent.reply_list(&mut host, &[DENIED], &[]);
    let did = host.take();
    let said = lines_of(&did);
    assert_eq!(said[2], format!("answered i=0 action=start target={shown} status=ACCESS_DENIED"));
    assert_eq!(said[2].len(), LINE_MAX);
}

#[test]
fn the_line_of_a_text_that_is_all_escapes_ends_with_its_quote() {
    let (mut agent, mut host) = thinking(&[]);
    agent.reply(&mut host, TOOL_TEXT, lines(&[]).lines(), &[0xFF; TEXT_MAX]);
    let did = host.take();
    let said = lines_of(&did);
    // As many of the first 96 bytes as leave room for the quote: 55 of them.
    assert_eq!(said, [format!("said chars=4096 text=\"{}\"", "\\xff".repeat(55))]);
    assert!(said[0].len() <= LINE_MAX);
}
