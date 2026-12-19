//! The apps `permd` serves (docs/04 section 4.1, D-S-7). A client is a place
//! in this table, and `permd` finds the place from the channel a message
//! arrived on. Nothing in a message names a client.

use stillkey_abi::assist::Lines;
use stillkey_abi::{REQUESTS_PER_SECOND, reason};

use crate::Path;
use crate::lines::List;

/// As many as the system has processes.
pub const CLIENTS_MAX: usize = 64;
/// The second of D-S-7, on the scale of `clock()`.
pub const WINDOW_NS: u64 = 1_000_000_000;

/// What `permd` does with a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Answer `ACCESS_DENIED` at once, and log the denial with this reason.
    Refuse(u32),
    /// Put the question to the decider. The request waits under this id.
    Ask { request_id: u64, path: Path },
}

/// A request that has no answer yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Waiting {
    pub request_id: u64,
    pub path: Path,
    /// When it was taken, on the scale of `clock()`.
    pub asked_ns: u64,
}

/// What `permd` does with a list of lines (docs/13 section 9.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListStep {
    /// No list: answer `INVALID_ARGS`. It is not one of the eight a second.
    Malformed,
    /// Refuse the whole list at once, and log one denial with this reason.
    Refuse(u32),
    /// No line is left to ask anybody about: answer at once.
    Reply(List),
    /// Put the lines that are left to the person. The list waits under
    /// this id.
    Ask { request_id: u64, list: List },
}

/// A list that has no answer yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaitingList {
    pub request_id: u64,
    pub list: List,
    /// When it was taken, on the scale of `clock()`.
    pub asked_ns: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Client {
    pub pid: u64,
    /// The place of the app's entry in the system image.
    pub registry_id: u32,
    /// `permd`'s handle to the serving end of the app's request channel.
    pub channel: u32,
    /// The start of the second being counted, and the requests looked at in it.
    window_ns: u64,
    looked_at: u32,
    waiting: Option<Waiting>,
    /// One thing waits a client: a request or a list, never both.
    waiting_list: Option<WaitingList>,
}

impl Client {
    pub fn waiting(&self) -> Option<&Waiting> {
        self.waiting.as_ref()
    }

    pub fn waiting_list(&self) -> Option<&WaitingList> {
        self.waiting_list.as_ref()
    }

    /// Whether one more request or list of the client is looked at now:
    /// one waits at a time, and eight are looked at in a second, counted
    /// from the first of them.
    fn look(&mut self, now_ns: u64) -> bool {
        if self.waiting.is_some() || self.waiting_list.is_some() {
            return false;
        }
        if self.looked_at == 0 || now_ns.saturating_sub(self.window_ns) >= WINDOW_NS {
            self.window_ns = now_ns;
            self.looked_at = 0;
        }
        if self.looked_at >= REQUESTS_PER_SECOND {
            return false;
        }
        self.looked_at += 1;
        true
    }
}

pub struct Clients {
    places: [Option<Client>; CLIENTS_MAX],
    /// The last request id given out; ids count from 1 and never repeat.
    last_request: u64,
}

impl Default for Clients {
    fn default() -> Clients {
        Clients::new()
    }
}

impl Clients {
    pub const fn new() -> Clients {
        Clients { places: [None; CLIENTS_MAX], last_request: 0 }
    }

    /// A new client. `None` when the table is full or the PID is a client
    /// already.
    pub fn add(&mut self, pid: u64, registry_id: u32, channel: u32) -> Option<usize> {
        if self.iter().any(|(_, client)| client.pid == pid) {
            return None;
        }
        let place = self.places.iter().position(Option::is_none)?;
        let (window_ns, looked_at, waiting, waiting_list) = (0, 0, None, None);
        self.places[place] = Some(Client { pid, registry_id, channel, window_ns, looked_at, waiting, waiting_list });
        Some(place)
    }

    pub fn get(&self, place: usize) -> Option<&Client> {
        self.places.get(place)?.as_ref()
    }

    pub fn iter(&self) -> impl Iterator<Item = (usize, &Client)> {
        self.places.iter().enumerate().filter_map(|(place, client)| Some((place, client.as_ref()?)))
    }

    /// A request from the client in `place`, in this order: one request
    /// waits at a time; eight are looked at in a second, counted from the
    /// first of them; the path is well formed. Only then is it taken.
    pub fn request(&mut self, place: usize, now_ns: u64, path: &[u8]) -> Step {
        let Some(Some(client)) = self.places.get_mut(place) else {
            return Step::Refuse(reason::BUSY);
        };
        if !client.look(now_ns) {
            return Step::Refuse(reason::BUSY);
        }
        let Some(path) = Path::of(path) else {
            return Step::Refuse(reason::BAD_PATH);
        };
        self.last_request += 1;
        let request_id = self.last_request;
        client.waiting = Some(Waiting { request_id, path, asked_ns: now_ns });
        Step::Ask { request_id, path }
    }

    /// A list from the client in `place`, in this order: only a program
    /// declared Outside sends one, and from any other it is refused before
    /// it is looked at; it is a list; then the rules of a request hold for
    /// it as one request. A list of which no line is left is answered at
    /// once and uses no id. `plain`: it came as a request for one file.
    pub fn request_list(
        &mut self,
        place: usize,
        now_ns: u64,
        outside: bool,
        lines: Lines<'_>,
        plain: bool,
    ) -> ListStep {
        if !outside {
            return ListStep::Refuse(reason::NOT_DELEGABLE);
        }
        let Some(list) = List::of(lines, plain) else {
            return ListStep::Malformed;
        };
        let Some(Some(client)) = self.places.get_mut(place) else {
            return ListStep::Refuse(reason::BUSY);
        };
        if !client.look(now_ns) {
            return ListStep::Refuse(reason::BUSY);
        }
        if list.asked().next().is_none() {
            return ListStep::Reply(list);
        }
        self.last_request += 1;
        let request_id = self.last_request;
        client.waiting_list = Some(WaitingList { request_id, list, asked_ns: now_ns });
        ListStep::Ask { request_id, list }
    }

    pub fn waiting_list(&self, place: usize) -> Option<&WaitingList> {
        self.get(place)?.waiting_list()
    }

    /// The client's list has its answer: nothing waits now. Gives what
    /// waited.
    pub fn decided_list(&mut self, place: usize) -> Option<WaitingList> {
        self.places.get_mut(place)?.as_mut()?.waiting_list.take()
    }

    /// The place of the client whose list waits under `request_id`.
    pub fn by_list(&self, request_id: u64) -> Option<usize> {
        self.iter()
            .find(|(_, client)| client.waiting_list.is_some_and(|w| w.request_id == request_id))
            .map(|(place, _)| place)
    }

    /// The waiting list with the lowest id above `after`.
    pub fn next_list(&self, after: u64) -> Option<(usize, &WaitingList)> {
        self.iter()
            .filter_map(|(place, client)| Some((place, client.waiting_list()?)))
            .filter(|(_, waiting)| waiting.request_id > after)
            .min_by_key(|(_, waiting)| waiting.request_id)
    }

    pub fn waiting(&self, place: usize) -> Option<&Waiting> {
        self.get(place)?.waiting()
    }

    /// The client's request has its answer: nothing waits now. Gives what
    /// waited.
    pub fn decided(&mut self, place: usize) -> Option<Waiting> {
        self.places.get_mut(place)?.as_mut()?.waiting.take()
    }

    /// The place of the client whose request waits under `request_id`.
    pub fn by_request(&self, request_id: u64) -> Option<usize> {
        self.iter()
            .find(|(_, client)| client.waiting.is_some_and(|w| w.request_id == request_id))
            .map(|(place, _)| place)
    }

    /// The waiting request with the lowest id above `after`.
    pub fn next_waiting(&self, after: u64) -> Option<(usize, &Waiting)> {
        self.iter()
            .filter_map(|(place, client)| Some((place, client.waiting()?)))
            .filter(|(_, waiting)| waiting.request_id > after)
            .min_by_key(|(_, waiting)| waiting.request_id)
    }

    /// The request that has waited longest.
    pub fn oldest_waiting(&self) -> Option<(usize, &Waiting)> {
        self.next_waiting(0)
    }

    /// The client's channel closed. Its place is free; what it gives back
    /// says whether a request or a list was still waiting.
    pub fn gone(&mut self, place: usize) -> Option<Client> {
        self.places.get_mut(place)?.take()
    }
}
