//! `Memory` objects and the places a process maps them (docs/12 sections 8.1
//! and 8.4). An object is a run of whole pages with a count of references:
//! one for every handle, one for every item of a queued message that carries
//! it, and one for every mapping. Its frames go back when the count reaches
//! zero, and not before. The kernel supplies the frames and the page tables;
//! what is kept, counted and given back is decided here.

use alloc::vec::Vec;

use stillkey_abi::{MAPPINGS_MAX, MEMORY_STEP, PAGE_SIZE, USER_SHARED_BASE, USER_SHARED_SLOT, memory_charge};

use crate::objects::{NoMemory, Ref, Slab};

enum Backing {
    /// The frames the object has so far, in the order of its pages.
    Frames(Vec<u64>),
    /// A range of a device from this physical address: never zeroed, never
    /// freed, charged to nobody.
    Device(u64),
}

struct Memory {
    backing: Backing,
    pages: u64,
    references: u32,
    /// The PID that pays for the object; 0 for a device range.
    maker: u64,
}

impl Memory {
    /// Pages that have their frame.
    fn backed(&self) -> u64 {
        match &self.backing {
            Backing::Frames(frames) => frames.len() as u64,
            Backing::Device(_) => self.pages,
        }
    }
}

/// What the last reference to an object leaves: the frames to free, and the
/// charge to give back to the process that paid it.
#[derive(Debug, PartialEq, Eq)]
pub struct Freed {
    pub frames: Vec<u64>,
    pub maker: u64,
    pub charge: u64,
}

pub struct Memories {
    all: Slab<Memory>,
}

impl Default for Memories {
    fn default() -> Self {
        Memories::new()
    }
}

impl Memories {
    pub const fn new() -> Self {
        Memories { all: Slab::new() }
    }

    /// A store of at most `limit` objects, for a test.
    pub const fn with_limit(limit: usize) -> Self {
        Memories { all: Slab::with_limit(limit) }
    }

    pub fn len(&self) -> usize {
        self.all.len()
    }

    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// A new object of `pages` pages that process `maker` pays for, with one
    /// reference and no frame yet. The list of its frames has its full room
    /// from the start, so that backing it never needs kernel memory. With no
    /// memory nothing changes.
    pub fn create(&mut self, pages: u64, maker: u64) -> Result<Ref, NoMemory> {
        let mut frames = Vec::new();
        frames.try_reserve_exact(usize::try_from(pages).map_err(|_| NoMemory)?).map_err(|_| NoMemory)?;
        self.all.insert(Memory { backing: Backing::Frames(frames), pages, references: 1, maker })
    }

    /// An object over `pages` pages of a device from `phys`, with one
    /// reference.
    pub fn device(&mut self, phys: u64, pages: u64) -> Result<Ref, NoMemory> {
        self.all.insert(Memory { backing: Backing::Device(phys), pages, references: 1, maker: 0 })
    }

    /// How many frames the next step of backing takes: what is missing, and
    /// at most `MEMORY_STEP` (D-K-30). 0 for an object that is whole, and for
    /// a reference that names nothing.
    pub fn step(&self, at: Ref) -> u64 {
        self.all.get(at).map_or(0, |memory| (memory.pages - memory.backed()).min(MEMORY_STEP / PAGE_SIZE))
    }

    /// Gives the object its next frame.
    ///
    /// # Panics
    /// If the object is whole or the reference names nothing: the kernel
    /// counted wrongly.
    pub fn back(&mut self, at: Ref, frame: u64) {
        let memory = self.all.get_mut(at).expect("a frame for no object");
        let pages = memory.pages;
        match &mut memory.backing {
            Backing::Frames(frames) if (frames.len() as u64) < pages => frames.push(frame),
            _ => panic!("a frame for an object that is whole"),
        }
    }

    /// Whether every page has its frame. Only then can the object be mapped.
    pub fn is_whole(&self, at: Ref) -> bool {
        self.all.get(at).is_some_and(|memory| memory.backed() == memory.pages)
    }

    pub fn pages(&self, at: Ref) -> Option<u64> {
        Some(self.all.get(at)?.pages)
    }

    pub fn is_device(&self, at: Ref) -> bool {
        self.all.get(at).is_some_and(|memory| matches!(memory.backing, Backing::Device(_)))
    }

    /// The physical address of page `page`, if the object has it.
    pub fn frame(&self, at: Ref, page: u64) -> Option<u64> {
        let memory = self.all.get(at)?;
        match &memory.backing {
            Backing::Frames(frames) => frames.get(usize::try_from(page).ok()?).copied(),
            Backing::Device(phys) => (page < memory.pages).then(|| phys + page * PAGE_SIZE),
        }
    }

    /// One reference more: a second handle, or a mapping.
    ///
    /// # Panics
    /// If the reference names nothing.
    pub fn retain(&mut self, at: Ref) {
        self.all.get_mut(at).expect("a reference to no object").references += 1;
    }

    /// One reference fewer. The last one removes the object and returns what
    /// it leaves.
    pub fn release(&mut self, at: Ref) -> Option<Freed> {
        let memory = self.all.get_mut(at)?;
        memory.references -= 1;
        if memory.references != 0 {
            return None;
        }
        let memory = self.all.remove(at)?;
        Some(match memory.backing {
            Backing::Frames(frames) => Freed { frames, maker: memory.maker, charge: memory_charge(memory.pages) },
            Backing::Device(_) => Freed { frames: Vec::new(), maker: 0, charge: 0 },
        })
    }
}

/// One mapping of a process: the object and how many pages of it are mapped,
/// which is all of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mapped {
    pub memory: Ref,
    pub pages: u64,
}

/// The places a process has for mappings (D-K-31).
pub struct Slots {
    taken: [Option<Mapped>; MAPPINGS_MAX],
}

impl Default for Slots {
    fn default() -> Self {
        Slots::new()
    }
}

impl Slots {
    pub const fn new() -> Self {
        Slots { taken: [None; MAPPINGS_MAX] }
    }

    /// Where the mapping in `slot` starts.
    pub const fn base(slot: usize) -> u64 {
        USER_SHARED_BASE + slot as u64 * USER_SHARED_SLOT
    }

    /// The lowest slot that holds nothing.
    pub fn free(&self) -> Option<usize> {
        self.taken.iter().position(Option::is_none)
    }

    /// # Panics
    /// If the slot is taken: the kernel did not ask [`Slots::free`].
    pub fn put(&mut self, slot: usize, mapped: Mapped) {
        assert!(self.taken[slot].is_none(), "mapping slot {slot} is taken");
        self.taken[slot] = Some(mapped);
    }

    /// The slot whose mapping starts at `addr` and has the pages that `len`
    /// bytes round up to, as `memory_create` rounds a length.
    pub fn find(&self, addr: u64, len: u64) -> Option<usize> {
        let offset = addr.checked_sub(USER_SHARED_BASE)?;
        if offset % USER_SHARED_SLOT != 0 || len == 0 {
            return None;
        }
        let slot = usize::try_from(offset / USER_SHARED_SLOT).ok()?;
        let mapped = self.taken.get(slot)?.as_ref()?;
        (len.div_ceil(PAGE_SIZE) == mapped.pages).then_some(slot)
    }

    pub fn take(&mut self, slot: usize) -> Option<Mapped> {
        self.taken.get_mut(slot)?.take()
    }

    /// The lowest slot that holds a mapping: what a process that ends gives
    /// up next.
    pub fn first(&self) -> Option<usize> {
        self.taken.iter().position(Option::is_some)
    }

    /// The pages mapped in all slots: `shared_pages` of the process.
    pub fn pages(&self) -> u64 {
        self.taken.iter().flatten().map(|mapped| mapped.pages).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: u64 = MEMORY_STEP / PAGE_SIZE;

    fn whole(memories: &mut Memories, pages: u64, maker: u64) -> Ref {
        let at = memories.create(pages, maker).unwrap();
        for page in 0..pages {
            memories.back(at, 0x10_0000 + page * PAGE_SIZE);
        }
        at
    }

    #[test]
    fn a_new_object_is_backed_a_step_at_a_time() {
        let mut memories = Memories::new();
        let at = memories.create(2 * STEP + 88, 7).unwrap();
        assert_eq!((memories.pages(at), memories.is_whole(at), memories.len()), (Some(2 * STEP + 88), false, 1));
        for expected in [STEP, STEP, 88] {
            assert_eq!(memories.step(at), expected);
            assert!(!memories.is_whole(at));
            for _ in 0..expected {
                memories.back(at, 0x20_0000);
            }
        }
        assert_eq!((memories.step(at), memories.is_whole(at)), (0, true));
    }

    #[test]
    fn an_object_that_is_not_whole_frees_exactly_what_it_has() {
        let mut memories = Memories::new();
        let at = memories.create(3 * STEP, 7).unwrap();
        for page in 0..STEP {
            memories.back(at, 0x40_0000 + page * PAGE_SIZE);
        }
        assert!(!memories.is_whole(at));
        // The pages it has so far can be found; the others cannot.
        assert_eq!(memories.frame(at, STEP - 1), Some(0x40_0000 + (STEP - 1) * PAGE_SIZE));
        assert_eq!(memories.frame(at, STEP), None);
        let freed = memories.release(at).unwrap();
        assert_eq!(freed.frames.len() as u64, STEP);
        assert_eq!((freed.frames[0], freed.frames[STEP as usize - 1]), (0x40_0000, 0x40_0000 + (STEP - 1) * PAGE_SIZE));
        assert_eq!((freed.maker, freed.charge), (7, memory_charge(3 * STEP)));
        assert!(memories.is_empty());
    }

    #[test]
    fn a_reference_from_a_mapping_keeps_the_frames() {
        let mut memories = Memories::new();
        let at = whole(&mut memories, 4, 9);
        // A mapping, and then the handle closes.
        memories.retain(at);
        assert_eq!(memories.release(at), None);
        assert_eq!(memories.frame(at, 3), Some(0x10_0000 + 3 * PAGE_SIZE));
        assert_eq!(memories.frame(at, 4), None);
        // The mapping goes: now the frames do.
        let freed = memories.release(at).unwrap();
        assert_eq!(freed.frames, [0x10_0000, 0x10_1000, 0x10_2000, 0x10_3000]);
        assert_eq!((freed.maker, freed.charge), (9, memory_charge(4)));
    }

    #[test]
    fn a_reference_that_was_released_names_nothing() {
        let mut memories = Memories::new();
        let old = whole(&mut memories, 1, 3);
        assert!(memories.release(old).is_some());
        let new = whole(&mut memories, 2, 3);
        assert_eq!(new.index, old.index);
        assert_eq!((memories.pages(old), memories.frame(old, 0), memories.step(old)), (None, None, 0));
        assert!(!memories.is_whole(old));
        assert_eq!(memories.release(old), None);
        assert_eq!((memories.pages(new), memories.len()), (Some(2), 1));
    }

    #[test]
    fn a_device_range_is_never_freed_and_is_charged_to_nobody() {
        let mut memories = Memories::new();
        let at = memories.device(0x8000_0000, 3).unwrap();
        assert!(memories.is_device(at) && memories.is_whole(at));
        assert_eq!(memories.step(at), 0);
        assert_eq!((memories.frame(at, 0), memories.frame(at, 2)), (Some(0x8000_0000), Some(0x8000_2000)));
        assert_eq!(memories.frame(at, 3), None);
        assert_eq!(memories.release(at), Some(Freed { frames: Vec::new(), maker: 0, charge: 0 }));
        let other = whole(&mut memories, 1, 3);
        assert!(!memories.is_device(other));
    }

    #[test]
    fn the_charge_is_per_page_and_for_the_object() {
        assert_eq!(memory_charge(1), 4096 + 8 + 256);
        assert_eq!(memory_charge(4096), 4096 * 4104 + 256);
    }

    #[test]
    fn with_no_room_for_one_more_object_nothing_changes() {
        let mut memories = Memories::with_limit(1);
        let at = memories.create(2, 1).unwrap();
        assert_eq!(memories.create(2, 1), Err(NoMemory));
        assert_eq!(memories.device(0x8000_0000, 1), Err(NoMemory));
        assert_eq!((memories.len(), memories.pages(at)), (1, Some(2)));
    }

    #[test]
    #[should_panic(expected = "whole")]
    fn one_frame_too_many_is_a_kernel_bug() {
        let mut memories = Memories::new();
        let at = whole(&mut memories, 2, 1);
        memories.back(at, 0x30_0000);
    }

    fn mapped(index: u32, pages: u64) -> Mapped {
        Mapped { memory: Ref { index, generation: 1 }, pages }
    }

    #[test]
    fn a_slot_starts_at_the_shared_base_and_is_128_mib_from_the_next() {
        assert_eq!(Slots::base(0), 0x2_0000_0000);
        assert_eq!(Slots::base(1) - Slots::base(0), 128 << 20);
        assert_eq!(Slots::base(MAPPINGS_MAX - 1), 0x2_0000_0000 + 31 * (128 << 20));
    }

    #[test]
    fn the_33rd_mapping_is_refused_and_a_slot_given_back_is_used_again() {
        let mut slots = Slots::new();
        assert_eq!(slots.first(), None);
        for index in 0..MAPPINGS_MAX {
            let slot = slots.free().unwrap();
            assert_eq!(slot, index);
            slots.put(slot, mapped(index as u32, 1));
        }
        assert_eq!(slots.free(), None);
        assert_eq!(slots.take(5), Some(mapped(5, 1)));
        assert_eq!(slots.take(5), None);
        assert_eq!(slots.free(), Some(5));
        assert_eq!(slots.first(), Some(0));
    }

    #[test]
    #[should_panic(expected = "taken")]
    fn a_slot_is_not_given_twice() {
        let mut slots = Slots::new();
        slots.put(0, mapped(0, 1));
        slots.put(0, mapped(1, 1));
    }

    #[test]
    fn unmap_must_name_exactly_one_mapping() {
        let mut slots = Slots::new();
        slots.put(0, mapped(0, 1));
        slots.put(2, mapped(1, 3));
        let base = Slots::base(2);
        assert_eq!(slots.find(base, 3 * PAGE_SIZE), Some(2));
        // A length rounds up to pages as it does when an object is made.
        assert_eq!(slots.find(base, 2 * PAGE_SIZE + 1), Some(2));
        assert_eq!(slots.find(base, 2 * PAGE_SIZE), None);
        assert_eq!(slots.find(base, 3 * PAGE_SIZE + 1), None);
        assert_eq!(slots.find(base, 0), None);
        assert_eq!(slots.find(base + PAGE_SIZE, 2 * PAGE_SIZE), None);
        assert_eq!(slots.find(base - PAGE_SIZE, 3 * PAGE_SIZE), None);
        // An empty slot, an address below the first slot, and one past the last.
        assert_eq!(slots.find(Slots::base(1), PAGE_SIZE), None);
        assert_eq!(slots.find(0, PAGE_SIZE), None);
        assert_eq!(slots.find(Slots::base(MAPPINGS_MAX - 1) + USER_SHARED_SLOT, PAGE_SIZE), None);
        assert_eq!(slots.find(u64::MAX - 4095, u64::MAX), None);
    }

    #[test]
    fn the_pages_a_process_has_mapped_are_counted() {
        let mut slots = Slots::new();
        assert_eq!(slots.pages(), 0);
        slots.put(3, mapped(0, 1024));
        slots.put(7, mapped(0, 1024));
        slots.put(1, mapped(1, 5));
        assert_eq!((slots.pages(), slots.first()), (2053, Some(1)));
        slots.take(1);
        assert_eq!((slots.pages(), slots.first()), (2048, Some(3)));
        let _ = USER_SHARED_BASE;
    }
}
