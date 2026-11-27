//! What a process holds, in pages, and its limit (docs/10 section 8.3).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Pages of the program file's segments.
    Image,
    /// Pages from `mem_alloc`.
    Heap,
    Stack,
    /// Page tables of the lower half, and the top-level table.
    Tables,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counters {
    pub image: u64,
    pub heap: u64,
    pub stack: u64,
    pub tables: u64,
}

impl Counters {
    pub const fn total(&self) -> u64 {
        self.image + self.heap + self.stack + self.tables
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverLimit;

/// Bytes in a page: what one counted page weighs against a byte charge.
const PAGE_BYTES: u64 = 4096;

#[derive(Clone, Copy, Debug)]
pub struct Account {
    limit: u64,
    counters: Counters,
    /// Kernel memory used for the process (D-K-22): handle-table pages,
    /// channels, queued messages, grants. Counted against the same limit.
    kernel_bytes: u64,
}

impl Account {
    pub const fn new(limit_pages: u64) -> Account {
        Account {
            limit: limit_pages,
            counters: Counters { image: 0, heap: 0, stack: 0, tables: 0 },
            kernel_bytes: 0,
        }
    }

    /// Whether `pages` more pages and `bytes` more bytes stay within the limit.
    fn fits(&self, pages: u64, bytes: u64) -> bool {
        let Some(pages) = self.counters.total().checked_add(pages) else {
            return false;
        };
        let Some(bytes) = self.kernel_bytes.checked_add(bytes) else {
            return false;
        };
        let used = pages.checked_mul(PAGE_BYTES).and_then(|of_pages| of_pages.checked_add(bytes));
        used.is_some_and(|used| used <= self.limit.saturating_mul(PAGE_BYTES))
    }

    /// Counts `bytes` more of kernel memory, unless that would pass the
    /// limit: then nothing changes.
    pub fn charge_bytes(&mut self, bytes: u64) -> Result<(), OverLimit> {
        if !self.fits(0, bytes) {
            return Err(OverLimit);
        }
        self.kernel_bytes += bytes;
        Ok(())
    }

    /// Whether `charge_bytes(bytes)` would succeed.
    pub fn can_pay(&self, bytes: u64) -> bool {
        self.fits(0, bytes)
    }

    /// Counts `bytes` fewer.
    ///
    /// # Panics
    /// If the process was not charged that many: the kernel freed twice.
    pub fn credit_bytes(&mut self, bytes: u64) {
        self.kernel_bytes = self
            .kernel_bytes
            .checked_sub(bytes)
            .unwrap_or_else(|| panic!("credit of {bytes} kernel bytes below zero"));
    }

    pub const fn kernel_bytes(&self) -> u64 {
        self.kernel_bytes
    }

    /// The same in KiB, rounded up, as `ProcessRecord` shows it.
    pub const fn kernel_kib(&self) -> u32 {
        self.kernel_bytes.div_ceil(1024) as u32
    }

    fn slot(&mut self, kind: Kind) -> &mut u64 {
        match kind {
            Kind::Image => &mut self.counters.image,
            Kind::Heap => &mut self.counters.heap,
            Kind::Stack => &mut self.counters.stack,
            Kind::Tables => &mut self.counters.tables,
        }
    }

    /// Counts `pages` more, unless the sum would pass the limit: then
    /// nothing changes.
    pub fn charge(&mut self, kind: Kind, pages: u64) -> Result<(), OverLimit> {
        if !self.fits(pages, 0) {
            return Err(OverLimit);
        }
        *self.slot(kind) += pages;
        Ok(())
    }

    /// Counts `pages` fewer.
    ///
    /// # Panics
    /// If the process does not hold that many: the kernel freed a page twice.
    pub fn credit(&mut self, kind: Kind, pages: u64) {
        let slot = self.slot(kind);
        *slot = slot.checked_sub(pages).unwrap_or_else(|| panic!("credit of {pages} {kind:?} pages below zero"));
    }

    pub const fn counters(&self) -> Counters {
        self.counters
    }

    pub const fn total(&self) -> u64 {
        self.counters.total()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn charges_add_up_by_kind() {
        let mut account = Account::new(100);
        account.charge(Kind::Image, 4).unwrap();
        account.charge(Kind::Stack, 16).unwrap();
        account.charge(Kind::Tables, 7).unwrap();
        account.charge(Kind::Heap, 3).unwrap();
        assert_eq!(account.counters(), Counters { image: 4, heap: 3, stack: 16, tables: 7 });
        assert_eq!(account.total(), 30);
    }

    #[test]
    fn a_charge_that_would_pass_the_limit_changes_nothing() {
        let mut account = Account::new(10);
        account.charge(Kind::Heap, 6).unwrap();
        let before = account.counters();
        assert_eq!(account.charge(Kind::Heap, 5), Err(OverLimit));
        assert_eq!(account.charge(Kind::Tables, u64::MAX), Err(OverLimit));
        assert_eq!(account.counters(), before);
        // Exactly the limit is allowed.
        assert_eq!(account.charge(Kind::Tables, 4), Ok(()));
        assert_eq!(account.charge(Kind::Image, 1), Err(OverLimit));
    }

    #[test]
    fn a_credit_makes_room_again() {
        let mut account = Account::new(10);
        account.charge(Kind::Heap, 10).unwrap();
        account.credit(Kind::Heap, 4);
        assert_eq!(account.total(), 6);
        assert_eq!(account.charge(Kind::Heap, 4), Ok(()));
    }

    #[test]
    fn pages_and_bytes_add_up_against_one_limit() {
        let mut account = Account::new(4);
        account.charge(Kind::Heap, 2).unwrap();
        account.charge_bytes(4096).unwrap();
        account.charge_bytes(4000).unwrap();
        assert_eq!((account.total(), account.kernel_bytes()), (2, 8096));
        // 96 bytes are left: neither a page nor 97 bytes fit.
        assert_eq!(account.charge(Kind::Heap, 1), Err(OverLimit));
        assert_eq!(account.charge_bytes(97), Err(OverLimit));
        assert_eq!(account.charge_bytes(96), Ok(()));
        assert_eq!(account.charge_bytes(1), Err(OverLimit));
    }

    #[test]
    fn a_byte_charge_that_would_pass_the_limit_changes_nothing() {
        let mut account = Account::new(1);
        account.charge_bytes(4000).unwrap();
        let before = (account.counters(), account.kernel_bytes());
        assert_eq!(account.charge_bytes(97), Err(OverLimit));
        assert_eq!(account.charge_bytes(u64::MAX), Err(OverLimit));
        assert_eq!((account.counters(), account.kernel_bytes()), before);
    }

    #[test]
    fn a_byte_credit_makes_room_again() {
        let mut account = Account::new(1);
        account.charge_bytes(4096).unwrap();
        account.credit_bytes(512);
        assert_eq!(account.kernel_bytes(), 3584);
        assert_eq!(account.charge_bytes(512), Ok(()));
        assert_eq!(account.kernel_kib(), 4);
        account.credit_bytes(4095);
        assert_eq!(account.kernel_kib(), 1);
        account.credit_bytes(1);
        assert_eq!(account.kernel_kib(), 0);
    }

    #[test]
    #[should_panic(expected = "below zero")]
    fn a_byte_credit_below_zero_is_a_kernel_bug() {
        let mut account = Account::new(1);
        account.charge_bytes(10).unwrap();
        account.credit_bytes(11);
    }

    #[test]
    #[should_panic(expected = "below zero")]
    fn a_credit_below_zero_is_a_kernel_bug() {
        let mut account = Account::new(10);
        account.charge(Kind::Heap, 2).unwrap();
        account.credit(Kind::Stack, 1);
    }
}
