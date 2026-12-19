//! Where a key event goes (docs/12 section 8.6), and the guard of a sheet
//! (section 9.3).
//!
//! The decoder reports a key that is held as repeats until it is let go,
//! so a press that was dropped cannot act later: only a new press does, and
//! there is none before the release.

use stillkey_abi::keys::{ALT, CTRL, F8, F9, F10, F11, F12, STATE_DOWN, STATE_UP, TAB};

use crate::keys::KeyEvent;

/// How long a sheet takes no key after its frame is on the screen.
pub const GUARD_MS: u64 = 500;
/// How many keys can be down at once and have their release noted.
const KEYS_MAX: usize = 16;

/// Where the keys that are not reserved go now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// A sheet is open.
    Sheet,
    Launcher,
    /// The program of this PID is in front.
    Program(u64),
}

/// What a key event is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// It goes nowhere.
    None,
    /// `Ctrl+F12`: switch Contrast+.
    Contrast,
    /// `F12`: the Workbench comes to the front.
    Workbench,
    /// `F11`: the launcher comes to the front.
    Launcher,
    /// `F9` or `Alt+Tab`: the next app comes to the front.
    NextApp,
    /// `F10`: hands off (docs/13 section 8.6). In every place, a sheet
    /// and its guard included.
    HandsOff,
    /// `F8` before a program: the sheet of what it may do.
    Access,
    /// A press for the open sheet.
    Sheet(KeyEvent),
    /// A press or a repeat for the launcher or the shelf.
    Launch(KeyEvent),
    /// An event for the program of this PID.
    Program(u64, KeyEvent),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Guard {
    Off,
    /// The sheet's frame is not on the screen yet.
    Waiting,
    /// The guard ends at this time.
    Until(u64),
}

pub struct Router {
    /// The keys that are down and went to the launcher or to a program,
    /// each with where its press went. A key of 0 is a free place.
    held: [(u32, Place); KEYS_MAX],
    /// The reserved keys that are down.
    reserved: [u32; KEYS_MAX],
    guard: Guard,
    /// The presses the sheet dropped since it appeared.
    dropped: u32,
}

impl Default for Router {
    fn default() -> Router {
        Router::new()
    }
}

impl Router {
    pub const fn new() -> Router {
        Router { held: [(0, Place::Launcher); KEYS_MAX], reserved: [0; KEYS_MAX], guard: Guard::Off, dropped: 0 }
    }

    /// Where `event` goes when the keys that are not reserved go to `place`.
    pub fn key(&mut self, event: KeyEvent, place: Place) -> Route {
        let KeyEvent { key, mods, state } = event;
        // A key whose press was reserved stays so until it is let go.
        if let Some(slot) = self.reserved.iter().position(|&down| down == key) {
            if state == STATE_UP {
                self.reserved[slot] = 0;
            }
            return Route::None;
        }
        let function = matches!(key, F8 | F9 | F10 | F11 | F12);
        if function || (key == TAB && mods & ALT != 0 && state == STATE_DOWN) {
            if state != STATE_DOWN {
                return Route::None;
            }
            if let Some(free) = self.reserved.iter_mut().find(|down| **down == 0) {
                *free = key;
            }
            return match key {
                F12 if mods & CTRL != 0 => Route::Contrast,
                F12 => Route::Workbench,
                F11 => Route::Launcher,
                F10 => Route::HandsOff,
                F8 if matches!(place, Place::Program(_)) => Route::Access,
                F8 => Route::None,
                _ if place == Place::Sheet => Route::None,
                _ => Route::NextApp,
            };
        }
        if place == Place::Sheet {
            return match (self.guard, state) {
                (Guard::Off, STATE_DOWN) => Route::Sheet(event),
                (Guard::Off, _) => Route::None,
                (_, STATE_DOWN) => {
                    self.dropped = self.dropped.saturating_add(1);
                    Route::None
                }
                _ => Route::None,
            };
        }
        let to = if state == STATE_DOWN {
            self.note(key, place);
            place
        } else {
            // A repeat or a release goes where the press went, and nowhere
            // when nothing is noted for the key.
            let Some(slot) = self.held.iter().position(|&(down, _)| down == key) else {
                return Route::None;
            };
            let owner = self.held[slot].1;
            if state == STATE_UP {
                self.held[slot].0 = 0;
            }
            owner
        };
        match to {
            Place::Program(pid) => Route::Program(pid, event),
            Place::Launcher if state != STATE_UP => Route::Launch(event),
            _ => Route::None,
        }
    }

    fn note(&mut self, key: u32, place: Place) {
        let taken = self.held.iter().position(|&(down, _)| down == key);
        if let Some(slot) = taken.or_else(|| self.held.iter().position(|&(down, _)| down == 0)) {
            self.held[slot] = (key, place);
        }
    }

    /// What is in front changed: no key that is down belongs to anybody.
    pub fn forget(&mut self) {
        self.held = [(0, Place::Launcher); KEYS_MAX];
    }

    /// A sheet appears: the guard is on, and stays on at least until
    /// [`Router::guard_from`] is called.
    pub fn sheet_shown(&mut self) {
        self.forget();
        self.guard = Guard::Waiting;
        self.dropped = 0;
    }

    /// The sheet's frame is on the screen, and the bytes that waited were
    /// dropped: the guard's time runs from `now_ms`.
    pub fn guard_from(&mut self, now_ms: u64) {
        if self.guard == Guard::Waiting {
            self.guard = Guard::Until(now_ms.saturating_add(GUARD_MS));
        }
    }

    /// Ends the guard when its time has passed, and gives the presses the
    /// sheet dropped. It is called after the keys of a turn, so a key that
    /// was read with the end of the guard is dropped.
    pub fn guard_over(&mut self, now_ms: u64) -> Option<u32> {
        match self.guard {
            Guard::Until(end) if now_ms >= end => {
                self.guard = Guard::Off;
                Some(self.dropped)
            }
            _ => None,
        }
    }

    /// The sheet left the screen.
    pub fn sheet_closed(&mut self) {
        self.guard = Guard::Off;
        self.dropped = 0;
    }

    /// When the guard ends, while it runs.
    pub fn guard_end(&self) -> Option<u64> {
        match self.guard {
            Guard::Until(end) => Some(end),
            _ => None,
        }
    }

    /// Whether a sheet would drop a press now.
    pub fn guarded(&self) -> bool {
        self.guard != Guard::Off
    }
}
