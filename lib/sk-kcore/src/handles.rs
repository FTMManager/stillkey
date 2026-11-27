//! A process's handle table (docs/11 section 8.1). A handle value names a
//! slot and the slot's generation, so a value that was closed stays invalid
//! when its slot is used again. The table grows by pages of 256 slots up to
//! the limit of the process's class; the kernel charges each page (D-K-22).

use alloc::vec::Vec;

use stillkey_abi::{HANDLE_PAGE_SLOTS, handle_generation, handle_slot, handle_value};

pub use crate::objects::NoMemory;

/// The last generation a slot can have; after it the slot is retired.
pub const LAST_GENERATION: u32 = 0xF_FFFF;

/// No slot is free: the caller must add a page first, if the limit allows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Full;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BadHandle;

#[derive(Clone, Copy)]
struct Slot<T> {
    held: Option<(T, u32)>,
    /// Of the handle that holds the slot, or held it last; 0: never used.
    generation: u32,
}

impl<T> Slot<T> {
    fn usable(&self) -> bool {
        self.held.is_none() && self.generation < LAST_GENERATION
    }
}

/// At most `limit` handles.
pub struct Table<T: Copy> {
    slots: Vec<Slot<T>>,
    limit: u32,
    len: u32,
}

impl<T: Copy> Table<T> {
    /// An empty table with no page yet.
    pub const fn new(limit: u32) -> Self {
        assert!(limit <= 1 << 12, "more slots than a handle value can name");
        Table { slots: Vec::new(), limit, len: 0 }
    }

    pub fn len(&self) -> usize {
        self.len as usize
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Slots the table has now.
    pub fn slots(&self) -> u32 {
        self.slots.len() as u32
    }

    /// Pages the table has now; the last may be cut short by the limit.
    pub fn pages(&self) -> u32 {
        self.slots().div_ceil(HANDLE_PAGE_SLOTS)
    }

    /// Slots that can be given out without a new page.
    pub fn free(&self) -> u32 {
        self.slots.iter().filter(|slot| slot.usable()).count() as u32
    }

    /// How many pages must be added before `more` handles fit; `None` when
    /// the limit does not allow them.
    pub fn pages_for(&self, more: u32) -> Option<u32> {
        let missing = more.saturating_sub(self.free());
        if missing > self.limit - self.slots() {
            return None;
        }
        Some((self.slots() + missing).div_ceil(HANDLE_PAGE_SLOTS) - self.pages())
    }

    /// Adds one page of slots. At the limit, or with no memory, nothing changes.
    pub fn grow(&mut self) -> Result<(), NoMemory> {
        let more = HANDLE_PAGE_SLOTS.min(self.limit - self.slots()) as usize;
        if more == 0 {
            return Err(NoMemory);
        }
        self.slots.try_reserve_exact(more).map_err(|_| NoMemory)?;
        self.slots.resize(self.slots.len() + more, Slot { held: None, generation: 0 });
        Ok(())
    }

    /// Stores an object with its rights in the lowest free slot and returns
    /// the handle value.
    pub fn insert(&mut self, object: T, rights: u32) -> Result<u32, Full> {
        let index = self.slots.iter().position(Slot::usable).ok_or(Full)?;
        let slot = &mut self.slots[index];
        slot.generation += 1;
        slot.held = Some((object, rights));
        self.len += 1;
        Ok(handle_value(index as u32, slot.generation).expect("a slot or generation out of range"))
    }

    fn slot_of(&self, value: u32) -> Result<usize, BadHandle> {
        let index = handle_slot(value) as usize;
        let slot = self.slots.get(index).ok_or(BadHandle)?;
        // A slot that was never used has generation 0, which no value carries
        // together with a held object.
        if slot.held.is_some() && slot.generation == handle_generation(value) { Ok(index) } else { Err(BadHandle) }
    }

    /// The object and the rights behind a handle value.
    pub fn get(&self, value: u32) -> Result<(T, u32), BadHandle> {
        let index = self.slot_of(value)?;
        self.slots[index].held.ok_or(BadHandle)
    }

    pub fn set_rights(&mut self, value: u32, rights: u32) -> Result<(), BadHandle> {
        let index = self.slot_of(value)?;
        let held = self.slots[index].held.as_mut().ok_or(BadHandle)?;
        held.1 = rights;
        Ok(())
    }

    /// Closes a handle. Its value is not valid again.
    pub fn remove(&mut self, value: u32) -> Result<(T, u32), BadHandle> {
        let index = self.slot_of(value)?;
        let held = self.slots[index].held.take().ok_or(BadHandle)?;
        self.len -= 1;
        Ok(held)
    }

    /// Closes the handle in the lowest slot at or after `slot` and returns
    /// that slot with the object and its rights. A caller that passes the
    /// returned slot plus one each time closes every handle in slot order,
    /// without holding the table in between.
    pub fn take_from(&mut self, slot: u32) -> Option<(u32, T, u32)> {
        let index = (slot as usize..self.slots.len()).find(|&index| self.slots[index].held.is_some())?;
        let (object, rights) = self.slots[index].held.take()?;
        self.len -= 1;
        Some((index as u32, object, rights))
    }

    /// Every handle with its object and rights, in slot order.
    pub fn entries(&self) -> impl Iterator<Item = (u32, T, u32)> + '_ {
        self.slots.iter().enumerate().filter_map(|(index, slot)| {
            let (object, rights) = slot.held?;
            Some((handle_value(index as u32, slot.generation)?, object, rights))
        })
    }

    /// Every handle value, in slot order.
    pub fn values(&self) -> impl Iterator<Item = u32> + '_ {
        self.entries().map(|(value, _, _)| value)
    }

    #[cfg(test)]
    fn set_generation_for_test(&mut self, index: usize, generation: u32) {
        self.slots[index].generation = generation;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn table(limit: u32) -> Table<char> {
        let mut table = Table::new(limit);
        table.grow().unwrap();
        table
    }

    #[test]
    fn take_from_closes_the_handles_in_slot_order() {
        let mut table = table(256);
        let a = table.insert('a', 1).unwrap();
        let b = table.insert('b', 2).unwrap();
        let c = table.insert('c', 3).unwrap();
        table.remove(b).unwrap();
        assert_eq!(table.take_from(0), Some((0, 'a', 1)));
        assert_eq!(table.take_from(1), Some((2, 'c', 3)));
        assert_eq!(table.take_from(3), None);
        assert_eq!(table.take_from(0), None);
        assert!(table.is_empty());
        assert_eq!((table.get(a), table.get(c)), (Err(BadHandle), Err(BadHandle)));
        // A slot that was taken is given out again with a new generation.
        assert_eq!(table.insert('d', 0), Ok(0x2000));
    }

    #[test]
    fn values_are_slot_and_generation_and_the_first_is_0x1000() {
        let mut table = table(256);
        assert!(table.is_empty());
        let first = table.insert('a', 0x100).unwrap();
        let second = table.insert('b', 0x300).unwrap();
        assert_eq!((first, second), (0x1000, 0x1001));
        assert_eq!(first, stillkey_abi::FIRST_HANDLE);
        assert_eq!(table.get(first), Ok(('a', 0x100)));
        assert_eq!(table.get(second), Ok(('b', 0x300)));
        assert_eq!(table.len(), 2);
    }

    #[test]
    fn a_table_without_a_page_holds_nothing() {
        let mut table = Table::<char>::new(256);
        assert_eq!(table.insert('a', 0), Err(Full));
        assert_eq!((table.slots(), table.pages(), table.free()), (0, 0, 0));
        assert_eq!(table.pages_for(1), Some(1));
        table.grow().unwrap();
        assert_eq!((table.slots(), table.pages(), table.free()), (256, 1, 256));
        assert_eq!(table.pages_for(1), Some(0));
    }

    #[test]
    fn slots_are_given_out_lowest_first_with_a_new_generation() {
        let mut table = table(256);
        let values: Vec<u32> = "abcd".chars().map(|c| table.insert(c, 0).unwrap()).collect();
        assert_eq!(values, [0x1000, 0x1001, 0x1002, 0x1003]);
        table.remove(0x1002).unwrap();
        table.remove(0x1001).unwrap();
        // The lowest free slot, one generation on: the values of N02.
        assert_eq!(table.insert('e', 0), Ok(0x2001));
        assert_eq!(table.insert('f', 0), Ok(0x2002));
        assert_eq!(table.insert('g', 0), Ok(0x1004));
    }

    #[test]
    fn a_closed_value_is_bad_after_its_slot_is_used_again() {
        let mut table = table(256);
        let old = table.insert('a', 7).unwrap();
        assert_eq!(table.remove(old), Ok(('a', 7)));
        assert_eq!(table.get(old), Err(BadHandle));
        assert_eq!(table.remove(old), Err(BadHandle));
        assert_eq!(table.set_rights(old, 1), Err(BadHandle));
        let new = table.insert('b', 0).unwrap();
        assert_ne!(new, old);
        assert_eq!(table.get(old), Err(BadHandle));
        assert_eq!(table.get(new), Ok(('b', 0)));
        assert_eq!(table.len(), 1);
    }

    #[test]
    fn the_257th_handle_of_an_app_table_is_refused() {
        let mut table = table(256);
        for i in 0..256 {
            assert_eq!(table.insert('x', 0), Ok(0x1000 + i));
        }
        assert_eq!(table.insert('y', 0), Err(Full));
        // No page can be added at the limit.
        assert_eq!(table.pages_for(1), None);
        assert_eq!(table.grow(), Err(NoMemory));
        assert_eq!((table.len(), table.slots()), (256, 256));
        table.remove(0x1005).unwrap();
        assert_eq!(table.insert('z', 0), Ok(0x2005));
    }

    #[test]
    fn a_system_table_grows_by_pages_to_4096() {
        let mut table = Table::<u32>::new(4096);
        assert_eq!(table.pages_for(300), Some(2));
        for page in 0..16 {
            table.grow().unwrap();
            assert_eq!(table.slots(), 256 * (page + 1));
        }
        assert_eq!(table.grow(), Err(NoMemory));
        for i in 0..4096 {
            assert_eq!(table.insert(i, 0), Ok(0x1000 + i));
        }
        assert_eq!(table.insert(0, 0), Err(Full));
        assert_eq!(table.get(0x1FFF), Ok((4095, 0)));
        assert_eq!(table.pages_for(1), None);
    }

    #[test]
    fn a_limit_that_is_no_whole_page_ends_the_last_page_early() {
        let mut table = Table::<u32>::new(300);
        table.grow().unwrap();
        // 256 slots are free; the second page can add 44 and no more.
        assert_eq!(table.pages_for(256), Some(0));
        assert_eq!(table.pages_for(300), Some(1));
        assert_eq!(table.pages_for(301), None);
        table.grow().unwrap();
        assert_eq!((table.slots(), table.pages()), (300, 2));
        assert_eq!(table.grow(), Err(NoMemory));
    }

    #[test]
    fn how_many_pages_a_number_of_new_handles_needs() {
        let mut table = table(4096);
        assert_eq!(table.pages_for(0), Some(0));
        assert_eq!(table.pages_for(256), Some(0));
        assert_eq!(table.pages_for(257), Some(1));
        for _ in 0..250 {
            table.insert('x', 0).unwrap();
        }
        assert_eq!((table.free(), table.pages_for(6), table.pages_for(7)), (6, Some(0), Some(1)));
        assert_eq!(table.pages_for(3846), Some(15));
        assert_eq!(table.pages_for(3847), None);
    }

    #[test]
    fn nothing_but_its_two_handles_is_valid() {
        let mut table = table(256);
        let held = [table.insert('a', 0).unwrap(), table.insert('b', 0).unwrap()];
        for value in 0..=4095 {
            assert_eq!(table.get(value), Err(BadHandle), "value {value:#x}");
            assert_eq!(table.remove(value), Err(BadHandle));
        }
        let mut state = stillkey_abi::guess::SEED;
        for _ in 0..stillkey_abi::guess::COUNT {
            let value = stillkey_abi::guess::next(&mut state);
            assert_eq!(table.get(value), Err(BadHandle), "value {value:#x}");
        }
        // The same slots under every other generation of the sweep's range.
        for value in 4096..=8191 {
            assert_eq!(table.get(value).is_ok(), held.contains(&value), "value {value:#x}");
        }
        assert_eq!(table.get(u32::MAX), Err(BadHandle));
        assert_eq!(table.len(), 2);
    }

    #[test]
    fn rights_can_be_set_and_the_values_listed_in_slot_order() {
        let mut table = table(256);
        let a = table.insert('a', 0b111).unwrap();
        let b = table.insert('b', 0b1).unwrap();
        let c = table.insert('c', 0).unwrap();
        table.set_rights(a, 0b101).unwrap();
        assert_eq!(table.get(a), Ok(('a', 0b101)));
        table.remove(b).unwrap();
        assert_eq!(table.values().collect::<Vec<_>>(), [a, c]);
        assert_eq!(table.entries().collect::<Vec<_>>(), [(a, 'a', 0b101), (c, 'c', 0)]);
    }

    #[test]
    fn a_slot_that_ran_out_of_generations_is_retired() {
        let mut table = table(256);
        table.set_generation_for_test(0, LAST_GENERATION - 1);
        let last = table.insert('a', 0).unwrap();
        assert_eq!(last, LAST_GENERATION << 12);
        table.remove(last).unwrap();
        // Slot 0 is never given out again; it no longer counts as free.
        assert_eq!(table.insert('b', 0), Ok(0x1001));
        assert_eq!(table.free(), 254);
        assert_eq!(table.get(last), Err(BadHandle));
    }
}
