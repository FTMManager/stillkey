//! `modeld`'s clients and their turns (docs/13 sections 8.4 and 9.4): which
//! program has which place, whose turn is out on the link, whose waits, and
//! when an answer is given up. `modeld` holds the channels, the frames and
//! the link; this says what to do with them.

use stillkey_abi::assist::{NO_MODEL_BUSY, NO_MODEL_DOWN, NO_MODEL_TIMEOUT};

/// The programs `modeld` serves at a time.
pub const MODEL_CLIENTS: usize = 4;
/// How long `modeld` waits for `HELLO_ACK`, in milliseconds.
pub const HELLO_WAIT_MS: u64 = 2_000;
/// How long the answer to a turn may take, in milliseconds.
pub const REPLY_WAIT_MS: u64 = 60_000;

/// What becomes of a `ModelTurn` that came from a client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    /// It goes out now, as from the client's PID.
    Send,
    /// It is kept for its client until [`Answer::next`] names that client.
    Keep,
    /// The client is sent `NoModel` with this reason.
    No(u32),
}

/// What becomes of an answer the link brought.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Answer {
    /// The place of the client it is passed on to. `None`: it is dropped.
    pub to: Option<usize>,
    /// The place whose kept turn goes out now.
    pub next: Option<usize>,
}

/// The link went down: whom to tell what.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lost {
    /// Why the turn that was out has no answer.
    pub why: u32,
    /// The place whose turn was out; it is sent `NoModel` with `why`.
    pub flight: Option<usize>,
    /// The places whose turns waited; each is sent `NoModel {down}`.
    pub waiting: [bool; MODEL_CLIENTS],
}

/// The turn that is out on the link.
#[derive(Clone, Copy)]
struct Flight {
    /// The PID it went out for: the host's answer names it.
    pid: u32,
    /// The place of its client, while that client is still served.
    slot: Option<usize>,
    /// When its answer is given up.
    due: u64,
}

/// The state of the service.
pub struct Serve {
    up: bool,
    pids: [Option<u32>; MODEL_CLIENTS],
    flight: Option<Flight>,
    /// For each place, the number its kept turn drew when it came; 0 when
    /// it has none. The lowest goes out first.
    kept: [u64; MODEL_CLIENTS],
    drawn: u64,
}

impl Serve {
    /// `up`: whether the greeting was answered.
    pub const fn new(up: bool) -> Serve {
        Serve { up, pids: [None; MODEL_CLIENTS], flight: None, kept: [0; MODEL_CLIENTS], drawn: 0 }
    }

    /// Whether turns go out. A new client is told this.
    pub const fn up(&self) -> bool {
        self.up
    }

    /// A place for the program `pid`. `None`: there is none free, the PID
    /// has a place already (an answer is passed on by the PID), or no frame
    /// can name it (a frame has four bytes for it).
    pub fn client(&mut self, pid: u64) -> Option<usize> {
        let pid = u32::try_from(pid).ok()?;
        if self.pids.contains(&Some(pid)) {
            return None;
        }
        let slot = self.pids.iter().position(Option::is_none)?;
        self.pids[slot] = Some(pid);
        Some(slot)
    }

    /// The PID of the client in the place `slot`.
    pub fn pid(&self, slot: usize) -> Option<u64> {
        self.pids.get(slot).copied().flatten().map(u64::from)
    }

    /// The place and the PID of every client, in the order of the places.
    pub fn clients(&self) -> impl Iterator<Item = (usize, u64)> + '_ {
        self.pids.iter().enumerate().filter_map(|(slot, pid)| pid.map(|pid| (slot, u64::from(pid))))
    }

    /// A `ModelTurn` came from the client in the place `slot` at `now`.
    pub fn turn(&mut self, slot: usize, now: u64) -> Turn {
        let Some(pid) = self.pids.get(slot).copied().flatten() else {
            return Turn::No(NO_MODEL_DOWN);
        };
        if !self.up {
            return Turn::No(NO_MODEL_DOWN);
        }
        let out = self.flight.is_some_and(|flight| flight.slot == Some(slot));
        if out || self.kept[slot] != 0 {
            return Turn::No(NO_MODEL_BUSY);
        }
        if self.flight.is_some() {
            self.drawn += 1;
            self.kept[slot] = self.drawn;
            return Turn::Keep;
        }
        self.flight = Some(Flight { pid, slot: Some(slot), due: now.saturating_add(REPLY_WAIT_MS) });
        Turn::Send
    }

    /// A `TEXT`, `CALL` or `NO_MODEL` frame came for the program `pid` at
    /// `now`. One that is not the answer to the turn that is out is nobody's.
    pub fn answer(&mut self, pid: u32, now: u64) -> Answer {
        let Some(flight) = self.flight.filter(|flight| self.up && flight.pid == pid) else {
            return Answer { to: None, next: None };
        };
        self.flight = None;
        let waits = |&slot: &usize| self.kept[slot] != 0 && self.pids[slot].is_some();
        let next = (0..MODEL_CLIENTS).filter(waits).min_by_key(|&slot| self.kept[slot]);
        if let Some(slot) = next
            && let Some(pid) = self.pids[slot]
        {
            self.kept[slot] = 0;
            self.flight = Some(Flight { pid, slot: Some(slot), due: now.saturating_add(REPLY_WAIT_MS) });
        }
        Answer { to: flight.slot, next }
    }

    /// The channel of the client in the place `slot` closed. The turn it
    /// had waiting is forgotten. A turn of its that is out stays out: the
    /// host owes one answer, and nothing else goes out before it.
    pub fn gone(&mut self, slot: usize) {
        if self.pids.get(slot).copied().flatten().is_none() {
            return;
        }
        self.pids[slot] = None;
        self.kept[slot] = 0;
        if let Some(flight) = &mut self.flight
            && flight.slot == Some(slot)
        {
            flight.slot = None;
        }
    }

    /// When the answer that is due is given up; `None` while none is due.
    pub fn deadline(&self) -> Option<u64> {
        self.flight.map(|flight| flight.due)
    }

    /// It is `now`: the answer that was due by now is given up, and the
    /// link is down from now on.
    pub fn tick(&mut self, now: u64) -> Option<Lost> {
        if self.flight?.due > now {
            return None;
        }
        self.lost(NO_MODEL_TIMEOUT)
    }

    /// The link is down from now on, for the reason `why`. `None` when it
    /// was down: everybody has been told.
    pub fn lost(&mut self, why: u32) -> Option<Lost> {
        if !self.up {
            return None;
        }
        self.up = false;
        let lost = Lost {
            why,
            flight: self.flight.and_then(|flight| flight.slot),
            waiting: self.kept.map(|drawn| drawn != 0),
        };
        self.flight = None;
        self.kept = [0; MODEL_CLIENTS];
        Some(lost)
    }
}
