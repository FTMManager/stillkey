//! The control service (docs/13 section 8.5): what `desktop` answers to each
//! message a delegate sends through a grant over one of its channels, the
//! counts of those answers, and the mark of the top bar.
//!
//! A channel is for one action over one app. What it carries is decided
//! here and nowhere else: a message of another action, a key the desktop
//! keeps for the person, a key while a sheet is open. `desktop` does what
//! [`Controls::decide`] says and answers with [`Do::result`].
//!
//! The release of a key follows its press: when the press went to the app,
//! the release goes there too, whatever has opened since. An app whose key
//! made it ask would else be left with that key down, or not, as the two
//! programs happened to run. The keys of the keyboard have the same rule
//! (`route`). A release reaches the app and nothing else: no sheet takes a
//! key from here.

use stillkey_abi::action;
use stillkey_abi::assist::{Assist, CONTROL_DONE, CONTROL_DROPPED, CONTROL_NOT_ALLOWED, CONTROL_NOT_RUNNING};
use stillkey_abi::keys::{ALT, CTRL, F8, F12, SHIFT, STATE_DOWN, STATE_UP, TAB, is_key};

use crate::keys::KeyEvent;

/// How many channels are served at once.
pub const CONTROLS_MAX: usize = 16;
/// The least time between two lines about one channel.
pub const LINE_MS: u64 = 500;
/// How many keys of one channel can be down in the app at once and have
/// their release follow them.
pub const KEYS_DOWN: usize = 16;

/// How often each answer was given on one channel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub done: u32,
    pub dropped: u32,
    pub not_allowed: u32,
    pub not_running: u32,
}

/// What the desktop sees when a message arrives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    /// A sheet is open.
    pub sheet: bool,
    /// The app the channel is for has a process.
    pub running: bool,
    /// And that process has a window.
    pub window: bool,
}

/// What to do about one message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    /// Nothing but this answer.
    Answer(u32),
    /// Have the app started, when it does not run.
    Start,
    /// Send the outline that is kept for the app.
    Outline,
    /// Send this key to the app, marked as injected.
    Key(KeyEvent),
    /// Have the app ended.
    End,
}

impl Do {
    /// The answer that is sent and counted for it.
    pub const fn result(self) -> u32 {
        match self {
            Do::Answer(result) => result,
            Do::Start | Do::Outline | Do::Key(_) | Do::End => CONTROL_DONE,
        }
    }
}

/// Whether the desktop keeps `key` for the person (docs/05 section 4): the
/// function keys from `F8` on with any modifier, and `Tab` with `Alt`.
const fn reserved(key: u32, mods: u32) -> bool {
    (key >= F8 && key <= F12) || (key == TAB && mods & ALT != 0)
}

/// What to do about `msg`, which came through a channel for `action`; `None`
/// is a message that did not decode.
///
/// Each of the four messages is served on a channel of its own action and
/// refused on every other. A key that is none, or one the desktop keeps, is
/// refused before anything else is looked at; then a sheet that is open
/// drops every key, press and release. [`Controls::decide`] is this with
/// what a channel knows of its keys.
pub fn decide(action: u32, msg: Option<Assist<'_>>, seen: Seen) -> Do {
    let not_running = Do::Answer(CONTROL_NOT_RUNNING);
    match (action, msg) {
        (action::START, Some(Assist::ControlStart)) => Do::Start,
        (action::SEE, Some(Assist::ControlOutline)) if seen.running => Do::Outline,
        (action::SEE, Some(Assist::ControlOutline)) => not_running,
        (action::END, Some(Assist::ControlEnd)) if seen.running => Do::End,
        (action::END, Some(Assist::ControlEnd)) => not_running,
        (action::TYPE, Some(Assist::ControlKey { key, mods, state })) => {
            let known = is_key(key) && mods & !(SHIFT | CTRL | ALT) == 0 && matches!(state, STATE_DOWN | STATE_UP);
            if !known || reserved(key, mods) {
                Do::Answer(CONTROL_NOT_ALLOWED)
            } else if seen.sheet {
                Do::Answer(CONTROL_DROPPED)
            } else if !seen.window {
                not_running
            } else {
                Do::Key(KeyEvent { key, mods, state })
            }
        }
        _ => Do::Answer(CONTROL_NOT_ALLOWED),
    }
}

/// One channel that is served.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Control {
    /// The desktop's end of it.
    pub channel: u32,
    /// The PID of the program that holds the grant, and the registry's row
    /// of that program.
    pub holder: u64,
    pub holder_row: u32,
    /// The one action it is for.
    pub action: u32,
    /// The registry's row of the app it is over.
    pub target: u32,
}

#[derive(Clone, Copy)]
struct Place {
    control: Control,
    counts: Counts,
    /// When the last line about it was written.
    line_ms: Option<u64>,
    /// Whether answers were counted since that line.
    waits: bool,
    /// The keys whose press went to the app through this channel and
    /// whose release has not come. A key of 0 is a free place.
    down: [u32; KEYS_DOWN],
}

impl Place {
    fn is_down(&self, key: u32) -> bool {
        key != 0 && self.down.contains(&key)
    }
}

/// The apps the top bar names (docs/05 section 3.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mark {
    /// The registry's rows of the first apps; `shown` of them count.
    pub rows: [u32; 2],
    pub shown: usize,
    /// How many apps more there are.
    pub more: usize,
}

impl Mark {
    /// Whether there is anything to say.
    pub const fn any(&self) -> bool {
        self.shown > 0
    }
}

/// The channels that are served.
pub struct Controls {
    places: [Option<Place>; CONTROLS_MAX],
}

impl Default for Controls {
    fn default() -> Controls {
        Controls::new()
    }
}

impl Controls {
    pub const fn new() -> Controls {
        Controls { places: [None; CONTROLS_MAX] }
    }

    /// Takes the lowest free place for `control`; `None` when all are taken.
    pub fn add(&mut self, control: Control) -> Option<usize> {
        let place = self.places.iter().position(Option::is_none)?;
        let counts = Counts::default();
        self.places[place] = Some(Place { control, counts, line_ms: None, waits: false, down: [0; KEYS_DOWN] });
        Some(place)
    }

    /// Gives up a place: the channel it had, and all its counts.
    pub fn remove(&mut self, place: usize) -> Option<(Control, Counts)> {
        let gone = self.places.get_mut(place)?.take()?;
        Some((gone.control, gone.counts))
    }

    pub fn get(&self, place: usize) -> Option<&Control> {
        self.places.get(place)?.as_ref().map(|place| &place.control)
    }

    /// The place of the channel with this handle.
    pub fn by_channel(&self, channel: u32) -> Option<usize> {
        self.places.iter().position(|place| place.is_some_and(|place| place.control.channel == channel))
    }

    /// How many channels are served.
    pub fn len(&self) -> usize {
        self.places.iter().flatten().count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The places that are taken, from the lowest.
    pub fn places(&self) -> impl Iterator<Item = usize> + '_ {
        self.places.iter().enumerate().filter(|(_, place)| place.is_some()).map(|(at, _)| at)
    }

    /// What to do about a message on the channel at `place`: what
    /// [`decide`] says for the channel's action, except that the release
    /// of a key that is down in the app is not the sheet's to drop. It is
    /// still a key like any other: one the desktop does not know is
    /// refused, and an app without a window gets none.
    pub fn decide(&self, place: usize, msg: Option<Assist<'_>>, seen: Seen) -> Do {
        let Some(at) = self.places.get(place).and_then(Option::as_ref) else {
            return Do::Answer(CONTROL_NOT_ALLOWED);
        };
        let follows = matches!(msg, Some(Assist::ControlKey { key, state: STATE_UP, .. }) if at.is_down(key));
        decide(at.control.action, msg, Seen { sheet: seen.sheet && !follows, ..seen })
    }

    /// Notes the answer to a key message on the channel at `place`: a
    /// press that went to the app is down there, and a release ends that
    /// whatever its answer was, unless it was no key at all.
    pub fn keyed(&mut self, place: usize, key: u32, state: u32, result: u32) {
        let Some(at) = self.places.get_mut(place).and_then(Option::as_mut) else {
            return;
        };
        match (state, result) {
            (_, CONTROL_NOT_ALLOWED) => {}
            (STATE_DOWN, CONTROL_DONE) if !at.is_down(key) => {
                if let Some(free) = at.down.iter_mut().find(|down| **down == 0) {
                    *free = key;
                }
            }
            (STATE_UP, _) => at.down.iter_mut().filter(|down| **down == key).for_each(|down| *down = 0),
            _ => {}
        }
    }

    /// Counts one answer on the channel at `place`. The counts are returned
    /// when a line about them is to be written now: for the first answer of
    /// a channel, and then when [`LINE_MS`] have passed since its last line.
    /// A result that is none counts nothing.
    pub fn counted(&mut self, place: usize, result: u32, now_ms: u64) -> Option<Counts> {
        let at = self.places.get_mut(place)?.as_mut()?;
        let count = match result {
            CONTROL_DONE => &mut at.counts.done,
            CONTROL_DROPPED => &mut at.counts.dropped,
            CONTROL_NOT_ALLOWED => &mut at.counts.not_allowed,
            CONTROL_NOT_RUNNING => &mut at.counts.not_running,
            _ => return None,
        };
        *count = count.saturating_add(1);
        if at.line_ms.is_some_and(|line| now_ms.saturating_sub(line) < LINE_MS) {
            at.waits = true;
            return None;
        }
        (at.line_ms, at.waits) = (Some(now_ms), false);
        Some(at.counts)
    }

    /// A channel whose counts have waited their [`LINE_MS`]: its place and
    /// the counts, of which a line is to be written now.
    pub fn overdue(&mut self, now_ms: u64) -> Option<(usize, Counts)> {
        let due =
            |place: &Place| place.waits && place.line_ms.is_none_or(|line| now_ms.saturating_sub(line) >= LINE_MS);
        let place = self.places.iter().position(|place| place.as_ref().is_some_and(due))?;
        let at = self.places[place].as_mut()?;
        (at.line_ms, at.waits) = (Some(now_ms), false);
        Some((place, at.counts))
    }

    /// When the first of the counts that wait is to be written.
    pub fn next_line_ms(&self) -> Option<u64> {
        let waiting = self.places.iter().flatten().filter(|place| place.waits);
        waiting.map(|place| place.line_ms.map_or(0, |line| line.saturating_add(LINE_MS))).min()
    }

    /// The apps something can be done to: those a channel to start, to type
    /// in or to end is served for, each once, in the order of their first
    /// place. Seeing an outline changes nothing in an app and gives no mark.
    pub fn mark(&self) -> Mark {
        let mut mark = Mark::default();
        let mut seen = [0u32; CONTROLS_MAX];
        let mut count = 0;
        for place in self.places.iter().flatten() {
            let (action, target) = (place.control.action, place.control.target);
            if !matches!(action, action::START | action::TYPE | action::END) || seen[..count].contains(&target) {
                continue;
            }
            seen[count] = target;
            count += 1;
            match mark.rows.get_mut(mark.shown) {
                Some(row) => {
                    *row = target;
                    mark.shown += 1;
                }
                None => mark.more += 1,
            }
        }
        mark
    }
}
