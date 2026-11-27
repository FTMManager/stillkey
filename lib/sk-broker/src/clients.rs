//! The apps `permd` serves (docs/04 section 4.1, D-S-7). A client is a place
//! in this table, and `permd` finds the place from the channel a message
//! arrived on. Nothing in a message names a client.

use stillkey_abi::{REQUESTS_PER_SECOND, reason};

use crate::Path;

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
}

impl Client {
    pub fn waiting(&self) -> Option<&Waiting> {
        self.waiting.as_ref()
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
        self.places[place] = Some(Client { pid, registry_id, channel, window_ns: 0, looked_at: 0, waiting: None });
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
        if client.waiting.is_some() {
            return Step::Refuse(reason::BUSY);
        }
        if client.looked_at == 0 || now_ns.saturating_sub(client.window_ns) >= WINDOW_NS {
            client.window_ns = now_ns;
            client.looked_at = 0;
        }
        if client.looked_at >= REQUESTS_PER_SECOND {
            return Step::Refuse(reason::BUSY);
        }
        client.looked_at += 1;
        let Some(path) = Path::of(path) else {
            return Step::Refuse(reason::BAD_PATH);
        };
        self.last_request += 1;
        let request_id = self.last_request;
        client.waiting = Some(Waiting { request_id, path, asked_ns: now_ns });
        Step::Ask { request_id, path }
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
    /// says whether a request was still waiting.
    pub fn gone(&mut self, place: usize) -> Option<Client> {
        self.places.get_mut(place)?.take()
    }
}
