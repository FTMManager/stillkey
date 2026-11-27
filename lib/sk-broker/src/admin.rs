//! The grants `permd` issued and still holds the control handle of, and the
//! answers to the grant-admin messages (docs/11 section 8.11).
//!
//! `permd` cannot see when an app closes its handle to a grant, so an entry
//! stays until the app ends, the grant is revoked, or the entry is given up
//! for a newer one of the same app (`room_for`).

use stillkey_abi::Status;
use stillkey_abi::msg::{ListBuilder, T_GRANT_LIST, T_WAITING_LIST};

use crate::Path;
use crate::clients::Clients;

/// As many as the kernel keeps Active grants (D-K-28).
pub const ISSUED_MAX: usize = 256;
/// The entries one process can have.
pub const PER_CLIENT_MAX: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Issued {
    pub grant_id: u64,
    /// The process the grant was sent to.
    pub pid: u64,
    /// `permd`'s `GrantControl` handle.
    pub control: u32,
    pub path: Path,
}

const NO_ENTRY: Issued = Issued { grant_id: 0, pid: 0, control: 0, path: Path::EMPTY };

/// Whether a process can have one more entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
    Free,
    /// When the entry of this grant id, the oldest of the process, is given up.
    Evict(u64),
    /// The table is full of other processes' entries.
    Full,
}

/// The entries, in id order.
pub struct Table {
    entries: [Issued; ISSUED_MAX],
    len: usize,
}

impl Default for Table {
    fn default() -> Table {
        Table::new()
    }
}

impl Table {
    pub const fn new() -> Table {
        Table { entries: [NO_ENTRY; ISSUED_MAX], len: 0 }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Issued> {
        self.entries[..self.len].iter()
    }

    fn place_of(&self, grant_id: u64) -> Result<usize, usize> {
        self.entries[..self.len].binary_search_by_key(&grant_id, |entry| entry.grant_id)
    }

    pub fn get(&self, grant_id: u64) -> Option<&Issued> {
        self.place_of(grant_id).ok().map(|place| &self.entries[place])
    }

    /// `false`, and nothing changes, when the table is full or holds the id.
    pub fn add(&mut self, entry: Issued) -> bool {
        let Err(place) = self.place_of(entry.grant_id) else {
            return false;
        };
        if self.len == ISSUED_MAX {
            return false;
        }
        self.entries.copy_within(place..self.len, place + 1);
        self.entries[place] = entry;
        self.len += 1;
        true
    }

    /// Takes the entry of a grant out: the answer to *revoke grant* is
    /// `NOT_FOUND` for an id the table does not hold.
    pub fn remove(&mut self, grant_id: u64) -> Result<Issued, Status> {
        let place = self.place_of(grant_id).map_err(|_| Status::NotFound)?;
        let entry = self.entries[place];
        self.entries.copy_within(place + 1..self.len, place);
        self.len -= 1;
        Ok(entry)
    }

    /// The newest grant the process has for `path`.
    pub fn newest_for(&self, pid: u64, path: &[u8]) -> Option<&Issued> {
        self.iter().rev().find(|entry| entry.pid == pid && entry.path.bytes() == path)
    }

    pub fn oldest_of(&self, pid: u64) -> Option<&Issued> {
        self.iter().find(|entry| entry.pid == pid)
    }

    pub fn count_of(&self, pid: u64) -> usize {
        self.iter().filter(|entry| entry.pid == pid).count()
    }

    /// Takes out the oldest entry of the process, for a process that ended.
    pub fn take_of(&mut self, pid: u64) -> Option<Issued> {
        let grant_id = self.oldest_of(pid)?.grant_id;
        self.remove(grant_id).ok()
    }

    /// What must happen before the process can have one more entry. A
    /// process only ever gives up an entry of its own, so no app can push
    /// another app's grant out.
    pub fn room_for(&self, pid: u64) -> Room {
        if self.len < ISSUED_MAX && self.count_of(pid) < PER_CLIENT_MAX {
            return Room::Free;
        }
        match self.oldest_of(pid) {
            Some(entry) => Room::Evict(entry.grant_id),
            None => Room::Full,
        }
    }
}

/// One message of a list answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    /// The length of the message in the buffer.
    pub len: usize,
    /// The id of its last entry: where the next message goes on.
    pub last: u64,
    /// The entries still to come after this message.
    pub remaining: u32,
}

/// Writes one list message: of the entries `items` gives, in id order, as
/// many as fit. `None` when `out` cannot hold even the message's header.
fn list<'a>(kind: u32, items: impl Iterator<Item = (u64, u64, &'a Path)>, out: &mut [u8]) -> Option<Part> {
    let mut builder = ListBuilder::new(out, kind)?;
    let (mut last, mut remaining, mut full) = (0, 0, false);
    for (id, pid, path) in items {
        if !full && builder.push(id, pid, path.bytes()) {
            last = id;
        } else {
            full = true;
            remaining += 1;
        }
    }
    Some(Part { len: builder.finish(remaining), last, remaining })
}

/// The answer to *list grants*: the entries with an id above `after`. The
/// reader has the whole list when `remaining` is 0, and otherwise asks on
/// from `last`.
pub fn grant_list(table: &Table, after: u64, out: &mut [u8]) -> Option<Part> {
    let items = table.iter().filter(|entry| entry.grant_id > after);
    list(T_GRANT_LIST, items.map(|entry| (entry.grant_id, entry.pid, &entry.path)), out)
}

/// The answer to *list waiting*: the requests without an answer, by id.
pub fn waiting_list(clients: &Clients, after: u64, out: &mut [u8]) -> Option<Part> {
    let mut cursor = after;
    let items = core::iter::from_fn(|| {
        let (place, waiting) = clients.next_waiting(cursor)?;
        cursor = waiting.request_id;
        Some((waiting.request_id, clients.get(place)?.pid, &waiting.path))
    });
    list(T_WAITING_LIST, items, out)
}
