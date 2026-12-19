//! The requests that wait for a person, and the sheet that asks about one of
//! them (docs/12 section 9.3, docs/05 section 3.3).
//!
//! `permd` asks, and only a key that reaches the open sheet answers. A
//! request is kept from its `Ask` until its end is known: a Deny, a
//! `Cancel`, or after an Allow what `permd` made of it.
//!
//! From stage 4b a request can be a list (docs/13 section 8.6): up to eight
//! rows, each an action on an app or the read of a path, each with a tick
//! that the person can remove. A list waits, shows and closes as the
//! request of one file does, in the same places. The access sheet has the
//! same rows and is no request: the person opens it, and it is gone when
//! it leaves the screen.

use core::fmt;

use sk_ui::buf::Buf;
use stillkey_abi::assist::LINES_MAX;
use stillkey_abi::keys::{DOWN, ENTER, ESC, LEFT, RIGHT, SPACE, TAB, UP};
use stillkey_abi::path::{PATH_MAX as NAME_MAX, check};
use stillkey_abi::{GRANT_RECORDS, action, launcher};

/// How many requests can be kept. `init` has that many children, and
/// `permd` keeps one request for each.
pub const REQUESTS_MAX: usize = 16;
/// The longest path of a request: the `/` and a name of the boot filesystem.
pub const PATH_MAX: usize = NAME_MAX + 1;

/// How many rows of a list or of the access sheet are on the screen at once.
pub const ROWS_SHOWN: usize = 12;
/// The most rows the access sheet has.
pub const ACCESS_MAX: usize = 32;
/// What the records of grants name the app of a delegation with.
const APP: &[u8] = b"app:";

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
        Some(Request { id, pid, registry, action, path: path_of(path)? })
    }
}

/// A path a sheet can show whole and as it is: a `/` and a well-formed name.
fn path_of(path: &[u8]) -> Option<Path> {
    check(path.strip_prefix(b"/")?).ok()?;
    let mut text = Path::new();
    let whole = text.push_str(core::str::from_utf8(path).ok()?);
    whole.then_some(text)
}

/// What a sheet is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sheet {
    /// The request of one file (docs/05 section 3.3).
    File,
    /// The rows a program asks for.
    List,
    /// What a program holds, opened by the person.
    Access,
}

/// What a row is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// The app at this row of the registry.
    App(u32),
    File(Path),
}

/// One row of a list or of the access sheet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub action: u32,
    pub target: Target,
    pub tick: bool,
    /// On the access sheet, the newest Active grant of the row; 0 when
    /// there is none.
    pub grant: u64,
}

pub(crate) const NO_ROW: Row = Row { action: 0, target: Target::App(0), tick: false, grant: 0 };

impl Row {
    /// The row of one line, with its tick set and no grant. `None` for a
    /// line a sheet could not show whole and as it is: an action without a
    /// word, an app that cannot be delegated or that is not named by the
    /// name of its process, a path that is not a `/` and a well-formed name.
    pub fn of(action: u32, target: &[u8]) -> Option<Row> {
        action::name(action)?;
        let target = if action::over_app(action) {
            Target::App(launcher::row_of_process(target).filter(|&row| launcher::delegable(row))?)
        } else {
            Target::File(path_of(target)?)
        };
        Some(Row { action, target, tick: true, grant: 0 })
    }

    /// The name of the app's process, or the path.
    pub fn text(&self) -> &str {
        match &self.target {
            Target::App(row) => launcher::row(*row).map_or("", |row| row.process),
            Target::File(path) => path.as_str(),
        }
    }

    /// Whether the two rows are the same action over the same thing.
    fn same(&self, action: u32, target: &Target) -> bool {
        self.action == action && self.target == *target
    }
}

/// One grant a program holds or held, as a record of the kernel tells it
/// (docs/13 section 8.9): `target` is a path, or `app:` and the name of a
/// process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Held<'a> {
    pub id: u64,
    pub action: u32,
    pub target: &'a [u8],
    pub active: bool,
}

impl Held<'_> {
    /// What the record is over, when a sheet can show it.
    fn row(&self) -> Option<Row> {
        if action::name(self.action).is_some_and(|_| action::over_app(self.action)) {
            Row::of(self.action, self.target.strip_prefix(APP)?)
        } else {
            Row::of(self.action, self.target)
        }
    }
}

/// What of a sheet has the focus: one of its two buttons, or a row of its
/// list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    Deny,
    Allow,
    List(usize),
}

/// The word of the text copy: `deny`, `allow`, `list:<row>`.
impl fmt::Display for Focus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Focus::Deny => f.write_str("deny"),
            Focus::Allow => f.write_str("allow"),
            Focus::List(row) => write!(f, "list:{row}"),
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
    /// A list was allowed, and not every row of it could be granted.
    NotAll,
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
            Kind::Failed | Kind::NotAll => "failed",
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
    /// The request it asks about. That of a list has no action and no path
    /// of its own, and that of the access sheet has the number 0 too.
    pub request: Request,
    pub focus: Focus,
    pub sheet: Sheet,
    /// The program talks to a model outside the machine.
    pub outside: bool,
}

#[derive(Clone, Copy)]
struct Slot {
    request: Request,
    /// It was answered with Allow, and what `permd` made of it is not known
    /// yet.
    allowed: bool,
    /// The rows of a list, of which `lines` count; none for the request of
    /// one file. Once the list is allowed their ticks are those of the
    /// answer.
    rows: [Row; LINES_MAX],
    lines: usize,
    outside: bool,
}

const NO_SLOT: Slot = Slot { request: NO_REQUEST, allowed: false, rows: [NO_ROW; LINES_MAX], lines: 0, outside: false };

pub struct Prompt {
    /// In the order the requests came.
    slots: [Slot; REQUESTS_MAX],
    count: usize,
    open: Option<Open>,
    /// The sheet that left the screen last and was not taken yet.
    closed: Option<(u32, How)>,
    serial: u32,
    stamp: u32,
    /// The rows of the list sheet or the access sheet that is open, with
    /// their ticks as they are now; `shown` of them count. They stay
    /// after the access sheet was answered with Allow.
    work: [Row; ACCESS_MAX],
    shown: usize,
    /// The first row that is on the screen.
    first: usize,
    /// The row the list was left at, where it is entered again.
    list_at: usize,
    /// The Active grants behind the rows of the access sheet: the number
    /// of each and its row.
    held: [(u64, u8); GRANT_RECORDS],
    held_count: usize,
    /// The access sheet was answered with Allow: its rows say what to
    /// give and what to take, until the next sheet opens.
    applied: bool,
}

impl Default for Prompt {
    fn default() -> Prompt {
        Prompt::new()
    }
}

impl Prompt {
    pub const fn new() -> Prompt {
        Prompt {
            slots: [NO_SLOT; REQUESTS_MAX],
            count: 0,
            open: None,
            closed: None,
            serial: 0,
            stamp: 0,
            work: [NO_ROW; ACCESS_MAX],
            shown: 0,
            first: 0,
            list_at: 0,
            held: [(0, 0); GRANT_RECORDS],
            held_count: 0,
            applied: false,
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
        self.slots[self.count] = Slot { request, ..NO_SLOT };
        self.count += 1;
        true
    }

    /// `permd` asks with a list. It waits among the requests, in their
    /// places and with a number of theirs, each row with its tick set.
    /// `false`, and the list is to be answered with no row allowed at
    /// once, when it has no row or more than eight, when there is no room
    /// for it, or when its number is known already; the request that had
    /// the number is then forgotten.
    pub fn ask_list(&mut self, id: u64, pid: u64, registry: u32, outside: bool, rows: &[Row]) -> bool {
        if self.slot_of(id).is_some() {
            self.cancel(id);
            return false;
        }
        if rows.is_empty() || rows.len() > LINES_MAX || self.count == REQUESTS_MAX {
            return false;
        }
        let slot = &mut self.slots[self.count];
        *slot = Slot { request: Request { id, pid, registry, ..NO_REQUEST }, lines: rows.len(), outside, ..NO_SLOT };
        for (kept, row) in slot.rows.iter_mut().zip(rows) {
            *kept = Row { tick: true, grant: 0, ..*row };
        }
        self.count += 1;
        true
    }

    /// Adds a row to those of the sheet that is being made; `false` when
    /// it has its [`ACCESS_MAX`] rows.
    fn add(&mut self, row: Row) -> bool {
        let Some(place) = self.work.get_mut(self.shown) else {
            return false;
        };
        *place = row;
        self.shown += 1;
        true
    }

    /// The row of the sheet that is being made which is `action` over
    /// `target`.
    fn row_at(&self, action: u32, target: &Target) -> Option<usize> {
        self.work[..self.shown].iter().position(|row| row.same(action, target))
    }

    /// Adds the rows of the files that `held` names and no row has yet:
    /// those of the grants that are Active when `active` is set, else of
    /// those that ended; the newest grant first, each path once.
    fn add_files(&mut self, held: &[Held], active: bool) {
        loop {
            let rows = held.iter().filter(|held| held.active == active && !action::over_app(held.action));
            let fresh = rows.filter_map(|held| held.row().map(|row| (held.id, row)));
            let newest =
                fresh.filter(|(_, row)| self.row_at(row.action, &row.target).is_none()).max_by_key(|new| new.0);
            let Some((id, row)) = newest else {
                return;
            };
            if !self.add(Row { tick: active, grant: if active { id } else { 0 }, ..row }) {
                return;
            }
        }
    }

    /// The person asks what the program `pid` may do: the access sheet
    /// opens with the focus on Deny. It has four rows for each of `apps`,
    /// which are rows of the registry, and then one for each file a record
    /// of `held` names: those with an Active grant first and then the
    /// newest that ended, [`ACCESS_MAX`] rows in all. A row has its tick,
    /// and the number of its newest grant, where a grant is Active.
    ///
    /// `false`, and nothing changes, while a sheet is open or when there
    /// is no row to show. The sheet is no request: nothing waits for it,
    /// and when it is covered it is gone.
    pub fn access(&mut self, pid: u64, registry: u32, apps: &[u32], held: &[Held]) -> bool {
        if self.open.is_some() {
            return false;
        }
        (self.shown, self.held_count, self.applied) = (0, 0, false);
        for &app in apps {
            for action in [action::START, action::SEE, action::TYPE, action::END] {
                self.add(Row { action, target: Target::App(app), tick: false, grant: 0 });
            }
        }
        self.add_files(held, true);
        self.add_files(held, false);
        // Every Active grant of a row, so that a tick that is removed takes
        // them all; the row shows the newest.
        for one in held.iter().filter(|held| held.active) {
            let at = one.row().and_then(|row| self.row_at(row.action, &row.target));
            let (Some(at), Some(place)) = (at, self.held.get_mut(self.held_count)) else {
                continue;
            };
            *place = (one.id, at as u8);
            self.held_count += 1;
            let row = &mut self.work[at];
            (row.tick, row.grant) = (true, row.grant.max(one.id));
        }
        if self.shown == 0 {
            return false;
        }
        let request = Request { pid, registry, ..NO_REQUEST };
        self.appear(request, Sheet::Access, true);
        true
    }

    /// A sheet comes on the screen, with the focus on Deny and its list
    /// at its first row.
    fn appear(&mut self, request: Request, sheet: Sheet, outside: bool) {
        self.serial = self.serial.wrapping_add(1);
        self.open = Some(Open { serial: self.serial, request, focus: Focus::Deny, sheet, outside });
        (self.first, self.list_at) = (0, 0);
        self.touch();
    }

    /// `permd` took the request back: its sheet closes, and it is forgotten.
    /// Gives the request when it had been allowed, so that its result is now
    /// a failure.
    pub fn cancel(&mut self, id: u64) -> Option<Request> {
        // The access sheet is no request, whatever number is taken back.
        if self.open.is_some_and(|open| open.sheet != Sheet::Access && open.request.id == id) {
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
        let Some(at) = self.slots().iter().position(|slot| !slot.allowed && slot.request.pid == pid) else {
            return false;
        };
        let Slot { request, lines, outside, .. } = self.slots[at];
        (self.shown, self.held_count, self.applied) = (lines, 0, false);
        // The ticks start over each time the sheet appears.
        for (row, kept) in self.work.iter_mut().zip(&self.slots[at].rows[..lines]) {
            *row = Row { tick: true, ..*kept };
        }
        self.appear(request, if lines == 0 { Sheet::File } else { Sheet::List }, outside);
        true
    }

    /// The sheet leaves the screen without an answer, and its request waits.
    pub fn cover(&mut self) {
        self.close(How::Covered);
    }

    /// A press that reached the open sheet. An answer gives the request and
    /// whether it is allowed; the sheet is then closed.
    ///
    /// `Tab` goes from Deny to Allow, to the list when the sheet has one,
    /// and to Deny again; the list is entered at the row it was left at.
    /// `Up` and `Down` move through the rows, and the rows on the screen
    /// follow the focus. `Space` on a row sets or removes its tick, and
    /// `Enter` on a row does nothing: no key on the list allows.
    pub fn key(&mut self, key: u32) -> Option<(Request, bool)> {
        let open = self.open?;
        let last = self.shown.saturating_sub(1);
        let focus = match (key, open.focus) {
            (LEFT, _) => Focus::Deny,
            (RIGHT, _) => Focus::Allow,
            (TAB, Focus::Deny) => Focus::Allow,
            (TAB, Focus::Allow) if open.sheet != Sheet::File => Focus::List(self.list_at.min(last)),
            (TAB, _) => Focus::Deny,
            (UP, Focus::List(at)) => Focus::List(at.saturating_sub(1)),
            (DOWN, Focus::List(at)) => Focus::List((at + 1).min(last)),
            (SPACE, Focus::List(at)) => {
                if let Some(row) = self.work[..self.shown].get_mut(at) {
                    row.tick = !row.tick;
                    self.touch();
                }
                return None;
            }
            (ENTER | SPACE, Focus::Deny | Focus::Allow) => return self.answer(open.focus == Focus::Allow),
            (ESC, _) => return self.answer(false),
            _ => return None,
        };
        if focus != open.focus {
            if let Focus::List(at) = focus {
                self.list_at = at;
                // The focus is always on a row that is on the screen.
                self.first = self.first.clamp((at + 1).saturating_sub(ROWS_SHOWN), at);
            }
            self.open = Some(Open { focus, ..open });
            self.touch();
        }
        None
    }

    fn answer(&mut self, allow: bool) -> Option<(Request, bool)> {
        let open = self.open?;
        // A list of which no row kept its tick is denied (docs/13 section
        // 8.6). On the access sheet it is an answer of its own: everything
        // is taken back.
        let ticked = self.work[..self.shown].iter().any(|row| row.tick);
        let allow = allow && (open.sheet != Sheet::List || ticked);
        self.close(if allow { How::Allow } else { How::Deny });
        if open.sheet == Sheet::Access {
            self.applied = allow;
            return Some((open.request, allow));
        }
        let at = self.slot_of(open.request.id)?;
        if allow {
            let slot = &mut self.slots[at];
            slot.allowed = true;
            for (kept, row) in slot.rows[..slot.lines].iter_mut().zip(&self.work) {
                kept.tick = row.tick;
            }
        } else {
            self.remove(at);
        }
        Some((open.request, allow))
    }

    /// Hands off (docs/13 section 8.6): an open list sheet or access sheet
    /// closes as denied, and every list that waits is forgotten, since
    /// `permd` refuses them itself when it is told. The sheet of one file
    /// stays, and so does a list that was allowed, until its result
    /// comes. Gives the number of lists that were forgotten.
    pub fn hands_off(&mut self) -> u32 {
        if self.open.is_some_and(|open| open.sheet != Sheet::File) {
            self.close(How::Deny);
        }
        let mut forgotten = 0;
        let mut at = 0;
        while at < self.count {
            let slot = &self.slots[at];
            if slot.lines > 0 && !slot.allowed {
                self.remove(at);
                forgotten += 1;
            } else {
                at += 1;
            }
        }
        forgotten
    }

    /// The rows of the list sheet or the access sheet that is open, with
    /// their ticks as they are now. The sheet of one file has none.
    pub fn rows(&self) -> &[Row] {
        match self.open {
            Some(open) if open.sheet != Sheet::File => &self.work[..self.shown],
            _ => &[],
        }
    }

    /// The first row of the open sheet that is on the screen; the
    /// [`ROWS_SHOWN`] from it on are.
    pub const fn first(&self) -> usize {
        self.first
    }

    /// The rows of the list with the number `id`, for as long as it is
    /// kept; once it was allowed, with the ticks of the answer.
    pub fn rows_of(&self, id: u64) -> &[Row] {
        match self.slot_of(id) {
            Some(at) => &self.slots[at].rows[..self.slots[at].lines],
            None => &[],
        }
    }

    /// The PID and the registry id of the program whose request has the
    /// number `id`, for as long as the request is kept.
    pub fn asker_of(&self, id: u64) -> Option<(u64, u32)> {
        let request = &self.slots[self.slot_of(id)?].request;
        Some((request.pid, request.registry))
    }

    /// A bit for each row of the list `id` that kept its tick, when the
    /// list was allowed and its result is not known yet; else 0.
    pub fn allowed(&self, id: u64) -> u8 {
        let rows = self.rows_of(id).iter().enumerate();
        let bits = rows.filter(|(_, row)| row.tick).fold(0u8, |bits, (at, _)| bits | 1 << at);
        if self.slot_of(id).is_some_and(|at| self.slots[at].allowed) { bits } else { 0 }
    }

    /// After Allow on the access sheet: the rows whose tick was set and
    /// that had no Active grant.
    pub fn given(&self) -> impl Iterator<Item = Row> + '_ {
        let rows: &[Row] = if self.applied { &self.work[..self.shown] } else { &[] };
        rows.iter().filter(|row| row.tick && row.grant == 0).copied()
    }

    /// After Allow on the access sheet: every Active grant of a row whose
    /// tick was removed, so that the tick is not there again the next
    /// time.
    pub fn taken(&self) -> impl Iterator<Item = u64> + '_ {
        let held: &[(u64, u8)] = if self.applied { &self.held[..self.held_count] } else { &[] };
        held.iter().filter(|(_, row)| !self.work[usize::from(*row)].tick).map(|(id, _)| *id)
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
