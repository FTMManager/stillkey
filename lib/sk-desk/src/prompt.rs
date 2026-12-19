//! The requests that wait for a person, and the sheet that asks about one of
//! them (docs/12 section 9.3, docs/05 section 3.3).
//!
//! `permd` asks, and only a key that reaches the open sheet answers. A
//! request is kept from its `Ask` until its end is known: a Deny, a
//! `Cancel`, or after an Allow what `permd` made of it.

use sk_ui::buf::Buf;
use stillkey_abi::action;
use stillkey_abi::keys::{ENTER, ESC, LEFT, RIGHT, SPACE, TAB};
use stillkey_abi::path::{PATH_MAX as NAME_MAX, check};

/// How many requests can be kept. `init` has that many children, and
/// `permd` keeps one request for each.
pub const REQUESTS_MAX: usize = 16;
/// The longest path of a request: the `/` and a name of the boot filesystem.
pub const PATH_MAX: usize = NAME_MAX + 1;

/// The path of a request.
pub type Path = Buf<PATH_MAX>;

/// A request as `permd` sent it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub id: u64,
    /// The PID of the program that asks.
    pub pid: u64,
    /// Its registry id.
    pub registry: u32,
    pub action: u32,
    pub path: Path,
}

const NO_REQUEST: Request = Request { id: 0, pid: 0, registry: 0, action: 0, path: Buf::new() };

impl Request {
    /// The request of an `Ask`. `None` for one a sheet could not show whole
    /// and as it is: an action without a word or one whose target is an app,
    /// or a path that is not a `/` and a well-formed name.
    pub fn of(id: u64, pid: u64, registry: u32, action: u32, path: &[u8]) -> Option<Request> {
        action::name(action).filter(|_| !action::over_app(action))?;
        check(path.strip_prefix(b"/")?).ok()?;
        let mut text = Path::new();
        let whole = text.push_str(core::str::from_utf8(path).ok()?);
        whole.then_some(Request { id, pid, registry, action, path: text })
    }
}

/// The button of a sheet that has the focus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Deny,
    Allow,
}

impl Focus {
    /// The word of the text copy.
    pub const fn word(self) -> &'static str {
        match self {
            Focus::Deny => "deny",
            Focus::Allow => "allow",
        }
    }
}

/// How a sheet left the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    Allow,
    Deny,
    /// `permd` took the request back, or the channel it came from is gone.
    Cancel,
    /// Its app is not in front any more; the request waits.
    Covered,
}

impl How {
    /// The word of the text copy.
    pub const fn word(self) -> &'static str {
        match self {
            How::Allow => "allow",
            How::Deny => "deny",
            How::Cancel => "cancel",
            How::Covered => "covered",
        }
    }
}

/// How a request or a start ended, as the result strip tells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Allowed,
    Denied,
    /// It was allowed, and there is no such file.
    NoFile,
    /// It was allowed and `permd` could not grant it, or a window could not
    /// be made.
    Failed,
    /// `init` could not start the program.
    StartFailed,
}

impl Kind {
    /// The word of the text copy.
    pub const fn word(self) -> &'static str {
        match self {
            Kind::Allowed => "allowed",
            Kind::Denied => "denied",
            Kind::NoFile => "no-file",
            Kind::Failed => "failed",
            Kind::StartFailed => "start-failed",
        }
    }
}

/// What the result strip says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Strip {
    pub kind: Kind,
    /// The registry id of the program it is about.
    pub registry: u32,
    /// The path of the request; empty when the strip is about no path.
    pub path: Path,
}

/// The sheet that is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Open {
    /// A number each appearance of a sheet has for itself.
    pub serial: u32,
    pub request: Request,
    pub focus: Focus,
}

#[derive(Clone, Copy)]
struct Slot {
    request: Request,
    /// It was answered with Allow, and what `permd` made of it is not known
    /// yet.
    allowed: bool,
}

pub struct Prompt {
    /// In the order the requests came.
    slots: [Slot; REQUESTS_MAX],
    count: usize,
    open: Option<Open>,
    /// The sheet that left the screen last and was not taken yet.
    closed: Option<(u32, How)>,
    serial: u32,
    stamp: u32,
}

impl Default for Prompt {
    fn default() -> Prompt {
        Prompt::new()
    }
}

impl Prompt {
    pub const fn new() -> Prompt {
        Prompt {
            slots: [Slot { request: NO_REQUEST, allowed: false }; REQUESTS_MAX],
            count: 0,
            open: None,
            closed: None,
            serial: 0,
            stamp: 0,
        }
    }

    /// A number that changes whenever the sheet or its focus does.
    pub const fn stamp(&self) -> u32 {
        self.stamp
    }

    fn touch(&mut self) {
        self.stamp = self.stamp.wrapping_add(1);
    }

    fn slots(&self) -> &[Slot] {
        &self.slots[..self.count]
    }

    fn slot_of(&self, id: u64) -> Option<usize> {
        self.slots().iter().position(|slot| slot.request.id == id)
    }

    fn remove(&mut self, at: usize) -> Slot {
        let slot = self.slots[at];
        self.slots.copy_within(at + 1..self.count, at);
        self.count -= 1;
        slot
    }

    /// Takes the open sheet off the screen.
    fn close(&mut self, how: How) -> Option<Open> {
        let open = self.open.take()?;
        self.closed = Some((open.serial, how));
        self.touch();
        Some(open)
    }

    /// `permd` asks. `false`, and the request is to be answered with Deny at
    /// once, when there is no room for it or its number is known already;
    /// the request that had the number is then forgotten.
    pub fn ask(&mut self, request: Request) -> bool {
        if self.slot_of(request.id).is_some() {
            self.cancel(request.id);
            return false;
        }
        if self.count == REQUESTS_MAX {
            return false;
        }
        self.slots[self.count] = Slot { request, allowed: false };
        self.count += 1;
        true
    }

    /// `permd` took the request back: its sheet closes, and it is forgotten.
    /// Gives the request when it had been allowed, so that its result is now
    /// a failure.
    pub fn cancel(&mut self, id: u64) -> Option<Request> {
        if self.open.is_some_and(|open| open.request.id == id) {
            self.close(How::Cancel);
        }
        let slot = self.remove(self.slot_of(id)?);
        slot.allowed.then_some(slot.request)
    }

    /// `permd` says what became of a request that was allowed. `None` for
    /// any other request, and nothing changes.
    pub fn outcome(&mut self, id: u64) -> Option<Request> {
        let at = self.slot_of(id).filter(|&at| self.slots[at].allowed)?;
        Some(self.remove(at).request)
    }

    /// The channel the requests came from is gone: the sheet closes and
    /// every request is forgotten. Gives the newest request that had been
    /// allowed and has no result.
    pub fn reset(&mut self) -> Option<Request> {
        self.close(How::Cancel);
        let allowed = self.slots().iter().rev().find(|slot| slot.allowed).map(|slot| slot.request);
        self.count = 0;
        allowed
    }

    /// Opens the sheet of the oldest request of the program `pid` that
    /// waits, with the focus on Deny. `false`, and nothing changes, while a
    /// sheet is open or when the program has no such request.
    pub fn show(&mut self, pid: u64) -> bool {
        if self.open.is_some() {
            return false;
        }
        let waiting = self.slots().iter().find(|slot| !slot.allowed && slot.request.pid == pid);
        let Some(request) = waiting.map(|slot| slot.request) else {
            return false;
        };
        self.serial = self.serial.wrapping_add(1);
        self.open = Some(Open { serial: self.serial, request, focus: Focus::Deny });
        self.touch();
        true
    }

    /// The sheet leaves the screen without an answer, and its request waits.
    pub fn cover(&mut self) {
        self.close(How::Covered);
    }

    /// A press that reached the open sheet. An answer gives the request and
    /// whether it is allowed; the sheet is then closed.
    pub fn key(&mut self, key: u32) -> Option<(Request, bool)> {
        let open = self.open?;
        let focus = match key {
            LEFT => Focus::Deny,
            RIGHT => Focus::Allow,
            TAB if open.focus == Focus::Deny => Focus::Allow,
            TAB => Focus::Deny,
            ENTER | SPACE => return self.answer(open.focus == Focus::Allow),
            ESC => return self.answer(false),
            _ => return None,
        };
        if focus != open.focus {
            self.open = Some(Open { focus, ..open });
            self.touch();
        }
        None
    }

    fn answer(&mut self, allow: bool) -> Option<(Request, bool)> {
        let open = self.close(if allow { How::Allow } else { How::Deny })?;
        let at = self.slot_of(open.request.id)?;
        if allow {
            self.slots[at].allowed = true;
        } else {
            self.remove(at);
        }
        Some((open.request, allow))
    }

    /// The sheet that is open.
    pub const fn open(&self) -> Option<Open> {
        self.open
    }

    /// The sheet that left the screen since this was asked last: its number
    /// and how it left.
    pub fn take_closed(&mut self) -> Option<(u32, How)> {
        self.closed.take()
    }

    /// How many requests wait for an answer, the open one among them.
    pub fn asking(&self) -> u32 {
        self.slots().iter().filter(|slot| !slot.allowed).count() as u32
    }

    /// How many requests of the program `pid` wait for an answer.
    pub fn waiting_of(&self, pid: u64) -> u32 {
        self.slots().iter().filter(|slot| !slot.allowed && slot.request.pid == pid).count() as u32
    }
}
