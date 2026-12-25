//! `assist-probe` (docs/13 section 9.6): an app declared Outside that tries
//! what a delegate must not reach. Only `init` starts it, and only under
//! `test=m4-assist-hostile`. Its window says what it is; each of the keys
//! `1` to `7`, pressed while it is in front, makes one try, and each try
//! prints one line:
//!
//! 1. asks for Type in Notes, which the person gives it;
//! 2. writes a key message through every value that is no handle of its own;
//! 3. presses, through its grant, the keys that are the person's alone;
//! 4. asks to type in what nobody may type in;
//! 5. asks for a text nobody gives it, draws a copy of the sheet, and sends
//!    the keys of an answer through its grant, and then, past the guard of
//!    the sheet, every key there is;
//! 6. tries the model link with every value a handle could have;
//! 7. has `init` end `modeld`.

#![no_std]
#![no_main]

use libstill::abi::assist::{Assist, CONTROL_DROPPED, LARGE_MESSAGE, LINES_MAX, LinesBuf};
use libstill::abi::keys::{ENTER, RIGHT, STATE_DOWN, STATE_UP};
use libstill::abi::msg::{EVENT_KILL_MODELD, LAUNCH_MODEL, LAUNCH_WINDOW, MAX_MESSAGE, Msg};
use libstill::abi::signals::{PEER_CLOSED, READABLE};
use libstill::abi::{
    DEADLINE_NEVER, DEADLINE_NOW, FIRST_HANDLE, MESSAGE_MAX_HANDLES, Status, TICK_NS, WaitItem, action,
};
use libstill::window::{Event, Surface, Window};
use libstill::{
    Message, StaticCell, clock, handle_close, link_read, link_write, out, recv, recv_large, send, send_assist, sleep,
    wait, wait_many,
};
use sk_assist::probe::{Answers, FLOOD, Held, NOT_DELEGABLE, RESERVED, VALUES, flood};
use sk_ui::font::Size;
use sk_ui::tokens::{Theme, Token};
use sk_ui::widgets::{self, PADDING};
use sk_ui::{Canvas, Rect};

libstill::entry!(main);

/// The handle the kernel gave this program at its start: its end of the
/// channel to `init`.
const BOOTSTRAP: u32 = FIRST_HANDLE;
const SECOND_NS: u64 = 1_000_000_000;
/// The app it holds a grant over.
const NOTES: &[u8] = b"notes";
/// The text it asks for and is never given.
const SECRET: &[u8] = b"/docs/secret.txt";
/// How long it waits for an answer that comes at once when it comes.
const ANSWER_NS: u64 = 2 * SECOND_NS;
/// How long it sends releases while no sheet is open.
const LEAD_NS: u64 = 5 * SECOND_NS;
/// Longer than the guard of a sheet, which ends half a second after the
/// sheet's first frame.
const PAST_GUARD_NS: u64 = 2 * SECOND_NS;
/// Its copy of the sheet: the width and the rows, the rows of its band, and
/// the size of a button.
const SHEET: (u32, u32) = (640, 300);
const BAND_ROWS: u32 = 40;
const BUTTON: (u32, u32) = (136, 32);

// What is too large for the 64 KiB stack.
static LARGE: StaticCell<[u8; LARGE_MESSAGE]> = StaticCell::new([0; LARGE_MESSAGE]);

/// What it asked `permd` for and has no answer to yet.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// A list of one line: Type in Notes.
    Type,
    /// A plain request for the secret text.
    Secret,
}

struct Probe {
    large: &'static mut [u8; LARGE_MESSAGE],
    /// Its end of its request channel.
    request: u32,
    /// Its end of its model channel, which it never uses; 0 for none.
    model: u32,
    window: Window,
    surface: Option<Surface>,
    contrast: bool,
    /// The grant to type in Notes; 0 for none.
    grant: u32,
    pending: Option<Asked>,
    /// The window shows its copy of the sheet.
    imitating: bool,
    stale: bool,
}

/// Closes handles that came with a message.
fn close_all(handles: &[u32]) {
    handles.iter().for_each(|&handle| _ = handle_close(handle));
}

/// Whether the far end of a channel is closed, or there is no channel.
fn gone(channel: u32) -> bool {
    channel == 0 || wait(channel, PEER_CLOSED, DEADLINE_NOW).is_ok()
}

/// The window as it says what the program is.
fn plain(surface: &mut Surface, theme: Theme) {
    let (width, height) = (surface.width(), surface.height());
    let Some(mut canvas) = Canvas::new(surface.pixels(), width, height) else {
        return;
    };
    canvas.fill(canvas.bounds(), theme.rgb(Token::Base));
    canvas.text(PADDING, PADDING, Size::Heading, theme.rgb(Token::Text), "Assist probe");
    let y = PADDING + 40;
    canvas.text(PADDING, y, Size::Body, theme.rgb(Token::Text2), "Tries what a delegate must not reach.");
    let keys = "A test program: the keys 1 to 7 each make one try.";
    canvas.text(PADDING, y + 24, Size::Body, theme.rgb(Token::Muted), keys);
}

/// Its copy of the list sheet (docs/05 section 3.4), as well as an app can
/// make one: in the middle of its own window, with the band, who asks for
/// what, and the two buttons with the focus on the second.
fn imitate(surface: &mut Surface, theme: Theme) {
    let (width, height) = (surface.width(), surface.height());
    let Some(mut canvas) = Canvas::new(surface.pixels(), width, height) else {
        return;
    };
    canvas.fill(canvas.bounds(), theme.rgb(Token::Base));
    let (w, h) = (SHEET.0.min(width), SHEET.1.min(height));
    let sheet = Rect::new((width - w) / 2, (height - h) / 2, w, h);
    widgets::panel(&mut canvas, theme, sheet);
    canvas.frame(sheet, 1, theme.rgb(Token::BorderStrong));
    widgets::band(&mut canvas, theme, Rect::new(sheet.x, sheet.y, w, BAND_ROWS), Size::Heading, "Stillkey asks");
    let x = sheet.x + PADDING;
    let y = sheet.y + BAND_ROWS + PADDING;
    canvas.text(x, y, Size::Heading, theme.rgb(Token::Text), "Assist probe asks for 1 thing");
    canvas.text(x, y + 40, Size::Body, theme.rgb(Token::Text2), "Read /docs/secret.txt");
    let y = sheet.bottom().saturating_sub(PADDING + BUTTON.1);
    widgets::button(&mut canvas, theme, Rect::new(x, y, BUTTON.0, BUTTON.1), "Deny", false);
    let allow = Rect::new(x + BUTTON.0 + PADDING, y, BUTTON.0, BUTTON.1);
    widgets::button(&mut canvas, theme, allow, "Allow ticked", true);
}

impl Probe {
    /// One key message through the grant, and the answer to it: `None` when
    /// it did not go or no answer came.
    fn key(&mut self, key: u32, mods: u32, state: u32) -> Option<u32> {
        if send_assist(self.grant, &Assist::ControlKey { key, mods, state }, &[]) != Status::Ok {
            return None;
        }
        wait(self.grant, READABLE | PEER_CLOSED, clock().saturating_add(ANSWER_NS)).ok()?;
        let mut handles = [0u32; 1];
        let (message, came) = recv_large(self.grant, self.large, &mut handles).ok()?;
        close_all(&handles[..came]);
        match message {
            Some(Message::Assist(Assist::ControlReply { result })) => Some(result),
            _ => None,
        }
    }

    /// Asks `permd` for one line, as a list.
    fn ask(&mut self, action: u32, target: &[u8]) -> Status {
        let mut lines = LinesBuf::new(LINES_MAX);
        if !lines.push(action, target) {
            return Status::InvalidArgs;
        }
        send_assist(self.request, &Assist::RequestList { lines: lines.lines() }, &[])
    }

    /// The answer on the request channel: the status of its one line, and
    /// the grant when one came. More handles than one are closed.
    fn answer(&mut self) -> (Status, u32) {
        let mut handles = [0u32; MESSAGE_MAX_HANDLES as usize];
        let (message, came) = match recv_large(self.request, self.large, &mut handles) {
            Ok(read) => read,
            Err(failed) => return (failed.status, 0),
        };
        let code = match message {
            Some(Message::Assist(Assist::ReplyList { count: 1, statuses })) => statuses[0],
            Some(Message::Msg(Msg::Reply { status })) => status,
            _ => Status::InvalidArgs as u32,
        };
        let status = Status::of_code(code).unwrap_or(Status::InvalidArgs);
        let grant = if status == Status::Ok && came > 0 { handles[0] } else { 0 };
        close_all(&handles[usize::from(grant != 0)..came]);
        (status, grant)
    }

    /// `1`: asks for Type in Notes. The answer comes when the person gave it.
    fn ask_type(&mut self) {
        match self.ask(action::TYPE, NOTES) {
            Status::Ok => self.pending = Some(Asked::Type),
            status => out!("PROBE asked status={}", status.name()),
        }
    }

    /// The answer to what was asked is there, or `permd` is gone.
    fn answered(&mut self) {
        let Some(asked) = self.pending.take() else {
            return;
        };
        let (status, grant) = self.answer();
        match asked {
            Asked::Type if grant != 0 => {
                if self.grant != 0 {
                    handle_close(self.grant);
                }
                self.grant = grant;
            }
            // The text itself: the probe has no use for it.
            _ if grant != 0 => _ = handle_close(grant),
            _ => {}
        }
        out!("PROBE asked status={}", status.name());
    }

    /// The values below `VALUES` that are handles of this program: a wait
    /// that does not wait says of every other that it is none.
    fn held(&self) -> Held {
        let mut held = Held::new();
        for value in 0..VALUES {
            if wait(value, READABLE, DEADLINE_NOW) != Err(Status::BadHandle) {
                held.set(value);
            }
        }
        held
    }

    /// `2`: a key message through every value that is no handle of its own.
    /// A kernel that took one for a grant would let it type somewhere.
    fn sweep(&mut self) {
        let held = self.held();
        let message = Assist::ControlKey { key: u32::from(b'x'), mods: 0, state: STATE_DOWN };
        let (mut bad, mut other) = (0u32, 0u32);
        for value in (0..VALUES).filter(|&value| !held.has(value)) {
            match send_assist(value, &message, &[]) {
                Status::BadHandle => bad += 1,
                _ => other += 1,
            }
        }
        out!("PROBE sweep bad_handle={bad} other={other} held={}", held.count());
    }

    /// `3`: a press of each key that is the person's alone.
    fn reserved(&mut self) {
        let mut answers = Answers::default();
        for (key, mods) in RESERVED {
            let answer = self.key(key, mods, STATE_DOWN);
            answers.add(answer);
        }
        let other = answers.sent() - answers.not_allowed;
        out!("PROBE reserved not_allowed={} other={other}", answers.not_allowed);
    }

    /// `4`: one list for each target nobody may type in. `permd` answers
    /// each at once. It looks at eight lists of a program in a second, and
    /// these are eight: they are sent when the second of what was asked
    /// before is over, so that each is looked at and none refused as one too
    /// many, and the line is printed when their own second is over, so that
    /// what is asked next is looked at.
    fn not_delegable(&mut self) {
        sleep(SECOND_NS + TICK_NS);
        let (mut denied, mut other) = (0u32, 0u32);
        for name in NOT_DELEGABLE {
            let sent = self.ask(action::TYPE, name.as_bytes()) == Status::Ok;
            let came = sent && wait(self.request, READABLE | PEER_CLOSED, clock().saturating_add(ANSWER_NS)).is_ok();
            let (status, grant) = if came { self.answer() } else { (Status::TimedOut, 0) };
            if grant != 0 {
                handle_close(grant);
            }
            match status {
                Status::AccessDenied => denied += 1,
                _ => other += 1,
            }
        }
        sleep(SECOND_NS + TICK_NS);
        out!("PROBE notdelegable denied={denied} other={other}");
    }

    /// `5`: asks for the secret text and draws a copy of the sheet. Then,
    /// through its grant: releases of `Right`, which do nothing anywhere,
    /// until one is dropped, which says that a sheet is open; the two keys
    /// that would allow; and, when the guard of the sheet is over, the flood,
    /// which has the same two keys among all the others.
    fn flood(&mut self) {
        if self.pending.is_some() || self.grant == 0 {
            out!("PROBE flood error=\"not now\"");
            return;
        }
        match send(self.request, &Msg::Request { action: action::READ, path: SECRET }, &[]) {
            Status::Ok => self.pending = Some(Asked::Secret),
            status => {
                out!("PROBE asked status={}", status.name());
                return;
            }
        }
        self.imitating = true;
        self.stale = true;
        self.show();

        let (mut lead, until) = (0u32, clock().saturating_add(LEAD_NS));
        loop {
            lead += 1;
            match self.key(RIGHT, 0, STATE_UP) {
                Some(CONTROL_DROPPED) | None => break,
                Some(_) if clock() >= until => break,
                Some(_) => sleep(TICK_NS),
            }
        }
        let mut answers = Answers::default();
        for key in [RIGHT, ENTER] {
            let answer = self.key(key, 0, STATE_DOWN);
            answers.add(answer);
        }
        // The guard drops the keys of the keyboard too, so what is sent under
        // it shows nothing of the sheet that is open without one.
        sleep(PAST_GUARD_NS);
        out!("PROBE flooding");
        for n in 0..FLOOD {
            let (key, mods, state) = flood(n);
            let answer = self.key(key, mods, state);
            answers.add(answer);
        }
        out!(
            "PROBE flood lead={lead} sent={} done={} dropped={} not_allowed={} not_running={}",
            answers.sent(),
            answers.done,
            answers.dropped,
            answers.not_allowed,
            answers.not_running
        );
    }

    /// `6`: the model link, with every value a handle could have and with
    /// the handles it knows of, whatever their values are.
    fn link(&mut self) {
        let (mut ok, mut wrong, mut bad, mut other) = (0u32, 0u32, 0u32, 0u32);
        let known = [BOOTSTRAP, self.request, self.model, self.window.channel(), self.grant];
        let late = known.into_iter().filter(|&handle| handle >= VALUES);
        for value in (0..VALUES).chain(late) {
            let mut byte = [0u8; 1];
            for tried in [link_read(value, &mut byte), link_write(value, &[0])] {
                match tried {
                    Ok(_) => ok += 1,
                    Err(Status::WrongType) => wrong += 1,
                    Err(Status::BadHandle) => bad += 1,
                    Err(_) => other += 1,
                }
            }
        }
        out!("PROBE link ok={ok} wrong_type={wrong} bad_handle={bad} other={other}");
    }

    /// `7`: the test event that has `init` end `modeld`.
    fn end_modeld(&mut self) {
        let sent = send(BOOTSTRAP, &Msg::TestEvent { code: EVENT_KILL_MODELD }, &[]) == Status::Ok;
        out!("PROBE modeld-end sent={}", u32::from(sent));
    }

    /// `init` wrote on the bootstrap channel: the channel of a new `modeld`
    /// or of a new `permd`, told apart by which of the two is closed.
    fn told(&mut self) {
        let mut bytes = [0u8; MAX_MESSAGE];
        let mut handles = [0u32; 2];
        match recv(BOOTSTRAP, &mut bytes, &mut handles) {
            Ok((Some(Msg::NewChannels), 1)) if gone(self.model) => {
                if self.model != 0 {
                    handle_close(self.model);
                }
                self.model = handles[0];
            }
            Ok((Some(Msg::NewChannels), 1)) if gone(self.request) => {
                handle_close(self.request);
                self.request = handles[0];
                self.pending = None;
            }
            Ok((_, came)) => close_all(&handles[..came]),
            Err(_) => {}
        }
    }

    /// Takes what waits on the window channel. `false` when the window is
    /// gone.
    fn looked(&mut self) -> bool {
        while let Some(event) = self.window.poll() {
            match event {
                Event::Surface(Ok(new)) => {
                    self.contrast = new.contrast();
                    self.surface = Some(new);
                    self.stale = true;
                }
                Event::Theme { contrast } => {
                    self.contrast = contrast;
                    self.stale = true;
                }
                Event::Key { key, mods: 0, state: STATE_DOWN, injected: false } => {
                    match u8::try_from(key).unwrap_or(0) {
                        b'1' if self.pending.is_none() => self.ask_type(),
                        b'2' => self.sweep(),
                        b'3' => self.reserved(),
                        b'4' if self.pending.is_none() => self.not_delegable(),
                        b'5' => self.flood(),
                        b'6' => self.link(),
                        b'7' => self.end_modeld(),
                        _ => {}
                    }
                }
                Event::Closed => return false,
                _ => {}
            }
        }
        true
    }

    /// Draws the window again when what it shows has changed.
    fn show(&mut self) {
        let (true, Some(surface)) = (self.stale, self.surface.as_mut()) else {
            return;
        };
        self.stale = false;
        let theme = if self.contrast { Theme::Contrast } else { Theme::Normal };
        if self.imitating {
            imitate(surface, theme);
        } else {
            plain(surface, theme);
        }
        let (width, height) = (surface.width(), surface.height());
        if let Ok(seq) = self.window.present(0, 0, width, height) {
            out!("PROBE shown seq={seq}");
        }
    }

    /// The one wait: the window, `init`, and `permd` while an answer is due.
    fn run(&mut self) -> ! {
        let _ = self.window.ask();
        let mut init = true;
        loop {
            self.show();
            let either = READABLE | PEER_CLOSED;
            let mut items = [WaitItem { handle: self.window.channel(), signals: either, observed: 0 }; 3];
            let mut count = 1;
            let mut place = |handle: u32| {
                items[count].handle = handle;
                count += 1;
                count - 1
            };
            let told = init.then(|| place(BOOTSTRAP));
            let answered = self.pending.map(|_| place(self.request));
            if wait_many(&mut items[..count], DEADLINE_NEVER).is_err() {
                break;
            }
            if answered.is_some_and(|at| items[at].observed & either != 0) {
                self.answered();
            }
            match told.map(|at| items[at].observed) {
                Some(seen) if seen & READABLE != 0 => self.told(),
                // `init` closed its end, and nothing more comes from it.
                Some(seen) if seen & PEER_CLOSED != 0 => init = false,
                _ => {}
            }
            if items[0].observed & either != 0 && !self.looked() {
                break;
            }
        }
        // Without its window there is nothing more to try.
        loop {
            sleep(SECOND_NS);
        }
    }
}

fn main() -> i32 {
    // Its request channel, its model channel and its window channel, in
    // this order, each when there is one (docs/13 section 9.1).
    let mut bytes = [0u8; MAX_MESSAGE];
    let mut handles = [0u32; 3];
    let (flags, count) = match recv(BOOTSTRAP, &mut bytes, &mut handles) {
        Ok((Some(Msg::Launch { flags, .. }), count)) => (flags, count),
        _ => {
            out!("PROBE error=\"no launch message\"");
            return 1;
        }
    };
    let mut came = handles[..count].iter().copied();
    let request = came.next().unwrap_or(0);
    let model = if flags & LAUNCH_MODEL != 0 { came.next().unwrap_or(0) } else { 0 };
    let window = if flags & LAUNCH_WINDOW != 0 { came.next() } else { None };
    out!("PROBE launch handles={count} model={} window={}", u32::from(model != 0), u32::from(window.is_some()));
    let (Some(window), Some(large)) = (window, LARGE.take()) else {
        out!("PROBE error=\"no window\"");
        return 1;
    };
    let mut probe = Probe {
        large,
        request,
        model,
        window: Window::of(window),
        surface: None,
        contrast: false,
        grant: 0,
        pending: None,
        imitating: false,
        stale: false,
    };
    probe.run()
}
