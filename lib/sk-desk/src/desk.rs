//! `desktop`'s decisions in one place (docs/12 sections 8.6, 8.7 and 9.3):
//! the keyboard's bytes go in, and what `desktop` must do comes out. The
//! program around it reads, sends and draws, and decides nothing.
//!
//! Every key event is taken to its end before the next is looked at: when
//! one changes what is in front, the next goes to the new place.

use core::fmt;

use crate::copies::Copies;
use crate::keys::{Decoder, KeyEvent};
use crate::launcher::{Act, Front, Launcher};
use crate::layout::LAUNCHER_ROWS;
use crate::route::{Place, Route, Router};

/// What `desktop` must do after a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Ask `init` to start the program of this registry id.
    Start(u32),
    /// Send the event to the program of this PID as a `Key` message.
    Key(u64, KeyEvent),
    /// Contrast+ was switched: draw everything again and tell the programs.
    Theme,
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

pub struct Desk {
    decoder: Decoder,
    router: Router,
    launcher: Launcher,
    contrast: bool,
    /// What the last `FRONT` line said, and the theme of the last `THEME`
    /// line or of the start.
    reported_front: Option<Front>,
    reported_contrast: bool,
}

impl Desk {
    /// The desk of a start with or without Contrast+.
    pub const fn new(contrast: bool) -> Desk {
        Desk {
            decoder: Decoder::new(),
            router: Router::new(),
            launcher: Launcher::new(),
            contrast,
            reported_front: None,
            reported_contrast: contrast,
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

    /// Where the keys that are not reserved go now.
    fn place(&self) -> Place {
        match self.launcher.front() {
            Front::Launcher => Place::Launcher,
            Front::App(pid) => Place::Program(pid),
            // Without a Workbench the launcher is in front.
            Front::Workbench => self.launcher.workbench().map_or(Place::Launcher, Place::Program),
        }
    }

    /// After anything that can change what is in front.
    fn settle(&mut self, before: Front) {
        if self.launcher.front() != before {
            self.router.forget();
        }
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
            Route::None | Route::Sheet(_) => None,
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

    // ---- What `init` and the programs say -------------------------------

    /// `init` names a program (`Launcher::entry`).
    pub fn entry(&mut self, id: u32, row: u32) -> bool {
        self.launcher.entry(id, row)
    }

    /// A program has a window (`Launcher::client`). `false`: there is no
    /// tile for it, and its window channel is to be closed.
    pub fn client(&mut self, pid: u64, id: u32) -> bool {
        let before = self.launcher.front();
        let taken = self.launcher.client(pid, id, false);
        self.settle(before);
        taken
    }

    /// `init` could not start a program.
    pub fn start_failed(&mut self, id: u32) {
        self.launcher.start_failed(id);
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

    // ---- The text copies -------------------------------------------------

    /// The process name of the program `pid`, as the lines have it.
    pub fn name_of(&self, pid: u64) -> &'static str {
        let row = self.launcher.tile_of(pid).and_then(|tile| self.launcher.registry(tile.id));
        row.map_or("unknown", |row| row.process)
    }

    /// Queues the lines of the frame that is on the screen now, in the
    /// order of docs/12 section 8.7. `shown` is the newest `Present` of the
    /// program in front that the frame shows: its PID and its number.
    pub fn report(&mut self, bar: &Bar, shown: Option<(u64, u32)>, copies: &mut Copies) {
        let launcher = &self.launcher;
        let front = launcher.front();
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
            copies.state(
                SLOT_BAR,
                format_args!(
                    "SK:DESKTOP:BAR band=normal running={} grants={} crashes={} asking={} debug={} app=-",
                    launcher.running(),
                    bar.grants,
                    bar.crashes,
                    launcher.asking(),
                    u32::from(bar.debug)
                ),
            );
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
