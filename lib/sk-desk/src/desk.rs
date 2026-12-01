//! `desktop`'s decisions in one place (docs/12 sections 8.6, 8.7 and 9.3):
//! the keyboard's bytes and what `permd` says go in, and what `desktop` must
//! do comes out. The program around it reads, sends and draws, and decides
//! nothing.
//!
//! Every key event is taken to its end before the next is looked at: when
//! one changes what is in front or opens a sheet, the next goes to the new
//! place.

use core::fmt;

use sk_ui::Rect;
use stillkey_abi::action;
use stillkey_abi::msg::{OUTCOME_GRANTED, OUTCOME_NO_FILE};

use crate::copies::Copies;
use crate::keys::{Decoder, KeyEvent};
use crate::launcher::{Act, Front, Launcher};
use crate::layout::LAUNCHER_ROWS;
use crate::prompt::{Focus, How, Kind, Open, Path, Prompt, Request, Strip};
use crate::route::{Place, Route, Router};

/// How long the result strip is shown.
pub const STRIP_MS: u64 = 4000;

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

/// What a program reaches, as the text copy says it.
struct Access {
    system: bool,
    files: u32,
}

impl fmt::Display for Access {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.system, self.files) {
            (true, _) => f.write_str("system"),
            (false, 0) => f.write_str("none"),
            (false, files) => write!(f, "files:{files}"),
        }
    }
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

    /// A number that changes whenever the sheet, its focus or the strip
    /// does.
    pub const fn stamp(&self) -> u32 {
        self.prompt.stamp().wrapping_add(self.strips)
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
        self.settle(before);
        effect
    }

    /// A press that reached the open sheet.
    fn sheet_key(&mut self, key: u32) -> Option<Effect> {
        let (request, allow) = self.prompt.key(key)?;
        if !allow {
            self.show_strip(Kind::Denied, request.registry, request.path);
        }
        Some(Effect::Answer { request_id: request.id, allow })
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

    /// `permd` took a request back. In the place of a result it says that
    /// what was allowed could not be granted.
    pub fn cancel(&mut self, id: u64) {
        let before = self.launcher.front();
        if let Some(request) = self.prompt.cancel(id) {
            self.show_strip(Kind::Failed, request.registry, request.path);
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
            self.show_strip(Kind::Failed, request.registry, request.path);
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
    }

    /// When [`Desk::tick`] has something to do next.
    pub fn wake(&self) -> Option<u64> {
        let strip = self.strip.map(|shown| shown.until);
        match (self.router.guard_end(), strip) {
            (Some(guard), Some(strip)) => Some(guard.min(strip)),
            (guard, strip) => guard.or(strip),
        }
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
                let access = Access { system: view.row.system, files: view.files };
                copies.state(
                    SLOT_ROW + index,
                    format_args!(
                        "SK:DESKTOP:ROW i={index} id={} name={} access={access} state={}",
                        view.id,
                        view.row.process,
                        view.state.word()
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
                    "SK:DESKTOP:BAR band={band} running={} grants={} crashes={} asking={} debug={} app={app}",
                    launcher.running(),
                    bar.grants,
                    bar.crashes,
                    self.prompt.asking(),
                    u32::from(bar.debug)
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
            if !known {
                copies.event(format_args!(
                    "SK:DESKTOP:PROMPT app={} path={} action={}",
                    self.process_of(request.registry),
                    request.path.as_str(),
                    action::name(request.action).unwrap_or("-")
                ));
            }
            if self.reported_sheet.is_none_or(|reported| reported.2 != open.focus) {
                let at = self.sheet;
                copies.event(format_args!(
                    "SK:DESKTOP:SHEET request={} pid={} x={} y={} w={} h={} focus={}",
                    request.id,
                    request.pid,
                    at.x,
                    at.y,
                    at.w,
                    at.h,
                    open.focus.word()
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
