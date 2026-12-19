//! Channels (docs/11 section 8.3): two ends, each with a queue of the
//! messages sent to it. A message carries bytes and handles. Everything a
//! `channel_write` or `channel_read` decides is decided here, on the
//! caller's handle table and account, so the host can test it; the kernel
//! adds the copies from and to the program and the wake-ups.

use alloc::collections::VecDeque;
use alloc::vec::Vec;

use stillkey_abi::{
    CHARGE_CHANNEL, CHARGE_TABLE_PAGE, HandleItem, MESSAGE_MAX_BYTES, MESSAGE_MAX_HANDLES, QUEUE_MAX_BYTES,
    QUEUE_MAX_MESSAGES, Status, message_charge, rights, signals,
};

use crate::account::Account;
use crate::handles::{BadHandle, Table};
pub use crate::objects::NoMemory;
use crate::objects::{End, Object, Slab};

/// A handle in a queued message: what it refers to and the rights it
/// arrives with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item {
    pub object: Object,
    pub rights: u32,
}

struct Message {
    bytes: Vec<u8>,
    items: Vec<Item>,
    /// The PID that pays for the message while it is queued.
    sender: u64,
    charge: u64,
}

struct EndState {
    /// Handles in tables and items in queued messages that refer to the end.
    /// A channel end cannot be duplicated, so this is 1 until the end goes.
    refs: u32,
    /// The messages sent to this end.
    queue: VecDeque<Message>,
    queued_bytes: u64,
    /// The next end whose queue `release` has yet to discard.
    next: Option<End>,
    /// The end is gone and its queue was discarded.
    done: bool,
}

impl EndState {
    fn new() -> EndState {
        EndState { refs: 1, queue: VecDeque::new(), queued_bytes: 0, next: None, done: false }
    }
}

struct Channel {
    ends: [EndState; 2],
    creator: u64,
}

/// What closing a reference to a channel end caused, for the kernel to act
/// on in the order given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A queued message was discarded, or a channel freed: `pid` gets the
    /// bytes back, if it still runs.
    Credit { pid: u64, bytes: u64 },
    /// A handle in a discarded message was closed; it is no channel end.
    /// The sink of `release_with` may answer with an end that this took
    /// the last reference from.
    Dropped(Item),
    /// The signals of this end changed: whoever waits on it looks again.
    Signal(End),
}

/// Why a read gives no message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadError {
    /// `None`: nothing is queued and the peer end exists; the caller waits.
    pub status: Option<Status>,
    /// The sizes of the message at the head of the queue, when there is one.
    pub bytes: u64,
    pub handles: u64,
}

impl ReadError {
    fn of(status: Status) -> ReadError {
        ReadError { status: Some(status), bytes: 0, handles: 0 }
    }

    /// What `channel_read` leaves in `RDX` (D-K-24).
    pub const fn sizes(&self) -> u64 {
        self.bytes | self.handles << 32
    }
}

/// A message that was read.
#[derive(Debug)]
pub struct Received {
    pub bytes: Vec<u8>,
    /// Who is credited `charge` now.
    pub sender: u64,
    pub charge: u64,
    /// Table pages the read added; the reader was charged for them.
    pub pages: u32,
    handles: [(u32, Object); MESSAGE_MAX_HANDLES as usize],
    count: usize,
}

impl Received {
    /// The new handle values and what they refer to, in the order sent.
    pub fn handles(&self) -> &[(u32, Object)] {
        &self.handles[..self.count]
    }
}

pub struct Channels {
    slab: Slab<Channel>,
}

impl Default for Channels {
    fn default() -> Self {
        Channels::new()
    }
}

impl Channels {
    pub const fn new() -> Channels {
        Channels { slab: Slab::new() }
    }

    /// At most `limit` channels: for tests of a kernel without memory.
    pub const fn with_limit(limit: usize) -> Channels {
        Channels { slab: Slab::with_limit(limit) }
    }

    /// Channels that exist.
    pub fn len(&self) -> usize {
        self.slab.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slab.is_empty()
    }

    /// A new channel; each end has one reference, which the caller puts in
    /// a table. `creator` is credited when the channel is freed.
    pub fn create(&mut self, creator: u64) -> Result<(End, End), NoMemory> {
        let channel = self.slab.insert(Channel { ends: [EndState::new(), EndState::new()], creator })?;
        Ok((End { channel, side: 0 }, End { channel, side: 1 }))
    }

    fn end(&self, end: End) -> Option<&EndState> {
        self.slab.get(end.channel).map(|channel| &channel.ends[end.side as usize]).filter(|state| state.refs > 0)
    }

    fn end_mut(&mut self, end: End) -> Option<&mut EndState> {
        self.slab
            .get_mut(end.channel)
            .map(|channel| &mut channel.ends[end.side as usize])
            .filter(|state| state.refs > 0)
    }

    /// Messages waiting for `end`.
    pub fn queued(&self, end: End) -> usize {
        self.end(end).map_or(0, |state| state.queue.len())
    }

    /// `READABLE` while a message waits for `end`; `PEER_CLOSED` when its
    /// peer end is gone.
    pub fn signals(&self, end: End) -> u32 {
        let mut set = 0;
        if self.queued(end) > 0 {
            set |= signals::READABLE;
        }
        if self.end(end.peer()).is_none() {
            set |= signals::PEER_CLOSED;
        }
        set
    }

    /// The sizes of the message at the head of `end`'s queue.
    pub fn head(&self, end: End) -> Result<(u64, u64), ReadError> {
        match self.end(end).and_then(|state| state.queue.front()) {
            Some(message) => Ok((message.bytes.len() as u64, message.items.len() as u64)),
            None if self.end(end.peer()).is_none() => Err(ReadError::of(Status::PeerClosed)),
            None => Err(ReadError { status: None, bytes: 0, handles: 0 }),
        }
    }

    /// One reference to `end` is gone: its handle was closed. When it was
    /// the last, the end is gone: the messages waiting for it are discarded
    /// and the handles in them closed, which can free further ends. That is
    /// worked through with a list threaded through the ends themselves, so
    /// neither the stack nor the heap is asked for more, whatever a program
    /// built (docs/11 section 8.3).
    pub fn release(&mut self, end: End, sink: &mut dyn FnMut(Event)) {
        self.release_with(end, &mut |event| {
            sink(event);
            None
        });
    }

    /// [`Channels::release`] for a kernel where a closed handle can itself
    /// hold a channel end: a grant over one (docs/13 section 8.2). The sink
    /// answers a `Dropped` item with the end that lost its only reference
    /// with it, and that end joins the list; so the sink never has to call
    /// in here. An answer that names an end already gone changes nothing,
    /// and the answer to any other event is not looked at.
    pub fn release_with(&mut self, end: End, sink: &mut dyn FnMut(Event) -> Option<End>) {
        let mut pending = self.drop_ref(end, None);
        while let Some(gone) = pending {
            let Some(channel) = self.slab.get_mut(gone.channel) else {
                break;
            };
            let state = &mut channel.ends[gone.side as usize];
            pending = state.next.take();
            state.queued_bytes = 0;
            let mut queue = core::mem::take(&mut state.queue);
            while let Some(message) = queue.pop_front() {
                let _ = sink(Event::Credit { pid: message.sender, bytes: message.charge });
                for item in message.items {
                    let freed = match item.object {
                        Object::Channel(carried) => Some(carried),
                        _ => sink(Event::Dropped(item)),
                    };
                    if let Some(freed) = freed {
                        pending = self.drop_ref(freed, pending);
                    }
                }
            }
            let _ = sink(Event::Signal(gone.peer()));
            // The channel itself goes when both its ends have had their turn.
            let Some(channel) = self.slab.get_mut(gone.channel) else {
                continue;
            };
            channel.ends[gone.side as usize].done = true;
            if channel.ends.iter().all(|state| state.done) {
                let creator = channel.creator;
                self.slab.remove(gone.channel);
                let _ = sink(Event::Credit { pid: creator, bytes: CHARGE_CHANNEL });
            }
        }
    }

    /// Takes one reference from `end`. If it was the last, the end joins the
    /// front of the list `pending`, which is returned.
    fn drop_ref(&mut self, end: End, pending: Option<End>) -> Option<End> {
        let Some(state) = self.end_mut(end) else {
            return pending;
        };
        state.refs -= 1;
        if state.refs > 0 {
            return pending;
        }
        state.next = pending;
        Some(end)
    }
}

/// The checks of `channel_write` after those on its own handle, in the order
/// of docs/11 section 8.3; `Ok` means `write` will succeed. Nothing changes.
pub fn check_write(
    channels: &Channels,
    table: &Table<Object>,
    account: &Account,
    end: End,
    len: u64,
    items: &[HandleItem],
) -> Result<(), Status> {
    if len > MESSAGE_MAX_BYTES || items.len() as u64 > MESSAGE_MAX_HANDLES {
        return Err(Status::InvalidArgs);
    }
    // 2. Each item by itself, in order.
    for item in items {
        let (_, held) = table.get(item.handle).map_err(|BadHandle| Status::BadHandle)?;
        if held & rights::TRANSFER == 0 {
            return Err(Status::AccessDenied);
        }
        if item.rights & !held != 0 {
            return Err(Status::InvalidArgs);
        }
    }
    // 2. Then the items together, and what may not travel (D-K-23).
    for (index, item) in items.iter().enumerate() {
        if items[..index].iter().any(|earlier| earlier.handle == item.handle) {
            return Err(Status::InvalidArgs);
        }
        if let Ok((Object::Channel(carried), _)) = table.get(item.handle) {
            if carried.channel == end.channel || channels.queued(carried) > 0 {
                return Err(Status::InvalidArgs);
            }
        }
    }
    // 3. The peer end exists.
    let Some(peer) = channels.end(end.peer()) else {
        return Err(Status::PeerClosed);
    };
    // 4. Room in the queue, and the sender can pay.
    if peer.queue.len() as u64 >= QUEUE_MAX_MESSAGES || peer.queued_bytes + len > QUEUE_MAX_BYTES {
        return Err(Status::NoMemory);
    }
    if !account.can_pay(message_charge(len, items.len() as u64)) {
        return Err(Status::NoMemory);
    }
    Ok(())
}

/// Queues `bytes` and the handles of `items` for the peer of `end`: the
/// handles leave `table`, and `account` is charged for the message until it
/// is read or discarded. Returns the end whose waiters are to be woken. On
/// any error nothing has changed.
pub fn write(
    channels: &mut Channels,
    table: &mut Table<Object>,
    account: &mut Account,
    end: End,
    sender: u64,
    bytes: Vec<u8>,
    items: &[HandleItem],
) -> Result<End, Status> {
    check_write(channels, table, account, end, bytes.len() as u64, items)?;
    let mut carried = Vec::new();
    carried.try_reserve_exact(items.len()).map_err(|_| Status::NoMemory)?;
    let charge = message_charge(bytes.len() as u64, items.len() as u64);
    let peer = channels.end_mut(end.peer()).ok_or(Status::PeerClosed)?;
    peer.queue.try_reserve(1).map_err(|_| Status::NoMemory)?;
    // From here nothing fails.
    for item in items {
        let (object, _) = table.remove(item.handle).expect("a handle that was checked");
        carried.push(Item { object, rights: item.rights });
    }
    account.charge_bytes(charge).expect("a charge that was checked");
    peer.queued_bytes += bytes.len() as u64;
    peer.queue.push_back(Message { bytes, items: carried, sender, charge });
    Ok(end.peer())
}

/// Takes the message at the head of `end`'s queue: its handles enter
/// `table`, which grows by pages charged to `account` if it must. With a
/// buffer of `cap` bytes or `hcap` handles that is too small, with no room
/// for the handles, or with nothing queued, nothing changes.
pub fn read(
    channels: &mut Channels,
    table: &mut Table<Object>,
    account: &mut Account,
    end: End,
    cap: u64,
    hcap: u64,
) -> Result<Received, ReadError> {
    let (bytes, handles) = channels.head(end)?;
    if bytes > cap || handles > hcap {
        return Err(ReadError { status: Some(Status::InvalidArgs), bytes, handles });
    }
    let no_memory = ReadError { status: Some(Status::NoMemory), bytes, handles };
    let pages = table.pages_for(handles as u32).ok_or(no_memory)?;
    if !account.can_pay(u64::from(pages) * CHARGE_TABLE_PAGE) {
        return Err(no_memory);
    }
    for added in 0..pages {
        if table.grow().is_err() {
            // The pages added so far stay, paid for and empty.
            account.charge_bytes(u64::from(added) * CHARGE_TABLE_PAGE).expect("a charge that was checked");
            return Err(no_memory);
        }
    }
    account.charge_bytes(u64::from(pages) * CHARGE_TABLE_PAGE).expect("a charge that was checked");

    let state = channels.end_mut(end).expect("an end with a message");
    let message = state.queue.pop_front().expect("a message that was seen");
    state.queued_bytes -= message.bytes.len() as u64;
    // Nobody pays for an empty queue (D-K-22), so it keeps no buffer: with
    // one, a program could leave a page of the kernel behind every end.
    if state.queue.is_empty() {
        state.queue = VecDeque::new();
    }
    let mut received = Received {
        bytes: message.bytes,
        sender: message.sender,
        charge: message.charge,
        pages,
        handles: [(0, Object::Diag); MESSAGE_MAX_HANDLES as usize],
        count: 0,
    };
    for item in message.items {
        let value = table.insert(item.object, item.rights).expect("a slot that was reserved");
        received.handles[received.count] = (value, item.object);
        received.count += 1;
    }
    Ok(received)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::GrantRef;
    use stillkey_abi::rights::{DUPLICATE, READ, TRANSFER, WRITE};
    use stillkey_abi::{HandleItem, Status};

    const ALL: u32 = READ | WRITE | TRANSFER;
    const PID: u64 = 7;

    /// One process's side of the calls: a table and an account.
    struct Side {
        table: Table<Object>,
        account: Account,
    }

    impl Side {
        fn new(limit_pages: u64) -> Side {
            let mut table = Table::new(256);
            table.grow().unwrap();
            Side { table, account: Account::new(limit_pages) }
        }
        fn hold(&mut self, object: Object, rights: u32) -> u32 {
            self.table.insert(object, rights).unwrap()
        }
        fn channel(&mut self, channels: &mut Channels) -> (u32, u32, End, End) {
            let (a, b) = channels.create(PID).unwrap();
            (self.hold(Object::Channel(a), ALL), self.hold(Object::Channel(b), ALL), a, b)
        }
        /// What a failed call must leave unchanged.
        fn snapshot(&self) -> (Vec<(u32, Object, u32)>, u64) {
            (self.table.entries().collect(), self.account.kernel_bytes())
        }
    }

    fn item(handle: u32, rights: u32) -> HandleItem {
        HandleItem { handle, rights }
    }

    fn send(channels: &mut Channels, side: &mut Side, end: End, bytes: &[u8], items: &[HandleItem]) -> Result<End, Status> {
        check_write(channels, &side.table, &side.account, end, bytes.len() as u64, items)?;
        write(channels, &mut side.table, &mut side.account, end, PID, bytes.to_vec(), items)
    }

    fn receive(channels: &mut Channels, side: &mut Side, end: End, cap: u64, hcap: u64) -> Result<Received, ReadError> {
        read(channels, &mut side.table, &mut side.account, end, cap, hcap)
    }

    fn events(channels: &mut Channels, end: End) -> Vec<Event> {
        let mut seen = Vec::new();
        channels.release(end, &mut |event| seen.push(event));
        seen
    }

    const FILE: Object = Object::File(3);
    const GRANT: Object = Object::Grant(GrantRef { slot: 1, serial: 1 });

    #[test]
    fn a_message_arrives_with_its_bytes_and_its_handles() {
        let mut channels = Channels::new();
        let mut side = Side::new(64);
        let (_ha, _hb, a, b) = side.channel(&mut channels);
        let file = side.hold(FILE, READ | TRANSFER | DUPLICATE);
        assert_eq!(channels.signals(b), 0);

        assert_eq!(send(&mut channels, &mut side, a, b"hello", &[item(file, READ)]), Ok(b));
        // The handle left the sender's table; the message is charged.
        assert_eq!(side.table.get(file), Err(BadHandle));
        assert_eq!(side.account.kernel_bytes(), 64 + 5 + 24);
        assert_eq!(channels.signals(b), signals::READABLE);
        assert_eq!(channels.signals(a), 0);

        let got = receive(&mut channels, &mut side, b, 5, 1).unwrap();
        assert_eq!(got.bytes, b"hello");
        assert_eq!((got.sender, got.charge), (PID, 93));
        assert_eq!(got.handles(), &[(0x2002, FILE)]);
        // It arrives with exactly the rights of its item.
        assert_eq!(side.table.get(0x2002), Ok((FILE, READ)));
        assert_eq!(channels.signals(b), 0);
    }

    #[test]
    fn a_queue_that_was_read_empty_keeps_no_memory() {
        let mut channels = Channels::new();
        let mut side = Side::new(64);
        let (_ha, _hb, a, b) = side.channel(&mut channels);
        // 33 messages make the queue's buffer a whole page of the kernel.
        for _ in 0..33 {
            assert_eq!(send(&mut channels, &mut side, a, b"", &[]), Ok(b));
        }
        assert!(channels.end(b).unwrap().queue.capacity() >= 33);
        for _ in 0..33 {
            receive(&mut channels, &mut side, b, 0, 0).unwrap();
        }
        // Nobody pays for an empty queue (D-K-22), so it holds nothing.
        assert_eq!(channels.end(b).unwrap().queue.capacity(), 0);
        // The end still takes messages.
        assert_eq!(send(&mut channels, &mut side, a, b"again", &[]), Ok(b));
        assert_eq!(receive(&mut channels, &mut side, b, 5, 0).unwrap().bytes, b"again");
    }

    #[test]
    fn messages_keep_their_order() {
        let mut channels = Channels::new();
        let mut side = Side::new(64);
        let (_, _, a, b) = side.channel(&mut channels);
        for text in [&b"one"[..], b"two", b""] {
            send(&mut channels, &mut side, a, text, &[]).unwrap();
        }
        for text in [&b"one"[..], b"two", b""] {
            assert_eq!(receive(&mut channels, &mut side, b, 16, 0).unwrap().bytes, text);
        }
        assert_eq!(receive(&mut channels, &mut side, b, 16, 0).unwrap_err().status, None);
    }

    // ---- The checks of section 8.3, each broken alone ----------------------

    /// Runs a write that must fail with `want` and shows that nothing moved.
    fn refused(channels: &mut Channels, side: &mut Side, end: End, len: usize, items: &[HandleItem], want: Status) {
        let before = side.snapshot();
        let queued = (channels.queued(end.peer()), channels.queued(end));
        let bytes = vec![0u8; len];
        assert_eq!(send(channels, side, end, &bytes, items), Err(want));
        // The second phase alone refuses it too: it trusts no earlier check.
        assert_eq!(write(channels, &mut side.table, &mut side.account, end, PID, bytes, items), Err(want));
        assert_eq!(side.snapshot(), before, "a refused write changed the caller");
        assert_eq!((channels.queued(end.peer()), channels.queued(end)), queued, "a refused write queued something");
    }

    #[test]
    fn check_2_a_handle_that_is_not_in_the_table() {
        let mut channels = Channels::new();
        let mut side = Side::new(64);
        let (_, _, a, _) = side.channel(&mut channels);
        let file = side.hold(FILE, READ | TRANSFER);
        refused(&mut channels, &mut side, a, 1, &[item(file, READ), item(0x1FFF, READ)], Status::BadHandle);
        refused(&mut channels, &mut side, a, 1, &[item(0, 0)], Status::BadHandle);
    }

    #[test]
    fn check_2_a_handle_without_transfer() {
        let mut channels = Channels::new();
        let mut side = Side::new(64);
        let (_, _, a, _) = side.channel(&mut channels);
        let ok = side.hold(FILE, READ | TRANSFER);
        let grant = side.hold(GRANT, READ);
        refused(&mut channels, &mut side, a, 1, &[item(ok, READ), item(grant, READ)], Status::AccessDenied);
        // The first failing item decides: bad handle before a later missing right.
        refused(&mut channels, &mut side, a, 1, &[item(0x1FFF, 0), item(grant, READ)], Status::BadHandle);
    }

    #[test]
    fn check_2_rights_that_are_no_subset() {
        let mut channels = Channels::new();
        let mut side = Side::new(64);
        let (_, _, a, _) = side.channel(&mut channels);
        let file = side.hold(FILE, READ | TRANSFER);
        refused(&mut channels, &mut side, a, 1, &[item(file, READ | DUPLICATE)], Status::InvalidArgs);
        refused(&mut channels, &mut side, a, 1, &[item(file, 1 << 31)], Status::InvalidArgs);
    }

    #[test]
    fn check_2_a_handle_that_appears_twice() {
        let mut channels = Channels::new();
        let mut side = Side::new(64);
        let (_, _, a, _) = side.channel(&mut channels);
        let file = side.hold(FILE, READ | TRANSFER);
        refused(&mut channels, &mut side, a, 1, &[item(file, READ), item(file, READ)], Status::InvalidArgs);
    }

    #[test]
    fn check_2_an_end_of_the_channel_written_to() {
        let mut channels = Channels::new();
        let mut side = Side::new(64);
        let (ha, hb, a, _) = side.channel(&mut channels);
        refused(&mut channels, &mut side, a, 1, &[item(ha, ALL)], Status::InvalidArgs);
        refused(&mut channels, &mut side, a, 1, &[item(hb, ALL)], Status::InvalidArgs);
    }

    #[test]
    fn check_2_a_channel_end_with_messages_waiting() {
        let mut channels = Channels::new();
        let mut side = Side::new(64);
        let (_, _, a, _) = side.channel(&mut channels);
        let (_, hd, c, _d) = side.channel(&mut channels);
        send(&mut channels, &mut side, c, b"waiting for d", &[]).unwrap();
        refused(&mut channels, &mut side, a, 1, &[item(hd, ALL)], Status::InvalidArgs);
    }

    #[test]
    fn check_3_the_peer_end_is_gone() {
        let mut channels = Channels::new();
        let mut side = Side::new(64);
        let (_, hb, a, b) = side.channel(&mut channels);
        let file = side.hold(FILE, READ | TRANSFER);
        side.table.remove(hb).unwrap();
        events(&mut channels, b);
        refused(&mut channels, &mut side, a, 1, &[item(file, READ)], Status::PeerClosed);
        // A wrong item is found before the missing peer.
        refused(&mut channels, &mut side, a, 1, &[item(0x1FFF, 0)], Status::BadHandle);
    }

    #[test]
    fn check_4_64_messages_fit_and_the_65th_does_not() {
        let mut channels = Channels::new();
        let mut side = Side::new(64);
        let (_, _, a, b) = side.channel(&mut channels);
        for _ in 0..64 {
            send(&mut channels, &mut side, a, b"x", &[]).unwrap();
        }
        refused(&mut channels, &mut side, a, 1, &[], Status::NoMemory);
        refused(&mut channels, &mut side, a, 0, &[], Status::NoMemory);
        assert_eq!(channels.queued(b), 64);
        // The other direction has its own queue.
        assert_eq!(send(&mut channels, &mut side, b, b"y", &[]), Ok(a));
        // One read makes room for one more.
        receive(&mut channels, &mut side, b, 1, 0).unwrap();
        send(&mut channels, &mut side, a, b"x", &[]).unwrap();
    }

    #[test]
    fn check_4_262144_bytes_fit_and_one_more_does_not() {
        let mut channels = Channels::new();
        let mut side = Side::new(4096);
        let (_, _, a, b) = side.channel(&mut channels);
        let big = vec![0xA5u8; 65_536];
        for _ in 0..3 {
            send(&mut channels, &mut side, a, &big, &[]).unwrap();
        }
        send(&mut channels, &mut side, a, &big[..65_535], &[]).unwrap();
        refused(&mut channels, &mut side, a, 2, &[], Status::NoMemory);
        send(&mut channels, &mut side, a, &big[..1], &[]).unwrap();
        refused(&mut channels, &mut side, a, 1, &[], Status::NoMemory);
        // An empty message still fits: the queue holds 5 of 64.
        send(&mut channels, &mut side, a, b"", &[]).unwrap();
        assert_eq!(channels.queued(b), 6);
    }

    #[test]
    fn check_4_the_sender_cannot_pay() {
        let mut channels = Channels::new();
        // One page of limit: 4096 bytes of kernel memory at most.
        let mut side = Side::new(1);
        let (_, _, a, _) = side.channel(&mut channels);
        let file = side.hold(FILE, READ | TRANSFER);
        side.account.charge_bytes(4096 - 100).unwrap();
        // 64 + 12 + 24 = 100 fits exactly; one byte more does not.
        refused(&mut channels, &mut side, a, 13, &[item(file, READ)], Status::NoMemory);
        assert_eq!(send(&mut channels, &mut side, a, &[0; 12], &[item(file, READ)]).map(|_| ()), Ok(()));
        assert_eq!(side.account.kernel_bytes(), 4096);
    }

    #[test]
    fn a_message_or_item_list_over_the_limits_is_refused() {
        let mut channels = Channels::new();
        let mut side = Side::new(4096);
        let (_, _, a, _) = side.channel(&mut channels);
        refused(&mut channels, &mut side, a, 65_537, &[], Status::InvalidArgs);
        let files: Vec<HandleItem> = (0..17).map(|i| item(side.hold(Object::File(i), READ | TRANSFER), READ)).collect();
        refused(&mut channels, &mut side, a, 1, &files, Status::InvalidArgs);
        assert!(send(&mut channels, &mut side, a, b"", &files[..16]).is_ok());
    }

    // ---- Reading -------------------------------------------------------------

    #[test]
    fn a_read_that_is_too_small_leaves_the_message_and_reports_the_sizes() {
        let mut channels = Channels::new();
        let mut side = Side::new(64);
        let (_, _, a, b) = side.channel(&mut channels);
        let file = side.hold(FILE, READ | TRANSFER);
        send(&mut channels, &mut side, a, b"twelve bytes", &[item(file, READ)]).unwrap();
        let before = side.snapshot();
        for (cap, hcap) in [(11, 1), (12, 0), (0, 0)] {
            let error = receive(&mut channels, &mut side, b, cap, hcap).unwrap_err();
            assert_eq!((error.status, error.bytes, error.handles), (Some(Status::InvalidArgs), 12, 1));
            assert_eq!(error.sizes(), 12 | 1 << 32);
        }
        assert_eq!((side.snapshot(), channels.queued(b)), (before, 1));
        assert_eq!(receive(&mut channels, &mut side, b, 12, 1).unwrap().bytes, b"twelve bytes");
    }

    #[test]
    fn an_empty_queue_blocks_and_a_gone_peer_ends_the_wait() {
        let mut channels = Channels::new();
        let mut side = Side::new(64);
        let (ha, _, a, b) = side.channel(&mut channels);
        // `None`: nothing is wrong, the caller waits.
        assert_eq!(receive(&mut channels, &mut side, b, 8, 0).unwrap_err().status, None);
        send(&mut channels, &mut side, a, b"last", &[]).unwrap();
        side.table.remove(ha).unwrap();
        assert_eq!(events(&mut channels, a), [Event::Signal(b)]);
        assert_eq!(channels.signals(b), signals::READABLE | signals::PEER_CLOSED);
        // What was sent before the end went is still read.
        assert_eq!(receive(&mut channels, &mut side, b, 8, 0).unwrap().bytes, b"last");
        assert_eq!(receive(&mut channels, &mut side, b, 8, 0).unwrap_err().status, Some(Status::PeerClosed));
        assert_eq!(channels.signals(b), signals::PEER_CLOSED);
    }

    #[test]
    fn a_read_without_room_for_the_handles_leaves_the_message() {
        let mut channels = Channels::new();
        let mut sender = Side::new(64);
        let (_, hb, a, b) = sender.channel(&mut channels);
        let files = [0, 1].map(|i| item(sender.hold(Object::File(i), READ | TRANSFER), READ));
        send(&mut channels, &mut sender, a, b"two", &files).unwrap();

        // A receiver whose table is full but for one slot.
        let mut receiver = Side::new(64);
        receiver.hold(Object::Channel(b), ALL);
        sender.table.remove(hb).unwrap();
        for i in 0..254 {
            receiver.hold(Object::File(100 + i), 0);
        }
        let before = receiver.snapshot();
        assert_eq!(receive(&mut channels, &mut receiver, b, 8, 2).unwrap_err().status, Some(Status::NoMemory));
        assert_eq!((receiver.snapshot(), channels.queued(b)), (before, 1));
        receiver.table.remove(0x1005).unwrap();
        let got = receive(&mut channels, &mut receiver, b, 8, 2).unwrap();
        assert_eq!(got.handles(), &[(0x2005, Object::File(0)), (0x10FF, Object::File(1))]);
    }

    #[test]
    fn a_read_adds_a_table_page_when_the_receiver_can_pay_for_it() {
        let mut channels = Channels::new();
        let mut side = Side { table: Table::new(4096), account: Account::new(2) };
        side.table.grow().unwrap();
        let (_, _, a, b) = side.channel(&mut channels);
        let file = side.hold(FILE, READ | TRANSFER);
        send(&mut channels, &mut side, a, b"", &[item(file, READ)]).unwrap();
        while side.table.free() > 0 {
            side.hold(Object::Diag, 0);
        }
        // 88 bytes are charged for the message; a page of 4096 more fits in 8192.
        let got = receive(&mut channels, &mut side, b, 0, 1).unwrap();
        assert_eq!((side.table.pages(), got.pages), (2, 1));
        assert_eq!(got.handles(), &[(0x1100, FILE)]);
        assert_eq!(side.account.kernel_bytes(), 88 + 4096);
        // With no room in the account the page is refused and nothing changes.
        let mut poor = Side { table: Table::new(4096), account: Account::new(1) };
        poor.table.grow().unwrap();
        let (_, _, c, d) = poor.channel(&mut channels);
        let file = poor.hold(FILE, READ | TRANSFER);
        send(&mut channels, &mut poor, c, b"", &[item(file, READ)]).unwrap();
        while poor.table.free() > 0 {
            poor.hold(Object::Diag, 0);
        }
        let before = poor.snapshot();
        assert_eq!(receive(&mut channels, &mut poor, d, 0, 1).unwrap_err().status, Some(Status::NoMemory));
        assert_eq!((poor.snapshot(), poor.table.pages(), channels.queued(d)), (before, 1, 1));
    }

    // ---- Closing ---------------------------------------------------------------

    #[test]
    fn closing_an_end_discards_its_queue_and_credits_the_senders() {
        let mut channels = Channels::new();
        let mut side = Side::new(64);
        let (_, hb, a, b) = side.channel(&mut channels);
        let file = side.hold(FILE, READ | TRANSFER);
        send(&mut channels, &mut side, a, b"one", &[]).unwrap();
        send(&mut channels, &mut side, a, b"four", &[item(file, READ)]).unwrap();
        side.table.remove(hb).unwrap();
        let seen = events(&mut channels, b);
        assert_eq!(
            seen,
            [
                Event::Credit { pid: PID, bytes: 67 },
                Event::Credit { pid: PID, bytes: 92 },
                Event::Dropped(Item { object: FILE, rights: READ }),
                Event::Signal(a),
            ]
        );
        assert_eq!(channels.signals(a), signals::PEER_CLOSED);
        assert_eq!(channels.len(), 1);
    }

    #[test]
    fn a_channel_is_freed_when_both_ends_are_gone_and_its_creator_credited() {
        let mut channels = Channels::new();
        let mut side = Side::new(64);
        let (_, _, a, b) = side.channel(&mut channels);
        assert_eq!(events(&mut channels, a), [Event::Signal(b)]);
        assert_eq!(channels.len(), 1);
        assert_eq!(events(&mut channels, b), [Event::Signal(a), Event::Credit { pid: PID, bytes: 512 }]);
        assert_eq!(channels.len(), 0);
        // The freed ends name nothing.
        assert_eq!(channels.signals(a), signals::PEER_CLOSED);
        assert_eq!(events(&mut channels, a), []);
    }

    #[test]
    fn closing_frees_what_only_the_discarded_messages_led_to_at_any_depth() {
        let mut channels = Channels::new();
        let mut side = Side::new(4096);
        // A chain: the far end of each channel travels in the queue of the one
        // before, 200 deep. Closing the first frees them all, without recursion.
        let (_, first_b, first_a, first_end_b) = side.channel(&mut channels);
        let mut write_end = first_a;
        let mut kept = Vec::new();
        for _ in 0..200 {
            let (ha, hb, a, _b) = side.channel(&mut channels);
            send(&mut channels, &mut side, write_end, b"next", &[item(hb, ALL)]).unwrap();
            kept.push(ha);
            write_end = a;
        }
        assert_eq!(channels.len(), 201);
        // Close every near end the process still holds, then the first far end.
        let near: Vec<End> = kept
            .iter()
            .map(|&h| match side.table.remove(h).unwrap().0 {
                Object::Channel(end) => end,
                other => panic!("{other:?}"),
            })
            .collect();
        for end in near {
            events(&mut channels, end);
        }
        events(&mut channels, first_a);
        assert_eq!(channels.len(), 201, "the far ends still wait in queues");
        side.table.remove(first_b).unwrap();
        let seen = events(&mut channels, first_end_b);
        assert_eq!(channels.len(), 0);
        let credited: u64 = seen
            .iter()
            .map(|event| match event {
                Event::Credit { pid: PID, bytes } => *bytes,
                _ => 0,
            })
            .sum();
        // 200 messages of 64 + 4 + 24 bytes and 201 channels.
        assert_eq!(credited, 200 * 92 + 201 * 512);
        assert_eq!(side.account.kernel_bytes(), 200 * 92);
    }

    #[test]
    fn the_ring_of_two_channels_cannot_be_built_in_either_order() {
        // A ring: an end of channel 1 lies in a queue of channel 2 and an end
        // of channel 2 in a queue of channel 1, so that no handle leads to
        // either. The second send is always the one refused (D-K-23).
        for first_into_second in [true, false] {
            let mut channels = Channels::new();
            let mut side = Side::new(64);
            let (h1a, h1b, a1, _b1) = side.channel(&mut channels);
            let (h2a, h2b, a2, _b2) = side.channel(&mut channels);
            let (one, two) = if first_into_second {
                ((a2, h1b), (a1, h2b))
            } else {
                ((a1, h2b), (a2, h1b))
            };
            // The first send puts the far end of one channel into the other's queue.
            send(&mut channels, &mut side, one.0, b"", &[item(one.1, ALL)]).unwrap();
            // The far end of the other now has a message waiting: it cannot travel.
            refused(&mut channels, &mut side, two.0, 0, &[item(two.1, ALL)], Status::InvalidArgs);
            // Closing every handle frees both channels.
            for handle in [h1a, h2a, h1b, h2b] {
                if let Ok((Object::Channel(end), _)) = side.table.remove(handle) {
                    events(&mut channels, end);
                }
            }
            assert_eq!(channels.len(), 0);
        }
    }

    #[test]
    fn a_channel_end_that_arrives_is_usable_and_was_never_counted_twice() {
        let mut channels = Channels::new();
        let mut side = Side::new(64);
        let (_, _, a, b) = side.channel(&mut channels);
        let (_, hd, c, d) = side.channel(&mut channels);
        send(&mut channels, &mut side, a, b"take it", &[item(hd, READ)]).unwrap();
        let got = receive(&mut channels, &mut side, b, 16, 1).unwrap();
        let (value, object) = got.handles()[0];
        assert_eq!(object, Object::Channel(d));
        assert_eq!(side.table.get(value), Ok((Object::Channel(d), READ)));
        // One close of the moved handle is the end's last reference.
        side.table.remove(value).unwrap();
        assert_eq!(events(&mut channels, d), [Event::Signal(c)]);
    }

    #[test]
    fn create_reports_when_memory_is_short() {
        let mut channels = Channels::with_limit(1);
        let (a, _) = channels.create(1).unwrap();
        assert_eq!(channels.create(1), Err(NoMemory));
        assert_eq!(channels.len(), 1);
        assert_eq!(channels.signals(a), 0);
    }

    #[test]
    fn an_end_that_a_dropped_handle_gave_up_is_closed_in_the_same_pass_at_any_depth() {
        let mut channels = Channels::new();
        let mut side = Side::new(4096);
        // A chain, 200 deep: grant `i` holds the far end of a channel, and its
        // only handle lies in the queue of the far end of the channel before.
        let (_, first_b, first_a, first_end_b) = side.channel(&mut channels);
        let mut write_end = first_a;
        let (mut held, mut near) = (Vec::new(), Vec::new());
        for slot in 0..200 {
            let (ha, hb, a, b) = side.channel(&mut channels);
            // The grant takes the end out of the table and keeps its one reference.
            side.table.remove(hb).unwrap();
            held.push(b);
            let grant = side.hold(Object::Grant(GrantRef { slot, serial: 1 }), ALL);
            send(&mut channels, &mut side, write_end, b"next", &[item(grant, READ | WRITE)]).unwrap();
            // The near end is closed once the next message went through it.
            side.table.remove(ha).unwrap();
            near.push(a);
            write_end = a;
        }
        for end in near {
            events(&mut channels, end);
        }
        events(&mut channels, first_a);
        assert_eq!(channels.len(), 201, "every far end is held, by a grant or by the table");

        side.table.remove(first_b).unwrap();
        let (mut dropped, mut credited) = (Vec::new(), 0);
        channels.release_with(first_end_b, &mut |event| match event {
            Event::Dropped(Item { object: Object::Grant(grant), .. }) => {
                dropped.push(grant.slot);
                Some(held[usize::from(grant.slot)])
            }
            Event::Credit { bytes, .. } => {
                credited += bytes;
                None
            }
            _ => None,
        });
        assert_eq!(dropped, (0..200).collect::<Vec<u16>>(), "each grant's handle once, in the order of the chain");
        assert_eq!(channels.len(), 0);
        assert_eq!(credited, 200 * 92 + 201 * 512);
    }

    #[test]
    fn an_answer_that_names_an_end_already_gone_changes_nothing() {
        let mut channels = Channels::new();
        let mut side = Side::new(64);
        let (_, hb, a, b) = side.channel(&mut channels);
        let (_, _, c, d) = side.channel(&mut channels);
        events(&mut channels, c);
        events(&mut channels, d);
        assert_eq!(channels.len(), 1);
        let file = side.hold(FILE, READ | TRANSFER);
        send(&mut channels, &mut side, a, b"", &[item(file, READ)]).unwrap();
        side.table.remove(hb).unwrap();
        let mut seen = Vec::new();
        // The sink names an end of a channel that was freed, then the end being closed itself.
        channels.release_with(b, &mut |event| {
            seen.push(event);
            if matches!(event, Event::Dropped(_)) { Some(d) } else { Some(b) }
        });
        let dropped = Event::Dropped(Item { object: FILE, rights: READ });
        assert_eq!(seen, [Event::Credit { pid: PID, bytes: 88 }, dropped, Event::Signal(a)]);
        assert_eq!((channels.len(), channels.signals(a)), (1, signals::PEER_CLOSED));
    }

    #[test]
    fn the_end_a_sink_names_has_its_own_queue_discarded_and_its_peer_told() {
        let mut channels = Channels::new();
        let mut side = Side::new(64);
        let (_, hb, a, b) = side.channel(&mut channels);
        let (_, hd, c, d) = side.channel(&mut channels);
        // A grant holds `d`; a message waits for `d`; the grant's handle waits for `b`.
        side.table.remove(hd).unwrap();
        send(&mut channels, &mut side, c, b"for the grantee", &[]).unwrap();
        let grant = side.hold(GRANT, ALL);
        send(&mut channels, &mut side, a, b"", &[item(grant, READ)]).unwrap();
        side.table.remove(hb).unwrap();
        let mut seen = Vec::new();
        channels.release_with(b, &mut |event| {
            seen.push(event);
            matches!(event, Event::Dropped(Item { object: GRANT, .. })).then_some(d)
        });
        assert_eq!(
            seen,
            [
                Event::Credit { pid: PID, bytes: 88 },
                Event::Dropped(Item { object: GRANT, rights: READ }),
                Event::Signal(a),
                // The end the grant held: its message is discarded, and `c` sees its peer closed.
                Event::Credit { pid: PID, bytes: 64 + 15 },
                Event::Signal(c),
            ]
        );
        assert_eq!(channels.signals(c), signals::PEER_CLOSED);
        assert_eq!(channels.len(), 2, "each channel keeps the end a handle still names");
    }
}
