//! Kernel objects live in typed slabs (D-K-21): a place is named by its index
//! and a generation, so a reference that was removed stays invalid when its
//! place is used again. A slab grows with `try_reserve`; when that fails the
//! caller is told, and nothing has changed.

use alloc::vec::Vec;

use stillkey_abi::object;

/// The kernel has no memory for one more object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoMemory;

/// The name of a place in a slab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ref {
    pub index: u32,
    pub generation: u32,
}

struct Place<T> {
    value: Option<T>,
    generation: u32,
}

pub struct Slab<T> {
    places: Vec<Place<T>>,
    /// Places that hold nothing, to be used again; the last is used first.
    free: Vec<u32>,
    /// Most places the slab may ever have.
    limit: usize,
    len: usize,
}

impl<T> Default for Slab<T> {
    fn default() -> Self {
        Slab::new()
    }
}

impl<T> Slab<T> {
    pub const fn new() -> Self {
        Slab::with_limit(u32::MAX as usize)
    }

    /// A slab that never has more than `limit` places: what memory allows,
    /// for a test, or a limit of the design.
    pub const fn with_limit(limit: usize) -> Self {
        Slab { places: Vec::new(), free: Vec::new(), limit, len: 0 }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Stores `value`. With no memory for it nothing changes.
    pub fn insert(&mut self, value: T) -> Result<Ref, NoMemory> {
        if let Some(&index) = self.free.last() {
            let place = &mut self.places[index as usize];
            place.generation = place.generation.wrapping_add(1);
            place.value = Some(value);
            self.free.pop();
            self.len += 1;
            return Ok(Ref { index, generation: place.generation });
        }
        if self.places.len() >= self.limit {
            return Err(NoMemory);
        }
        // Room for the place, and for its index once it is free again, so
        // that `remove` never needs memory.
        self.places.try_reserve(1).map_err(|_| NoMemory)?;
        self.free.try_reserve(self.places.len() + 1 - self.free.len()).map_err(|_| NoMemory)?;
        let index = self.places.len() as u32;
        self.places.push(Place { value: Some(value), generation: 1 });
        self.len += 1;
        Ok(Ref { index, generation: 1 })
    }

    fn place(&self, at: Ref) -> Option<&Place<T>> {
        self.places.get(at.index as usize).filter(|place| place.generation == at.generation)
    }

    pub fn get(&self, at: Ref) -> Option<&T> {
        self.place(at)?.value.as_ref()
    }

    pub fn get_mut(&mut self, at: Ref) -> Option<&mut T> {
        self.places.get_mut(at.index as usize).filter(|place| place.generation == at.generation)?.value.as_mut()
    }

    /// Takes the value out. Its reference is not valid again.
    pub fn remove(&mut self, at: Ref) -> Option<T> {
        self.place(at)?;
        let value = self.places[at.index as usize].value.take()?;
        self.free.push(at.index);
        self.len -= 1;
        Some(value)
    }

    /// Every live value with its reference, in index order.
    pub fn iter(&self) -> impl Iterator<Item = (Ref, &T)> {
        self.places.iter().enumerate().filter_map(|(index, place)| {
            let value = place.value.as_ref()?;
            Some((Ref { index: index as u32, generation: place.generation }, value))
        })
    }
}

/// One end of a channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct End {
    pub channel: Ref,
    /// 0 or 1.
    pub side: u8,
}

impl End {
    pub const fn peer(self) -> End {
        End { channel: self.channel, side: self.side ^ 1 }
    }
}

/// A directory: the first `len` bytes of the path of image entry `entry`,
/// which end with `/`. The root has `len` 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Dir {
    pub entry: u16,
    pub len: u8,
}

impl Dir {
    pub const ROOT: Dir = Dir { entry: 0, len: 0 };
}

/// A grant: the place of its record and its serial number, so that a handle
/// to a grant whose record was given to a newer grant names nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GrantRef {
    pub slot: u16,
    pub serial: u32,
}

/// What a handle, or an item in a queued message, refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Object {
    Channel(End),
    Dir(Dir),
    /// The index of an entry of the image.
    File(u32),
    Grant(GrantRef),
    GrantControl(GrantRef),
    /// A PID.
    Process(u32),
    Diag,
    Console,
    /// The keyboard's ring of scan-code bytes; there is one.
    Input,
    /// The model link, the second serial port (docs/13 section 8.1); there
    /// is one, whether or not a port answered.
    Link,
    /// The place of a `Memory` object in `memory::Memories`.
    Memory(Ref),
}

impl Object {
    /// The number of `stillkey_abi::object`.
    pub const fn type_number(&self) -> u32 {
        match self {
            Object::Channel(_) => object::CHANNEL,
            Object::Dir(_) => object::DIR,
            Object::File(_) => object::FILE,
            Object::Grant(_) => object::GRANT,
            Object::GrantControl(_) => object::GRANT_CONTROL,
            Object::Process(_) => object::PROCESS,
            Object::Diag => object::DIAG,
            Object::Console => object::CONSOLE,
            Object::Input => object::INPUT,
            Object::Link => object::LINK,
            Object::Memory(_) => object::MEMORY,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_put_in_is_found_by_its_reference() {
        let mut slab = Slab::new();
        assert!(slab.is_empty());
        let a = slab.insert('a').unwrap();
        assert!(!slab.is_empty());
        let b = slab.insert('b').unwrap();
        assert_ne!(a, b);
        assert_eq!((slab.get(a), slab.get(b)), (Some(&'a'), Some(&'b')));
        *slab.get_mut(a).unwrap() = 'c';
        assert_eq!(slab.get(a), Some(&'c'));
        assert_eq!(slab.len(), 2);
    }

    #[test]
    fn a_removed_reference_is_not_valid_again_after_its_place_is_reused() {
        let mut slab = Slab::new();
        let old = slab.insert(1).unwrap();
        let other = slab.insert(2).unwrap();
        assert_eq!(slab.remove(old), Some(1));
        assert_eq!(slab.get(old), None);
        assert_eq!(slab.remove(old), None);
        let new = slab.insert(3).unwrap();
        // The place is used again, under another generation.
        assert_eq!(new.index, old.index);
        assert_ne!(new.generation, old.generation);
        assert_eq!(slab.get(old), None);
        assert!(slab.get_mut(old).is_none());
        assert_eq!((slab.get(new), slab.get(other)), (Some(&3), Some(&2)));
        assert_eq!(slab.len(), 2);
    }

    #[test]
    fn a_reference_that_names_no_place_is_invalid() {
        let mut slab = Slab::new();
        let a = slab.insert(1).unwrap();
        assert_eq!(slab.get(Ref { index: 7, generation: a.generation }), None);
        assert_eq!(slab.get(Ref { index: a.index, generation: a.generation + 1 }), None);
        assert_eq!(slab.remove(Ref { index: u32::MAX, generation: 0 }), None);
    }

    #[test]
    fn insert_reports_failure_when_memory_is_short_and_changes_nothing() {
        let mut slab = Slab::with_limit(2);
        let a = slab.insert('a').unwrap();
        let b = slab.insert('b').unwrap();
        assert_eq!(slab.insert('c'), Err(NoMemory));
        assert_eq!((slab.len(), slab.get(a), slab.get(b)), (2, Some(&'a'), Some(&'b')));
        // A freed place makes room without new memory.
        slab.remove(a);
        let c = slab.insert('c').unwrap();
        assert_eq!((slab.get(c), slab.len()), (Some(&'c'), 2));
        assert_eq!(slab.insert('d'), Err(NoMemory));
    }

    #[test]
    fn every_live_entry_is_visited_with_its_reference() {
        let mut slab = Slab::new();
        let refs: Vec<Ref> = (0..5).map(|i| slab.insert(i * 10).unwrap()).collect();
        slab.remove(refs[1]);
        slab.remove(refs[3]);
        let seen: Vec<(Ref, i32)> = slab.iter().map(|(at, value)| (at, *value)).collect();
        assert_eq!(seen, [(refs[0], 0), (refs[2], 20), (refs[4], 40)]);
    }

    #[test]
    fn a_channel_end_knows_its_peer() {
        let channel = Ref { index: 3, generation: 1 };
        let end = End { channel, side: 0 };
        assert_eq!(end.peer(), End { channel, side: 1 });
        assert_eq!(end.peer().peer(), end);
    }

    #[test]
    fn every_object_has_the_type_number_of_the_interface() {
        use stillkey_abi::object;
        let end = End { channel: Ref { index: 0, generation: 1 }, side: 0 };
        let grant = GrantRef { slot: 0, serial: 1 };
        let all = [
            (Object::Channel(end), object::CHANNEL),
            (Object::Dir(Dir::ROOT), object::DIR),
            (Object::File(4), object::FILE),
            (Object::Grant(grant), object::GRANT),
            (Object::GrantControl(grant), object::GRANT_CONTROL),
            (Object::Process(1), object::PROCESS),
            (Object::Diag, object::DIAG),
            (Object::Console, object::CONSOLE),
            (Object::Input, object::INPUT),
            (Object::Link, object::LINK),
            (Object::Memory(Ref { index: 2, generation: 5 }), object::MEMORY),
        ];
        for (thing, number) in all {
            assert_eq!(thing.type_number(), number);
        }
        assert!(core::mem::size_of::<Object>() <= 16, "an item in a message is charged 24 bytes");
    }
}
