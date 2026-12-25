//! `desktop`'s decisions in one place (docs/12 sections 8.6, 8.7 and 9.3,
//! docs/13 sections 8.5 to 8.7): the keyboard's bytes and what `permd` says
//! go in, and what `desktop` must do comes out. The program around it reads,
//! sends and draws, and decides nothing.
//!
//! Every key event is taken to its end before the next is looked at: when
//! one changes what is in front or opens a sheet, the next goes to the new
//! place.

use core::fmt;

use sk_ui::Rect;
use stillkey_abi::action;
use stillkey_abi::assist::{LINES_MAX, Lines};
use stillkey_abi::launcher::{REGISTRY, delegable, row as registry_row};
use stillkey_abi::msg::{OUTCOME_GRANTED, OUTCOME_NO_FILE};

use crate::control::{Mark, Seen};
use crate::copies::Copies;
use crate::keys::{Decoder, KeyEvent};
use crate::launcher::{Act, Front, Launcher};
use crate::layout::LAUNCHER_ROWS;
use crate::prompt::{
    ACCESS_MAX, Focus, Held, How, Kind, NO_ROW, Open, Path, Prompt, ROWS_SHOWN, Request, Row, Sheet, Strip, Target,
};
use crate::route::{Place, Route, Router};

/// How long the result strip is shown.
pub const STRIP_MS: u64 = 4000;
/// How long the top bar says how many grants hands off ended.
pub const HANDS_OFF_MS: u64 = 2000;
/// How many `HANDSOFF` lines can wait for the next frame.
const OWED_MAX: usize = 4;

/// What `desktop` must do after a key or a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Ask `init` to start the program of this registry id.
    Start(u32),
    /// Send the event to the program of this PID as a `Key` message.
    Key(u64, KeyEvent),
    /// Contrast+ was switched: draw everything again and tell the programs.
    Theme,
    /// Answer `permd`'s request of this number.
    Answer { request_id: u64, allow: bool },
    /// Answer `permd`'s list of this number: a bit for each row that is
    /// allowed. The rows are [`Desk::rows_of`] until the result is known.
    AnswerList { request_id: u64, allow: u8 },
    /// `F8` before an Outside program: read what the program of this PID
    /// holds, then call [`Desk::access`].
    Access(u64),
    /// Allow on the access sheet of the program of this PID: give it
    /// [`Desk::given`] and take [`Desk::taken`].
    Given(u64),
    /// `F10`: close every control channel and tell `permd`.
    HandsOff,
}

/// What the top bar shows that `desktop` reads from the kernel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bar {
    /// The grants that are active.
    pub grants: u32,
    /// The crashes since the boot.
    pub crashes: u32,
    /// `debug=registers` was given.
    pub debug: bool,
    /// The whole seconds since the boot.
    pub up_s: u64,
}

/// The lines that are compared with the last of their kind
/// (`Copies::state`): the launcher's, the bar's, and one for each row.
const SLOT_LAUNCHER: usize = 0;
const SLOT_BAR: usize = 1;
const SLOT_ROW: usize = 2;

/// What a program reaches, as the text copy says it. Of an Outside
/// program every grant counts, whatever it is over.
struct Access {
    system: bool,
    outside: bool,
    count: u32,
}

impl fmt::Display for Access {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.system, self.outside, self.count) {
            (true, _, _) => f.write_str("system"),
            (false, _, 0) => f.write_str("none"),
            (false, true, grants) => write!(f, "grants:{grants}"),
            (false, false, files) => write!(f, "files:{files}"),
        }
    }
}

/// The apps the mark of the top bar names, as the `BAR` line says them:
/// nothing without one, else ` controls=<name>[,<name>][+<n>]`.
struct Marked(Mark);

impl fmt::Display for Marked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Mark { rows, shown, more } = self.0;
        for (at, row) in rows.iter().take(shown).enumerate() {
            let name = registry_row(*row).map_or("unknown", |row| row.process);
            write!(f, "{}{name}", if at == 0 { " controls=" } else { "," })?;
        }
        if shown > 0 && more > 0 {
            write!(f, "+{more}")?;
        }
        Ok(())
    }
}

/// What hands off ended, as the top bar says it.
#[derive(Clone, Copy)]
struct Notice {
    grants: u32,
    /// When it leaves.
    until: u64,
}

/// How the strip says that what was allowed could not be granted. A list
/// is a request without an action of its own.
fn failed(request: &Request) -> Kind {
    if request.action == 0 { Kind::NotAll } else { Kind::Failed }
}

/// The strip that is shown.
#[derive(Clone, Copy)]
struct Shown {
    strip: Strip,
    /// When it leaves.
    until: u64,
    /// A number each strip has for itself.
    serial: u32,
}

pub struct Desk {
    decoder: Decoder,
    router: Router,
    launcher: Launcher,
    prompt: Prompt,
    contrast: bool,
    /// The time of the turn, for the strip.
    clock: u64,
    strip: Option<Shown>,
    strips: u32,
    /// Where the layout has the sheet.
    sheet: Rect,
    /// What the last `FRONT` line said, and the theme of the last `THEME`
    /// line or of the start.
    reported_front: Option<Front>,
    reported_contrast: bool,
    /// The sheet of the frame that was reported last: its number, its
    /// request and its focus.
    reported_sheet: Option<(u32, u64, Focus)>,
    /// How that sheet left the screen since.
    left: Option<How>,
    /// The number of the strip that had its line.
    reported_strip: Option<u32>,
    /// What hands off ended, while the bar says it.
    notice: Option<Notice>,
    /// The counts of the `HANDSOFF` lines the next frame owes.
    owed: [u32; OWED_MAX],
    owed_count: usize,
    /// The apps that can be acted on through a control channel now.
    mark: Mark,
    /// A number that changes with the notice and the mark.
    changes: u32,
    /// What the last `LINE` of each row of the open sheet said: 0 for a
    /// row that is not on the screen, 1 for no tick, 2 for a tick.
    lined: [u8; ACCESS_MAX],
}

impl Desk {
    /// The desk of a start with or without Contrast+.
    pub const fn new(contrast: bool) -> Desk {
        Desk {
            decoder: Decoder::new(),
            router: Router::new(),
            launcher: Launcher::new(),
            prompt: Prompt::new(),
            contrast,
            clock: 0,
            strip: None,
            strips: 0,
            sheet: Rect::new(0, 0, 0, 0),
            reported_front: None,
            reported_contrast: contrast,
            reported_sheet: None,
            left: None,
            reported_strip: None,
            notice: None,
            owed: [0; OWED_MAX],
            owed_count: 0,
            mark: Mark { rows: [0; 2], shown: 0, more: 0 },
            changes: 0,
            lined: [0; ACCESS_MAX],
        }
    }

    pub const fn launcher(&self) -> &Launcher {
        &self.launcher
    }

    pub const fn front(&self) -> Front {
        self.launcher.front()
    }

    /// Whether Contrast+ is on.
    pub const fn contrast(&self) -> bool {
        self.contrast
    }

    /// The sheet that is open. Its app is the one in front.
    pub const fn sheet(&self) -> Option<Open> {
        self.prompt.open()
    }

    /// The result strip that is shown.
    pub fn strip(&self) -> Option<Strip> {
        self.strip.map(|shown| shown.strip)
    }

    /// How many requests wait for an answer.
    pub fn asking(&self) -> u32 {
        self.prompt.asking()
    }

    /// The rows of the list sheet or the access sheet that is open, with
    /// their ticks as they are now.
    pub fn rows(&self) -> &[Row] {
        self.prompt.rows()
    }

    /// The first row of the open sheet that is on the screen.
    pub const fn first(&self) -> usize {
        self.prompt.first()
    }

    /// The rows of the list `id` for as long as it is kept; once it was
    /// allowed, with the ticks of the answer.
    pub fn rows_of(&self, id: u64) -> &[Row] {
        self.prompt.rows_of(id)
    }

    /// The PID and the registry id of the program whose request has the
    /// number `id`, until the result of the request is known: the program
    /// the control channels of an allowed list are made for.
    pub fn asker_of(&self, id: u64) -> Option<(u64, u32)> {
        self.prompt.asker_of(id)
    }

    /// After [`Effect::Given`]: the rows to give.
    pub fn given(&self) -> impl Iterator<Item = Row> + '_ {
        self.prompt.given()
    }

    /// After [`Effect::Given`]: the grants to take.
    pub fn taken(&self) -> impl Iterator<Item = u64> + '_ {
        self.prompt.taken()
    }

    /// `desktop` has read `given` and `taken`: the request that waited behind
    /// the access sheet may be shown now.
    pub fn given_read(&mut self) {
        self.settle(self.launcher.front());
    }

    /// How many grants hands off ended, while the bar says it.
    pub fn notice(&self) -> Option<u32> {
        self.notice.map(|notice| notice.grants)
    }

    /// The apps the bar names as ones that can be acted on.
    pub const fn mark(&self) -> Mark {
        self.mark
    }

    /// A number that changes whenever the sheet, its focus or its ticks,
    /// the strip, the notice or the mark does.
    pub const fn stamp(&self) -> u32 {
        self.prompt.stamp().wrapping_add(self.strips).wrapping_add(self.changes)
    }

    /// Where the layout has the sheet, for the text copy.
    pub fn set_sheet(&mut self, rect: Rect) {
        self.sheet = rect;
    }

    /// Where the keys that are not reserved go now.
    fn place(&self) -> Place {
        if self.prompt.open().is_some() {
            return Place::Sheet;
        }
        match self.launcher.front() {
            Front::Launcher => Place::Launcher,
            Front::App(pid) => Place::Program(pid),
            // Without a Workbench the launcher is in front.
            Front::Workbench => self.launcher.workbench().map_or(Place::Launcher, Place::Program),
        }
    }

    /// Notes the sheet that left the screen, if one did.
    fn closed(&mut self) {
        if let Some((serial, how)) = self.prompt.take_closed() {
            self.router.sheet_closed();
            if self.reported_sheet.is_some_and(|reported| reported.0 == serial) {
                self.left = Some(how);
            }
        }
    }

    /// After anything that can change what is in front or what waits. A
    /// sheet stays only while its app is in front, and the oldest request of
    /// the app in front that waits is shown when no sheet is.
    fn settle(&mut self, before: Front) {
        self.closed();
        let front = self.launcher.front();
        if front != before {
            self.router.forget();
            // The Workbench is where a grant is taken back: the strip that
            // says what an app can read must not say it still when the
            // person returns.
            if front == Front::Workbench && self.strip.is_some_and(|shown| shown.strip.kind == Kind::Allowed) {
                self.strip = None;
                self.strips = self.strips.wrapping_add(1);
            }
        }
        if self.prompt.open().is_some_and(|open| front != Front::App(open.request.pid)) {
            self.prompt.cover();
            self.closed();
        }
        if let Front::App(pid) = front
            && self.prompt.show(pid)
        {
            self.router.sheet_shown();
        }
        for at in 0..self.launcher.tiles().len() {
            let pid = self.launcher.tiles()[at].pid;
            self.launcher.set_asking(pid, self.prompt.waiting_of(pid));
        }
    }

    fn show_strip(&mut self, kind: Kind, registry: u32, path: Path) {
        // Under the Workbench no strip begins to say what an app can read:
        // `settle` says why.
        if kind == Kind::Allowed && self.launcher.front() == Front::Workbench {
            return;
        }
        self.strips = self.strips.wrapping_add(1);
        let strip = Strip { kind, registry, path };
        self.strip = Some(Shown { strip, until: self.clock.saturating_add(STRIP_MS), serial: self.strips });
    }

    /// One byte of the keyboard.
    pub fn byte(&mut self, byte: u8) -> Option<Effect> {
        let event = self.decoder.take(byte)?;
        self.key(event)
    }

    /// One key event.
    pub fn key(&mut self, event: KeyEvent) -> Option<Effect> {
        let before = self.launcher.front();
        let effect = match self.router.key(event, self.place()) {
            Route::None => None,
            Route::Sheet(event) => self.sheet_key(event.key),
            Route::Contrast => {
                self.contrast = !self.contrast;
                Some(Effect::Theme)
            }
            Route::Workbench => {
                self.launcher.show_workbench();
                None
            }
            Route::Launcher => {
                self.launcher.show_launcher();
                None
            }
            Route::NextApp => {
                self.launcher.next_app();
                None
            }
            Route::HandsOff => {
                // `permd` refuses the lists that wait when it is told: no
                // answer goes for them, and no strip says they were denied.
                self.prompt.hands_off();
                Some(Effect::HandsOff)
            }
            Route::Access => match before {
                Front::App(pid) if self.outside(pid) => Some(Effect::Access(pid)),
                _ => None,
            },
            Route::Launch(event) => match self.launcher.key(event) {
                Act::None => None,
                Act::Start(id) => Some(Effect::Start(id)),
                Act::Workbench => {
                    self.launcher.show_workbench();
                    None
                }
            },
            Route::Program(pid, event) => Some(Effect::Key(pid, event)),
        };
        // What was applied on the access sheet stands in its rows, and the
        // sheet of a request that waits would take their place: `given_read`
        // goes on from here.
        if !matches!(effect, Some(Effect::Given(_))) {
            self.settle(before);
        }
        effect
    }

    /// A press that reached the open sheet.
    fn sheet_key(&mut self, key: u32) -> Option<Effect> {
        let sheet = self.prompt.open()?.sheet;
        let (request, allow) = self.prompt.key(key)?;
        match sheet {
            Sheet::File => {
                if !allow {
                    self.show_strip(Kind::Denied, request.registry, request.path);
                }
                Some(Effect::Answer { request_id: request.id, allow })
            }
            Sheet::List => {
                let bits = self.prompt.allowed(request.id);
                if bits == 0 {
                    self.show_strip(Kind::Denied, request.registry, Path::new());
                }
                Some(Effect::AnswerList { request_id: request.id, allow: bits })
            }
            // What became of it is in the Workbench and on the next sheet.
            Sheet::Access => allow.then_some(Effect::Given(request.pid)),
        }
    }

    /// Whether the program `pid` talks to a model outside the machine.
    fn outside(&self, pid: u64) -> bool {
        let row = self.launcher.tile_of(pid).and_then(|tile| self.launcher.registry(tile.id));
        row.is_some_and(|row| row.outside)
    }

    // ---- What `init` and the programs say -------------------------------

    /// `init` names a program (`Launcher::entry`).
    pub fn entry(&mut self, id: u32, row: u32) -> bool {
        self.launcher.entry(id, row)
    }

    /// A program has a window (`Launcher::client`). `false`: there is no
    /// tile for it, and its window channel is to be closed.
    pub fn client(&mut self, pid: u64, id: u32) -> bool {
        let before = self.launcher.front();
        let taken = self.launcher.client(pid, id, self.prompt.open().is_some());
        self.settle(before);
        taken
    }

    /// `init` could not start a program.
    pub fn start_failed(&mut self, id: u32) {
        self.launcher.start_failed(id);
        self.show_strip(Kind::StartFailed, id, Path::new());
    }

    /// The program `pid` sent `CreateSurface`: whether it is made a surface
    /// now. It is made one, when it asks first (docs/12 section 8.5).
    pub fn surface_asked(&mut self, pid: u64) -> bool {
        self.launcher.surface_asked(pid)
    }

    /// The surface of the program `pid` was made and could not be sent to
    /// it: the program reads nothing of its window, or has closed it. It
    /// has no surface, as when none could be made, and is made no other:
    /// a program that could ask again could keep `desktop` making surfaces.
    pub fn surface_unsent(&mut self, pid: u64) {
        self.surface_failed(pid);
    }

    /// The program `pid` asked for a surface, and none could be made.
    pub fn surface_failed(&mut self, pid: u64) {
        if let Some(id) = self.launcher.tile_of(pid).map(|tile| tile.id) {
            self.show_strip(Kind::Failed, id, Path::new());
        }
    }

    /// A program's window is gone (`Launcher::gone`).
    pub fn gone(&mut self, pid: u64, crashed: bool) {
        let before = self.launcher.front();
        self.launcher.gone(pid, crashed);
        self.settle(before);
    }

    /// The program `pid` sent `Leave`: only the Workbench may, and only in
    /// front.
    pub fn leave(&mut self, pid: u64) {
        if self.launcher.workbench() == Some(pid) {
            let before = self.launcher.front();
            self.launcher.leave();
            self.settle(before);
        }
    }

    /// How many files the program can read now.
    pub fn set_files(&mut self, pid: u64, files: u32) {
        self.launcher.set_files(pid, files);
    }

    /// The last crash of the program whose process has this name.
    pub fn set_crash(&mut self, process: &[u8], crash: crate::launcher::Crash) {
        self.launcher.set_crash(process, crash);
    }

    // ---- What `permd` says ------------------------------------------------

    /// `permd` asks for an answer. A request that cannot be kept, or that a
    /// sheet could not show whole and as it is, is answered with Deny at
    /// once.
    pub fn ask(&mut self, id: u64, pid: u64, registry: u32, action: u32, path: &[u8]) -> Option<Effect> {
        let before = self.launcher.front();
        let kept = Request::of(id, pid, registry, action, path).is_some_and(|request| self.prompt.ask(request));
        self.settle(before);
        (!kept).then_some(Effect::Answer { request_id: id, allow: false })
    }

    /// `permd` asks with a list (docs/13 section 8.6). A list that cannot
    /// be kept, or that a sheet could not show whole and as it is, is
    /// answered with no row allowed at once: one with a line whose action
    /// has no word, whose app cannot be delegated or was not named by
    /// `init`, or whose path is none.
    pub fn ask_list(&mut self, id: u64, pid: u64, registry: u32, outside: bool, lines: Lines<'_>) -> Option<Effect> {
        let before = self.launcher.front();
        let mut rows = [NO_ROW; LINES_MAX];
        let mut count = 0;
        for line in lines.iter() {
            let row = Row::of(line.action, line.target).filter(|row| match row.target {
                Target::App(app) => self.launcher.id_of_row(app).is_some(),
                Target::File(_) => true,
            });
            let (Some(row), Some(place)) = (row, rows.get_mut(count)) else {
                break;
            };
            *place = row;
            count += 1;
        }
        // A list with a line that is no row is one of no row: the request
        // that had its number is forgotten all the same.
        let whole = count == lines.count() as usize;
        let kept = self.prompt.ask_list(id, pid, registry, outside, if whole { &rows[..count] } else { &[] });
        self.settle(before);
        (!kept).then_some(Effect::AnswerList { request_id: id, allow: 0 })
    }

    /// What the program `pid` holds was read, after [`Effect::Access`]: the
    /// access sheet opens, with the apps that can be delegated and that
    /// `init` named, in the order of the registry. `false`, and nothing
    /// changes, when the program is not Outside or not in front any more,
    /// or when a sheet is open.
    pub fn access(&mut self, pid: u64, held: &[Held]) -> bool {
        if self.launcher.front() != Front::App(pid) || !self.outside(pid) {
            return false;
        }
        let Some(registry) = self.launcher.tile_of(pid).map(|tile| tile.id) else {
            return false;
        };
        let mut apps = [0; REGISTRY.len()];
        let mut count = 0;
        for row in (0..REGISTRY.len() as u32).filter(|&row| delegable(row) && self.launcher.id_of_row(row).is_some()) {
            apps[count] = row;
            count += 1;
        }
        let opened = self.prompt.access(pid, registry, &apps[..count], held);
        if opened {
            self.router.sheet_shown();
        }
        opened
    }

    /// A row that was ticked on the access sheet of the program `pid` could
    /// not be served: `desktop` had no place or no memory for its channel.
    /// The strip says what it says of a list that was not granted whole.
    pub fn unserved(&mut self, pid: u64) {
        if let Some(id) = self.launcher.tile_of(pid).map(|tile| tile.id) {
            self.show_strip(Kind::NotAll, id, Path::new());
        }
    }

    /// `permd` says that hands off is done and how many grants it ended:
    /// the bar says so for [`HANDS_OFF_MS`].
    pub fn hands_off_done(&mut self, grants: u32) {
        self.notice = Some(Notice { grants, until: self.clock.saturating_add(HANDS_OFF_MS) });
        self.changes = self.changes.wrapping_add(1);
        if self.owed_count == OWED_MAX {
            self.owed.copy_within(1.., 0);
            self.owed_count -= 1;
        }
        self.owed[self.owed_count] = grants;
        self.owed_count += 1;
    }

    /// The apps that can be acted on through a control channel now.
    pub fn set_mark(&mut self, mark: Mark) {
        if self.mark != mark {
            self.mark = mark;
            self.changes = self.changes.wrapping_add(1);
        }
    }

    // ---- What the control service asks (docs/13 section 8.5) ----------------

    /// What the control service must know of the app at `row` of the
    /// registry before it answers.
    pub fn seen(&self, row: u32) -> Seen {
        let tile = self.launcher.running_of(row);
        Seen {
            sheet: self.prompt.open().is_some(),
            running: tile.is_some(),
            window: tile.is_some_and(|tile| tile.surface),
        }
    }

    /// The PID of the app at `row` of the registry, while it runs.
    pub fn pid_of(&self, row: u32) -> Option<u64> {
        self.launcher.running_of(row).map(|tile| tile.pid)
    }

    /// A start through a delegation: the start to ask `init` for, when the
    /// app neither runs nor is starting. Its window gets its tile and does
    /// not come to the front.
    pub fn control_start(&mut self, row: u32) -> Option<Effect> {
        self.launcher.quiet_start(row).map(Effect::Start)
    }

    /// `permd` took a request back. In the place of a result it says that
    /// what was allowed could not be granted.
    pub fn cancel(&mut self, id: u64) {
        let before = self.launcher.front();
        if let Some(request) = self.prompt.cancel(id) {
            self.show_strip(failed(&request), request.registry, request.path);
        }
        self.settle(before);
    }

    /// `permd` says what became of a request that was allowed.
    pub fn outcome(&mut self, id: u64, outcome: u32) {
        if let Some(request) = self.prompt.outcome(id) {
            let kind = match outcome {
                OUTCOME_GRANTED => Kind::Allowed,
                OUTCOME_NO_FILE => Kind::NoFile,
                _ => Kind::Failed,
            };
            self.show_strip(kind, request.registry, request.path);
        }
    }

    /// The prompt channel is gone, or `init` sent a new one: an open sheet
    /// closes and every request is forgotten, so that none is answered on a
    /// channel it did not come from.
    pub fn reset(&mut self) {
        let before = self.launcher.front();
        if let Some(request) = self.prompt.reset() {
            self.show_strip(failed(&request), request.registry, request.path);
        }
        self.settle(before);
    }

    // ---- Time -------------------------------------------------------------

    /// The time of the turn that begins.
    pub fn at(&mut self, now_ms: u64) {
        self.clock = now_ms;
    }

    /// After the keys of a turn: the guard ends when its time has passed,
    /// and the strip leaves when its has.
    pub fn tick(&mut self, now_ms: u64, copies: &mut Copies) {
        self.clock = now_ms;
        if let Some(dropped) = self.router.guard_over(now_ms)
            && let Some(open) = self.prompt.open()
        {
            copies.event(format_args!("SK:DESKTOP:GUARD request={} state=off dropped={dropped}", open.request.id));
        }
        if self.strip.is_some_and(|shown| now_ms >= shown.until) {
            self.strip = None;
            self.strips = self.strips.wrapping_add(1);
        }
        if self.notice.is_some_and(|notice| now_ms >= notice.until) {
            self.notice = None;
            self.changes = self.changes.wrapping_add(1);
        }
    }

    /// When [`Desk::tick`] has something to do next.
    pub fn wake(&self) -> Option<u64> {
        let strip = self.strip.map(|shown| shown.until);
        let notice = self.notice.map(|notice| notice.until);
        [self.router.guard_end(), strip, notice].into_iter().flatten().min()
    }

    /// Whether the sheet of the frame that was reported last waits for its
    /// guard to begin: `desktop` then drops what the keyboard has waiting
    /// and calls [`Desk::guard_from`].
    pub fn guard_pending(&self) -> bool {
        let waits = self.router.guarded() && self.router.guard_end().is_none();
        let on_screen = |open: Open| self.reported_sheet.is_some_and(|reported| reported.0 == open.serial);
        waits && self.prompt.open().is_some_and(on_screen)
    }

    /// The sheet's frame is on the screen and the bytes that waited were
    /// taken: the guard's time runs from `now_ms`.
    pub fn guard_from(&mut self, now_ms: u64, copies: &mut Copies) {
        if !self.guard_pending() {
            return;
        }
        self.router.guard_from(now_ms);
        if let Some(open) = self.prompt.open() {
            copies.event(format_args!("SK:DESKTOP:GUARD request={} state=on", open.request.id));
        }
    }

    // ---- The text copies -------------------------------------------------

    /// The process name of the program `pid`, as the lines have it.
    pub fn name_of(&self, pid: u64) -> &'static str {
        let row = self.launcher.tile_of(pid).and_then(|tile| self.launcher.registry(tile.id));
        row.map_or("unknown", |row| row.process)
    }

    /// The process name of the program of a registry id.
    pub fn process_of(&self, registry: u32) -> &'static str {
        self.launcher.registry(registry).map_or("unknown", |row| row.process)
    }

    /// The name a person reads for the program of a registry id.
    pub fn display_of(&self, registry: u32) -> &'static str {
        self.launcher.registry(registry).map_or("App", |row| row.name)
    }

    /// Queues the lines of the frame that is on the screen now, in the
    /// order of docs/12 section 8.7. `shown` is the newest `Present` of the
    /// program in front that the frame shows: its PID and its number.
    pub fn report(&mut self, bar: &Bar, shown: Option<(u64, u32)>, copies: &mut Copies) {
        let launcher = &self.launcher;
        let front = launcher.front();
        let open = self.prompt.open();
        if front == Front::Launcher {
            for index in 0..launcher.rows().min(LAUNCHER_ROWS as usize) {
                let Some(view) = launcher.row(index) else {
                    break;
                };
                let access = Access { system: view.row.system, outside: view.row.outside, count: view.files };
                copies.state(
                    SLOT_ROW + index,
                    format_args!(
                        "SK:DESKTOP:ROW i={index} id={} name={} access={access} state={}{}",
                        view.id,
                        view.row.process,
                        view.state.word(),
                        if view.row.outside { " outside=1" } else { "" }
                    ),
                );
            }
            let focus = match launcher.focus() {
                crate::launcher::Focus::List => "list",
                crate::launcher::Focus::Shelf => "shelf",
            };
            copies.state(
                SLOT_LAUNCHER,
                format_args!(
                    "SK:DESKTOP:LAUNCHER rows={} sel={} focus={focus} details={} filter={}",
                    launcher.rows(),
                    launcher.selected(),
                    u32::from(launcher.details()),
                    launcher.filter().chars().count()
                ),
            );
        }
        if self.reported_front != Some(front) {
            self.reported_front = Some(front);
            match front {
                Front::Launcher => copies.event(format_args!("SK:DESKTOP:FRONT view=launcher pid=0 name=-")),
                Front::App(pid) => {
                    copies.event(format_args!("SK:DESKTOP:FRONT view=app pid={pid} name={}", self.name_of(pid)))
                }
                Front::Workbench => {
                    let pid = launcher.workbench().unwrap_or(0);
                    copies.event(format_args!("SK:DESKTOP:FRONT view=workbench pid={pid} name={}", self.name_of(pid)))
                }
            }
        }
        if front != Front::Workbench {
            // While a sheet is open the bar is the trusted band, and names
            // the app that asks.
            let (band, app) = match open {
                Some(open) => ("trusted", self.process_of(open.request.registry)),
                None => ("normal", "-"),
            };
            copies.state(
                SLOT_BAR,
                format_args!(
                    "SK:DESKTOP:BAR band={band} running={} grants={} crashes={} asking={} debug={} app={app}{}",
                    launcher.running(),
                    bar.grants,
                    bar.crashes,
                    self.prompt.asking(),
                    u32::from(bar.debug),
                    Marked(self.mark)
                ),
            );
        }
        // The sheet that left comes before the one that took its place.
        if let Some((serial, id, _)) = self.reported_sheet
            && open.map(|open| open.serial) != Some(serial)
        {
            let how = self.left.take().unwrap_or(How::Cancel);
            copies.event(format_args!("SK:DESKTOP:CLOSED request={id} how={}", how.word()));
            self.reported_sheet = None;
        }
        if let Some(open) = open {
            let request = open.request;
            let known = self.reported_sheet.is_some_and(|reported| reported.0 == open.serial);
            let rows = self.prompt.rows();
            if !known {
                let app = self.process_of(request.registry);
                match open.sheet {
                    Sheet::File => copies.event(format_args!(
                        "SK:DESKTOP:PROMPT app={app} path={} action={}",
                        request.path.as_str(),
                        action::name(request.action).unwrap_or("-")
                    )),
                    sheet => copies.event(format_args!(
                        "SK:DESKTOP:PROMPT app={app} lines={} outside={}{}",
                        rows.len(),
                        u32::from(open.outside),
                        if sheet == Sheet::Access { " access=1" } else { "" }
                    )),
                }
                self.lined = [0; ACCESS_MAX];
            }
            // A row has its line when it comes on the screen, and when its
            // tick is not what its last line said.
            let first = self.prompt.first();
            for (at, (row, lined)) in rows.iter().zip(&mut self.lined).enumerate() {
                let on_screen = (first..first.saturating_add(ROWS_SHOWN)).contains(&at);
                let now = if on_screen { 1 + u8::from(row.tick) } else { 0 };
                if now != 0 && now != *lined {
                    copies.event(format_args!(
                        "SK:DESKTOP:LINE request={} i={at} action={} target={} tick={}",
                        request.id,
                        action::name(row.action).unwrap_or("-"),
                        row.text(),
                        u32::from(row.tick)
                    ));
                }
                *lined = now;
            }
            if self.reported_sheet.is_none_or(|reported| reported.2 != open.focus) {
                let at = self.sheet;
                copies.event(format_args!(
                    "SK:DESKTOP:SHEET request={} pid={} x={} y={} w={} h={} focus={}",
                    request.id, request.pid, at.x, at.y, at.w, at.h, open.focus
                ));
            }
            self.reported_sheet = Some((open.serial, request.id, open.focus));
        }
        if front != Front::Workbench {
            match self.strip {
                Some(Shown { strip, serial, .. }) if self.reported_strip != Some(serial) => {
                    self.reported_strip = Some(serial);
                    let path = if strip.path.is_empty() { "-" } else { strip.path.as_str() };
                    copies.event(format_args!(
                        "SK:DESKTOP:STRIP kind={} app={} path={path}",
                        strip.kind.word(),
                        self.process_of(strip.registry)
                    ));
                }
                // The strip that had its line is shown no longer.
                None if self.reported_strip.take().is_some() => {
                    copies.event(format_args!("SK:DESKTOP:STRIP kind=none app=- path=-"));
                }
                _ => {}
            }
        }
        // Each hands off has its line, also under the Workbench, which has
        // the whole screen.
        for grants in &self.owed[..core::mem::take(&mut self.owed_count)] {
            copies.event(format_args!("SK:DESKTOP:HANDSOFF grants={grants}"));
        }
        if let Some((pid, seq)) = shown {
            copies.shown(pid, seq);
        }
        if self.reported_contrast != self.contrast {
            self.reported_contrast = self.contrast;
            let theme = if self.contrast { "contrast" } else { "normal" };
            copies.event(format_args!("SK:DESKTOP:THEME theme={theme}"));
        }
    }
}
