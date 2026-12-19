//! The Assistant (docs/13 section 9.5): the app in which a person tells a
//! model what to do, and which asks for each thing the model then wants.
//!
//! Its window shows the conversation, the newest row at the bottom, and a
//! line to type in. What it does is decided in `sk_assist::agent`; this
//! program is that machine's `Host` with the kernel's calls, the one wait
//! over its channels, and the drawing. It holds nothing but what `permd`
//! granted, and it reaches the model only through `modeld`.

#![no_std]
#![no_main]

use libstill::abi::assist::{Assist, LARGE_MESSAGE, LINES_MAX, Lines};
use libstill::abi::msg::{LAUNCH_MODEL, LAUNCH_WINDOW, MAX_MESSAGE, Msg};
use libstill::abi::signals::{PEER_CLOSED, READABLE};
use libstill::abi::{DEADLINE_NEVER, DEADLINE_NOW, FIRST_HANDLE, MESSAGE_MAX_HANDLES, Status, WaitItem};
use libstill::window::{Event, Surface, Window};
use libstill::{
    Message, StaticCell, file_read, handle_close, out, recv, recv_large, send_assist, sleep, wait, wait_many,
};
use sk_assist::agent::{Agent, Control, Host};
use sk_assist::entry::{Entry, Typed};
use sk_assist::page::{cell, outline, page};
use sk_assist::talk::{Kind, Talk};
use sk_ui::font::Size;
use sk_ui::outline::OUTLINE_MAX;
use sk_ui::tokens::{Theme, Token};
use sk_ui::widgets::{PADDING, focus, middle};
use sk_ui::{Canvas, Rect};

libstill::entry!(main);

/// The handle the kernel gave this program at its start: its end of the
/// channel to `init`.
const BOOTSTRAP: u32 = FIRST_HANDLE;
const SECOND_NS: u64 = 1_000_000_000;

/// The result of a call whose control channel gave no answer of docs/13
/// section 8.5: no such code is one, so the call has failed.
const NO_ANSWER: u32 = u32::MAX;

/// The row of the first line of the conversation, under the heading.
const FIRST_LINE: u32 = PADDING + 36;
/// The rows from one line of the conversation to the next.
const LINE: u32 = 20;
/// The columns left of a line, where the mark of its row stands.
const GUTTER: u32 = 2 * Size::Body.width();
/// The height of the line to type in.
const FIELD: u32 = 32;
/// The rows between the conversation and the line to type in.
const GAP: u32 = 12;
/// The columns between the outline of that line and its text.
const INSET: u32 = 8;

// What is too large for the 64 KiB stack.
static AGENT: StaticCell<Agent> = StaticCell::new(Agent::new());
static TALK: StaticCell<Talk> = StaticCell::new(Talk::new());
static ENTRY: StaticCell<Entry> = StaticCell::new(Entry::new());
static LARGE: StaticCell<[u8; LARGE_MESSAGE]> = StaticCell::new([0; LARGE_MESSAGE]);

/// What the agent acts through.
struct Io {
    talk: &'static mut Talk,
    /// This program's end of its model channel; 0 for none.
    model: u32,
    /// Its end of its request channel; 0 for none.
    request: u32,
    /// The window no longer shows what there is to show.
    stale: bool,
}

impl Host for Io {
    fn line(&mut self, text: &str) {
        out!("ASSISTANT {text}");
    }

    fn row(&mut self, kind: Kind, text: &[u8]) {
        self.talk.push(kind, text);
        self.stale = true;
    }

    fn turn(&mut self, role: u32, tools: Lines<'_>, text: &[u8]) -> bool {
        self.model != 0 && send_assist(self.model, &Assist::ModelTurn { role, tools, text }, &[]) == Status::Ok
    }

    fn request(&mut self, lines: Lines<'_>) -> Status {
        if self.request == 0 {
            // `permd` is gone and the next has not been heard of.
            return Status::PeerClosed;
        }
        send_assist(self.request, &Assist::RequestList { lines }, &[])
    }

    fn control(&mut self, handle: u32, message: Control) -> Status {
        let message = match message {
            Control::Start => Assist::ControlStart,
            Control::Outline => Assist::ControlOutline,
            Control::End => Assist::ControlEnd,
            Control::Key { key, mods, state } => Assist::ControlKey { key, mods, state },
        };
        send_assist(handle, &message, &[])
    }

    fn read(&mut self, handle: u32, buf: &mut [u8]) -> Result<usize, Status> {
        file_read(handle, 0, buf)
    }

    fn close(&mut self, handle: u32) {
        handle_close(handle);
    }
}

/// Where the conversation and the line to type in are on a surface.
struct Layout {
    /// The cells of a line of the conversation.
    cells: usize,
    /// The lines of the conversation there is room for.
    room: usize,
    field: Rect,
}

fn layout(width: u32, height: u32) -> Layout {
    let field = Rect::new(PADDING, height.saturating_sub(PADDING + FIELD), width.saturating_sub(2 * PADDING), FIELD);
    let cells = width.saturating_sub(2 * PADDING + GUTTER) / Size::Body.width();
    let room = field.y.saturating_sub(FIRST_LINE + GAP) / LINE;
    Layout { cells: cells as usize, room: room as usize, field }
}

/// Draws bytes a cell at a time: a character, or `?` for a byte that is
/// none and for a character the face has no glyph for.
fn text(canvas: &mut Canvas, x: u32, y: u32, rgb: u32, bytes: &[u8]) {
    let (mut x, mut rest) = (x, bytes);
    while !rest.is_empty() {
        let (one, after) = rest.split_at(cell(rest).max(1));
        x = canvas.text(x, y, Size::Body, rgb, core::str::from_utf8(one).unwrap_or("?"));
        rest = after;
    }
}

/// Draws the window: the heading, the last lines of the conversation, and
/// the line to type in. `model`: there is one, and the line takes keys.
/// `busy`: an answer or a call is under way.
fn draw(surface: &mut Surface, theme: Theme, talk: &Talk, entry: &Entry, model: bool, busy: bool) {
    let (width, height) = (surface.width(), surface.height());
    let at = layout(width, height);
    let Some(mut canvas) = Canvas::new(surface.pixels(), width, height) else {
        return;
    };
    canvas.fill(canvas.bounds(), theme.rgb(Token::Base));
    canvas.text(PADDING, PADDING, Size::Heading, theme.rgb(Token::Text), "Assistant");
    if busy {
        canvas.text_end(width.saturating_sub(PADDING), PADDING + 4, Size::Body, theme.rgb(Token::Text2), "Working");
    }
    let tops = (0u32..).map(|line| FIRST_LINE.saturating_add(line.saturating_mul(LINE)));
    for (shown, top) in page(talk, at.cells, at.room).zip(tops) {
        // What the person said has a mark, and so has each thing done.
        let (token, mark) = match shown.kind {
            Kind::You => (Token::Text, ">"),
            Kind::Model => (Token::Text, ""),
            Kind::Done => (Token::Text2, "\u{b7}"),
            Kind::Note => (Token::Muted, ""),
        };
        if shown.first {
            canvas.text(PADDING, top, Size::Body, theme.rgb(Token::Cyan), mark);
        }
        text(&mut canvas, PADDING + GUTTER, top, theme.rgb(token), shown.text);
    }
    canvas.fill(at.field, theme.rgb(Token::Panel));
    canvas.frame(at.field, 1, theme.rgb(Token::BorderStrong));
    let (x, y) = (at.field.x.saturating_add(INSET), middle(at.field, Size::Body));
    if !model {
        canvas.text(x, y, Size::Body, theme.rgb(Token::Muted), "No model is connected");
        return;
    }
    focus(&mut canvas, theme, at.field);
    // The end of the text, with a cell left for the mark of where the next
    // character goes.
    let cells = (at.field.w.saturating_sub(2 * INSET) / Size::Body.width()).saturating_sub(1);
    let after = match entry.is_empty() {
        true => {
            let hint = x.saturating_add(Size::Body.width());
            canvas.text(hint, y, Size::Body, theme.rgb(Token::Muted), "Say what you want done, then Enter");
            x
        }
        false => canvas.text(x, y, Size::Body, theme.rgb(Token::Text), entry.tail(cells as usize)),
    };
    canvas.fill(Rect::new(after, y, 2, Size::Body.height()), theme.rgb(Token::Cyan));
}

/// One thing the wait is on.
#[derive(Clone, Copy)]
enum What {
    Window,
    Init,
    Model,
    Request,
    /// The grant through which a call is under way.
    Grant,
}

struct App {
    agent: &'static mut Agent,
    entry: &'static mut Entry,
    /// Room for the longest message a channel carries.
    large: &'static mut [u8; LARGE_MESSAGE],
    io: Io,
    window: Option<Window>,
    surface: Option<Surface>,
    contrast: bool,
    /// `init` can still be heard.
    init: bool,
    /// A model channel came, at the start or since.
    had_model: bool,
    /// What the window last showed: whether there is a model, and whether
    /// `Enter` would send.
    state: (bool, bool),
}

/// Closes handles that came with a message that brings none.
fn close_all(handles: &[u32]) {
    handles.iter().for_each(|&handle| _ = handle_close(handle));
}

/// Whether the far end of a channel is closed, or there is no channel.
fn gone(channel: u32) -> bool {
    channel == 0 || wait(channel, PEER_CLOSED, DEADLINE_NOW).is_ok()
}

/// Nothing is left to do, and a program that ends is taken for one that
/// failed.
fn idle() -> ! {
    loop {
        sleep(SECOND_NS);
    }
}

impl App {
    /// `modeld` has ended: its channel is closed, and there is no model
    /// until `init` sends the channel of the next.
    fn lose_model(&mut self) {
        handle_close(self.io.model);
        self.io.model = 0;
        self.agent.model_closed(&mut self.io);
    }

    /// `permd` has ended: a list that is out has no answer.
    fn lose_request(&mut self) {
        handle_close(self.io.request);
        self.io.request = 0;
        self.agent.refused(&mut self.io, Status::PeerClosed);
    }

    /// `init` sent a channel: that of a new `modeld` or of a new `permd`,
    /// which this program tells apart by which of its two it finds closed
    /// (docs/13 section 9.1). With both closed it is taken for the model's.
    fn rewire(&mut self, new: u32) {
        if self.had_model && gone(self.io.model) {
            if self.io.model != 0 {
                self.lose_model();
            }
            self.io.model = new;
        } else if gone(self.io.request) {
            if self.io.request != 0 {
                self.lose_request();
            }
            self.io.request = new;
        } else if !self.had_model {
            // The first model channel: `modeld` says on it what the state is.
            self.io.model = new;
            self.had_model = true;
        } else {
            handle_close(new);
        }
    }

    /// `init` wrote on the bootstrap channel, or closed it.
    fn told(&mut self, readable: bool) {
        let mut bytes = [0u8; MAX_MESSAGE];
        let mut handles = [0u32; 2];
        if !readable {
            self.init = false;
            return;
        }
        match recv(BOOTSTRAP, &mut bytes, &mut handles) {
            Ok((Some(Msg::NewChannels), 1)) => self.rewire(handles[0]),
            Ok((_, came)) => close_all(&handles[..came]),
            // What cannot be read stays in the queue: it is not waited for
            // again.
            Err(_) => self.init = false,
        }
    }

    /// The model channel has a message, or is closed.
    fn heard(&mut self, channel: u32, readable: bool) {
        if self.io.model != channel {
            return;
        }
        if !readable {
            return self.lose_model();
        }
        let mut handles = [0u32; 1];
        let Ok((message, came)) = recv_large(channel, self.large, &mut handles) else {
            return self.lose_model();
        };
        // No message of `modeld` brings a handle.
        close_all(&handles[..came]);
        match message {
            Some(Message::Assist(Assist::ModelState { up })) => self.agent.model_state(&mut self.io, up != 0),
            Some(Message::Assist(Assist::NoModel { why })) => self.agent.no_model(&mut self.io, why),
            Some(Message::Assist(Assist::ModelReply { tool, lines, text })) => {
                self.agent.reply(&mut self.io, tool, lines, text);
            }
            _ => {}
        }
    }

    /// The request channel has a message, or is closed: the answer to the
    /// list that is out, or grants that the person gave unasked.
    fn answered(&mut self, channel: u32, readable: bool) {
        if self.io.request != channel {
            return;
        }
        if !readable {
            return self.lose_request();
        }
        let mut handles = [0u32; MESSAGE_MAX_HANDLES as usize];
        match recv_large(channel, self.large, &mut handles) {
            Ok((Some(Message::Assist(Assist::ReplyList { count, statuses })), came)) => {
                let count = (count as usize).min(LINES_MAX);
                self.agent.reply_list(&mut self.io, &statuses[..count], &handles[..came]);
            }
            Ok((Some(Message::Assist(Assist::Given { lines })), came)) => {
                self.agent.given(&mut self.io, lines, &handles[..came]);
            }
            Ok((message, came)) => {
                close_all(&handles[..came]);
                if let Some(Message::Msg(Msg::Reply { status })) = message {
                    // One status for the whole list: `permd` did not take it.
                    let refusal = Status::of_code(status).filter(|&status| status != Status::Ok);
                    self.agent.refused(&mut self.io, refusal.unwrap_or(Status::InvalidArgs));
                }
            }
            Err(_) => self.lose_request(),
        }
    }

    /// The control channel of the call under way has its answer, or is
    /// closed.
    fn done(&mut self, grant: u32) {
        if self.agent.waits_on() != Some(grant) {
            return;
        }
        let mut handles = [0u32; 1];
        match recv_large(grant, self.large, &mut handles) {
            Ok((message, came)) => {
                close_all(&handles[..came]);
                match message {
                    Some(Message::Assist(Assist::ControlReply { result })) => {
                        self.agent.control_reply(&mut self.io, grant, result);
                    }
                    Some(Message::Assist(Assist::Outline { text })) => self.agent.outline(&mut self.io, grant, text),
                    _ => self.agent.control_reply(&mut self.io, grant, NO_ANSWER),
                }
            }
            Err(failed) if failed.status == Status::Revoked => self.agent.lost(&mut self.io, grant),
            // `desktop` closed its end, or sent what cannot be read.
            Err(_) => self.agent.control_reply(&mut self.io, grant, NO_ANSWER),
        }
    }

    /// Takes what waits on the window channel.
    fn looked(&mut self) {
        while let Some(event) = self.window.as_ref().and_then(Window::poll) {
            match event {
                Event::Surface(Ok(new)) => {
                    self.contrast = new.contrast();
                    self.surface = Some(new);
                    self.io.stale = true;
                }
                Event::Theme { contrast } => {
                    self.contrast = contrast;
                    self.io.stale = true;
                }
                // Without a model the line takes nothing; and it takes the
                // keys of the keyboard only: no program types what the
                // model is told.
                Event::Key { key, mods, state, injected: false } if self.agent.has_model() => {
                    match self.entry.key(key, mods, state) {
                        Typed::Nothing => {}
                        Typed::Changed => self.io.stale = true,
                        Typed::Enter => {
                            if self.agent.enter(&mut self.io, self.entry.text()) {
                                self.entry.clear();
                                self.io.stale = true;
                            }
                        }
                    }
                }
                Event::Closed => {
                    // There is nobody to show anything to.
                    self.window = None;
                    self.surface = None;
                }
                _ => {}
            }
        }
    }

    /// Draws the window again when what it shows has changed, and publishes
    /// the outline of what it shows then.
    fn show(&mut self) {
        let state = (self.agent.has_model(), self.agent.can_type());
        if state != self.state {
            self.state = state;
            self.io.stale = true;
        }
        let (true, Some(window), Some(surface)) = (self.io.stale, self.window.as_mut(), self.surface.as_mut()) else {
            return;
        };
        self.io.stale = false;
        let (model, busy) = (state.0, state.0 && !state.1);
        let theme = if self.contrast { Theme::Contrast } else { Theme::Normal };
        draw(surface, theme, self.io.talk, self.entry, model, busy);
        let (width, height) = (surface.width(), surface.height());
        if let Ok(seq) = window.present(0, 0, width, height) {
            out!("ASSISTANT shown seq={seq}");
        }
        let at = layout(width, height);
        let mut text = [0u8; OUTLINE_MAX];
        let len = outline(self.io.talk, at.cells, at.room, model, busy, &mut text);
        let _ = window.outline(&text[..len]);
    }

    /// The one wait: the window, `init`, the model, `permd`, and the grant
    /// of a call whose answer is due.
    fn run(&mut self) -> ! {
        if let Some(window) = &self.window {
            let _ = window.ask();
        }
        self.agent.start(&mut self.io, self.had_model);
        loop {
            self.show();
            let either = READABLE | PEER_CLOSED;
            let mut items = [WaitItem { handle: 0, signals: either, observed: 0 }; 5];
            let mut whats = [What::Init; 5];
            let mut count = 0;
            let grant = self.agent.waits_on();
            let waited = [
                (self.window.as_ref().map(Window::channel), What::Window),
                (self.init.then_some(BOOTSTRAP), What::Init),
                (Some(self.io.model).filter(|&model| model != 0), What::Model),
                (Some(self.io.request).filter(|&request| request != 0), What::Request),
                (grant, What::Grant),
            ];
            for (handle, what) in waited {
                if let Some(handle) = handle {
                    items[count].handle = handle;
                    whats[count] = what;
                    count += 1;
                }
            }
            match wait_many(&mut items[..count], DEADLINE_NEVER) {
                Ok(_) => {}
                // Only the wait through a grant says so: the grant has ended.
                Err(Status::Revoked) => {
                    let Some(grant) = grant else { idle() };
                    self.agent.lost(&mut self.io, grant);
                    if self.agent.waits_on() == Some(grant) {
                        // The agent holds every grant it waits on: this
                        // cannot be, and must not turn for ever.
                        idle();
                    }
                    continue;
                }
                Err(_) => idle(),
            }
            for at in 0..count {
                let (handle, seen) = (items[at].handle, items[at].observed);
                if seen & either == 0 {
                    continue;
                }
                let readable = seen & READABLE != 0;
                match whats[at] {
                    What::Window => self.looked(),
                    What::Init => self.told(readable),
                    What::Model => self.heard(handle, readable),
                    What::Request => self.answered(handle, readable),
                    What::Grant => self.done(handle),
                }
            }
        }
    }
}

fn main() -> i32 {
    // The launch message brings this program's end of its request channel,
    // of its model channel and of its window channel, in this order, each
    // when there is one (docs/13 section 9.1).
    let mut bytes = [0u8; MAX_MESSAGE];
    let mut handles = [0u32; 3];
    let (flags, count) = match recv(BOOTSTRAP, &mut bytes, &mut handles) {
        Ok((Some(Msg::Launch { flags, .. }), count)) => (flags, count),
        _ => {
            out!("ASSISTANT error=\"no launch message\"");
            return 1;
        }
    };
    let mut came = handles[..count].iter().copied();
    let request = came.next().unwrap_or(0);
    let model = if flags & LAUNCH_MODEL != 0 { came.next().unwrap_or(0) } else { 0 };
    let window = if flags & LAUNCH_WINDOW != 0 { came.next().map(Window::of) } else { None };
    let (Some(agent), Some(talk), Some(entry), Some(large)) = (AGENT.take(), TALK.take(), ENTRY.take(), LARGE.take())
    else {
        return 1;
    };
    let mut app = App {
        agent,
        entry,
        large,
        io: Io { talk, model, request, stale: false },
        window,
        surface: None,
        contrast: false,
        init: true,
        had_model: model != 0,
        state: (false, false),
    };
    app.run()
}
