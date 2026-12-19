//! Who waits for what (D-K-26). A thread that blocks records up to 32
//! objects with the signals it waits for, and a deadline. When a signal of
//! one of those objects changes, or the deadline passes, the kernel makes
//! the thread ready and its system call runs again from the first check, so
//! a program never sees a wake-up that had no cause.

use stillkey_abi::WAIT_MANY_MAX;

use crate::objects::Object;
use crate::sched::Tid;

const ITEMS: usize = WAIT_MANY_MAX as usize;

/// What one blocked thread waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wait {
    items: [(Object, u32); ITEMS],
    count: usize,
    /// The tick at which the thread is made ready whatever happened;
    /// `u64::MAX`: never.
    pub deadline: u64,
}

impl Wait {
    pub fn items(&self) -> &[(Object, u32)] {
        &self.items[..self.count]
    }
}

/// The wait records of at most `N` threads; a thread's number is its place.
pub struct Waits<const N: usize> {
    records: [Option<Wait>; N],
}

impl<const N: usize> Default for Waits<N> {
    fn default() -> Self {
        Waits::new()
    }
}

impl<const N: usize> Waits<N> {
    pub const fn new() -> Self {
        Waits { records: [None; N] }
    }

    /// Records that `tid` blocks on `items` until `deadline`.
    ///
    /// # Panics
    /// With more than 32 items, or a thread number the table does not hold.
    pub fn block(&mut self, tid: Tid, items: &[(Object, u32)], deadline: u64) {
        assert!(items.len() <= ITEMS, "a thread waits on more than {ITEMS} objects");
        let mut record = Wait { items: [(Object::Diag, 0); ITEMS], count: items.len(), deadline };
        record.items[..items.len()].copy_from_slice(items);
        self.records[tid.0 as usize] = Some(record);
    }

    /// What `tid` waits for, if it is blocked.
    pub fn of(&self, tid: Tid) -> Option<&Wait> {
        self.records.get(tid.0 as usize)?.as_ref()
    }

    /// Forgets the record of `tid`: it runs again, or it has ended. Ending a
    /// waiting thread removes its record and nothing else.
    pub fn clear(&mut self, tid: Tid) -> bool {
        self.records.get_mut(tid.0 as usize).is_some_and(|record| record.take().is_some())
    }

    /// Takes the record of every thread that waits on `object`, for any
    /// signal, and gives their numbers in rising order: the kernel makes
    /// each ready once.
    pub fn wake_on(&mut self, object: Object) -> impl Iterator<Item = Tid> {
        self.take_where(move |wait| wait.items().iter().any(|(waited, _)| *waited == object))
    }

    /// Takes the record of every thread whose deadline is `now` or earlier.
    pub fn due(&mut self, now: u64) -> impl Iterator<Item = Tid> {
        self.take_where(move |wait| wait.deadline <= now)
    }

    fn take_where(&mut self, wanted: impl Fn(&Wait) -> bool) -> impl Iterator<Item = Tid> {
        self.records.iter_mut().enumerate().filter_map(move |(index, record)| {
            if record.as_ref().is_some_and(&wanted) {
                *record = None;
                Some(Tid(index as u32))
            } else {
                None
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::{End, Ref};
    use stillkey_abi::signals::{EXITED, PEER_CLOSED, READABLE};

    fn end(index: u32, side: u8) -> Object {
        Object::Channel(End { channel: Ref { index, generation: 1 }, side })
    }

    fn woken(waits: &mut Waits<8>, object: Object) -> Vec<u32> {
        waits.wake_on(object).map(|tid| tid.0).collect()
    }

    #[test]
    fn a_waiter_is_woken_by_its_object_and_by_no_other() {
        let mut waits = Waits::<8>::new();
        waits.block(Tid(2), &[(end(1, 0), READABLE)], u64::MAX);
        waits.block(Tid(5), &[(Object::Process(3), EXITED)], u64::MAX);
        // The other end of the same channel, another channel, another process.
        assert_eq!(woken(&mut waits, end(1, 1)), []);
        assert_eq!(woken(&mut waits, end(2, 0)), []);
        assert_eq!(woken(&mut waits, Object::Process(4)), []);
        assert_eq!(woken(&mut waits, Object::Console), []);
        assert_eq!(woken(&mut waits, end(1, 0)), [2]);
        // Its record went with the wake-up: it is not woken twice.
        assert_eq!(woken(&mut waits, end(1, 0)), []);
        assert!(waits.of(Tid(2)).is_none() && waits.of(Tid(5)).is_some());
        assert_eq!(woken(&mut waits, Object::Process(3)), [5]);
    }

    #[test]
    fn every_waiter_of_an_object_is_woken_in_rising_order() {
        let mut waits = Waits::<8>::new();
        for tid in [6, 1, 4] {
            waits.block(Tid(tid), &[(Object::Console, READABLE)], u64::MAX);
        }
        waits.block(Tid(3), &[(end(1, 0), READABLE | PEER_CLOSED)], u64::MAX);
        assert_eq!(woken(&mut waits, Object::Console), [1, 4, 6]);
        assert_eq!(woken(&mut waits, end(1, 0)), [3]);
    }

    #[test]
    fn a_thread_that_waits_on_several_objects_is_woken_by_each() {
        let items = [(end(1, 0), READABLE), (Object::Process(2), EXITED), (Object::Console, READABLE)];
        for object in [end(1, 0), Object::Process(2), Object::Console] {
            let mut waits = Waits::<8>::new();
            waits.block(Tid(1), &items, u64::MAX);
            assert_eq!(waits.of(Tid(1)).unwrap().items(), &items);
            assert_eq!(woken(&mut waits, object), [1]);
            assert!(waits.of(Tid(1)).is_none());
        }
    }

    #[test]
    fn a_deadline_wakes_a_waiter_once() {
        let mut waits = Waits::<8>::new();
        waits.block(Tid(1), &[(end(1, 0), READABLE)], 100);
        waits.block(Tid(2), &[(end(1, 0), READABLE)], 101);
        waits.block(Tid(3), &[(end(1, 0), READABLE)], u64::MAX);
        assert_eq!(waits.due(99).count(), 0);
        assert_eq!(waits.due(100).map(|tid| tid.0).collect::<Vec<_>>(), [1]);
        assert_eq!(waits.due(100).count(), 0);
        assert_eq!(waits.due(5000).map(|tid| tid.0).collect::<Vec<_>>(), [2]);
        // "Never" is never due.
        assert_eq!(waits.due(u64::MAX - 1).count(), 0);
        assert!(waits.of(Tid(3)).is_some());
    }

    #[test]
    fn an_ended_thread_leaves_no_record() {
        let mut waits = Waits::<8>::new();
        waits.block(Tid(4), &[(Object::Console, READABLE)], 50);
        assert!(waits.clear(Tid(4)));
        assert!(!waits.clear(Tid(4)));
        assert!(waits.of(Tid(4)).is_none());
        assert_eq!(woken(&mut waits, Object::Console), []);
        assert_eq!(waits.due(u64::MAX).count(), 0);
        // A thread number the table does not hold has no record either.
        assert!(!waits.clear(Tid(99)));
        assert!(waits.of(Tid(99)).is_none());
    }

    #[test]
    fn blocking_again_replaces_the_record() {
        let mut waits = Waits::<8>::new();
        waits.block(Tid(1), &[(Object::Console, READABLE)], 10);
        waits.block(Tid(1), &[(Object::Process(2), EXITED)], 20);
        assert_eq!(woken(&mut waits, Object::Console), []);
        assert_eq!(waits.of(Tid(1)).unwrap().deadline, 20);
    }

    #[test]
    fn a_thread_waits_on_32_objects_and_each_of_them_wakes_it() {
        let items: Vec<(Object, u32)> = (0..32).map(|index| (end(index, 0), READABLE)).collect();
        for at in [0, 15, 16, 31] {
            let mut waits = Waits::<8>::new();
            waits.block(Tid(1), &items, u64::MAX);
            assert_eq!(waits.of(Tid(1)).unwrap().items(), &items[..]);
            assert_eq!(woken(&mut waits, end(32, 0)), []);
            assert_eq!(woken(&mut waits, end(at, 0)), [1], "{at}");
        }
    }

    #[test]
    #[should_panic(expected = "more than 32 objects")]
    fn a_33rd_object_is_refused_before_it_reaches_the_table() {
        Waits::<8>::new().block(Tid(1), &[(Object::Console, READABLE); 33], u64::MAX);
    }
}
