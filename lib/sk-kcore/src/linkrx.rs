//! What the link's interrupt and `link_read` do with the bytes that arrive on
//! the second serial port, without the chip (docs/13 section 8.1). The
//! handler takes at most `DRAIN_LIMIT` bytes an interrupt, as the console's
//! does. Unlike the console's it drops nothing: when the ring is full the
//! chip's receive interrupt is turned off and what the chip holds stays
//! there, until a read has made room.

use stillkey_abi::LINK_RING;

use crate::rxring::RingOf;

/// The bytes the chip is asked for in one interrupt: a line that never runs
/// dry must not keep the kernel in the handler.
pub const DRAIN_LIMIT: usize = 1024;

/// What the handler does with the chip when it has taken what it takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum After {
    /// The chip has nothing more.
    Nothing,
    /// Bytes may be left in the chip, which is asked to raise its line
    /// again: an interrupt controller that looks at edges sees a new one.
    Rearm,
    /// The ring is full: the chip's receive interrupt is turned off, and
    /// what the chip holds stays there.
    Mask,
}

pub struct LinkRx {
    ring: RingOf<LINK_RING>,
    /// The chip's receive interrupt is off because the ring was full.
    masked: bool,
}

impl Default for LinkRx {
    fn default() -> LinkRx {
        LinkRx::new()
    }
}

impl LinkRx {
    pub const fn new() -> LinkRx {
        LinkRx { ring: RingOf::new(), masked: false }
    }

    /// The link's interrupt. `chip` gives the next byte the chip holds, if
    /// it holds one. It is not asked for a byte the ring has no place for.
    pub fn interrupt(&mut self, chip: &mut dyn FnMut() -> Option<u8>) -> After {
        let mut left = DRAIN_LIMIT;
        loop {
            if self.ring.is_full() {
                self.masked = true;
                return After::Mask;
            }
            if left == 0 {
                return After::Rearm;
            }
            let Some(byte) = chip() else {
                return After::Nothing;
            };
            self.ring.push(byte);
            left -= 1;
        }
    }

    /// `link_read`: the oldest bytes, as many as `out` takes. Gives how many
    /// those are, and whether the chip's receive interrupt is to be turned
    /// on again: it was off, and there is room now.
    pub fn read(&mut self, out: &mut [u8]) -> (usize, bool) {
        let count = self.ring.len().min(out.len());
        for slot in &mut out[..count] {
            *slot = self.ring.pop().expect("a byte that was counted");
        }
        let unmask = self.masked && count > 0;
        if unmask {
            self.masked = false;
        }
        (count, unmask)
    }

    pub fn len(&self) -> usize {
        self.ring.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ring.is_empty()
    }

    /// Whether the chip's receive interrupt is off.
    pub fn masked(&self) -> bool {
        self.masked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use stillkey_abi::LINK_RING;

    /// A chip that never runs dry: byte `n` is `n` modulo 251.
    fn endless() -> impl FnMut() -> Option<u8> {
        let mut next = 0u32;
        move || {
            next += 1;
            Some(((next - 1) % 251) as u8)
        }
    }

    fn take(rx: &mut LinkRx, most: usize) -> (Vec<u8>, bool) {
        let mut out = vec![0u8; most];
        let (count, unmask) = rx.read(&mut out);
        out.truncate(count);
        (out, unmask)
    }

    #[test]
    fn bytes_come_out_in_the_order_they_arrived() {
        let mut rx = LinkRx::new();
        assert!(rx.is_empty());
        assert_eq!(take(&mut rx, 16), (vec![], false));
        let mut chip: VecDeque<u8> = (*b"SK\x01\x01\x00\x01").into();
        assert_eq!(rx.interrupt(&mut || chip.pop_front()), After::Nothing);
        assert_eq!((rx.len(), chip.len()), (6, 0));
        // A read takes what fits and leaves the rest.
        assert_eq!(take(&mut rx, 2), (b"SK".to_vec(), false));
        assert_eq!(take(&mut rx, 100), (b"\x01\x01\x00\x01".to_vec(), false));
        assert!(rx.is_empty());
        // An interrupt that finds nothing changes nothing.
        assert_eq!(rx.interrupt(&mut || None), After::Nothing);
        assert!(rx.is_empty() && !rx.masked());
    }

    #[test]
    fn an_interrupt_takes_1024_bytes_at_most_and_asks_to_be_raised_again() {
        let mut rx = LinkRx::new();
        let mut chip = endless();
        assert_eq!(rx.interrupt(&mut chip), After::Rearm);
        assert_eq!((rx.len(), DRAIN_LIMIT), (1024, 1024));
        // The 1,025th byte is still the chip's.
        assert_eq!(chip(), Some((1024 % 251) as u8));
        // A chip that had exactly that many is asked once more, and has nothing.
        let mut rx = LinkRx::new();
        let mut chip: VecDeque<u8> = vec![7; 1024].into();
        assert_eq!(rx.interrupt(&mut || chip.pop_front()), After::Rearm);
        assert_eq!(rx.interrupt(&mut || chip.pop_front()), After::Nothing);
        assert_eq!(rx.len(), 1024);
    }

    #[test]
    fn a_full_ring_turns_the_interrupt_off_and_leaves_the_rest_in_the_chip() {
        let mut rx = LinkRx::new();
        let mut chip: VecDeque<u8> = (0..5000u32).map(|n| (n % 251) as u8).collect();
        for _ in 0..3 {
            assert_eq!(rx.interrupt(&mut || chip.pop_front()), After::Rearm);
            assert!(!rx.masked());
        }
        // The fourth fills the ring: no byte more is asked of the chip.
        assert_eq!(rx.interrupt(&mut || chip.pop_front()), After::Mask);
        assert_eq!((rx.len(), chip.len(), rx.masked()), (LINK_RING, 5000 - 4096, true));
        // An interrupt that comes all the same takes nothing.
        assert_eq!(rx.interrupt(&mut || chip.pop_front()), After::Mask);
        assert_eq!((rx.len(), chip.len()), (4096, 904));
    }

    #[test]
    fn a_read_from_a_ring_that_was_full_turns_the_interrupt_on_again_and_no_other_does() {
        let mut rx = LinkRx::new();
        let mut chip = endless();
        assert_eq!(rx.interrupt(&mut chip), After::Rearm);
        assert!(!take(&mut rx, 256).1, "the interrupt was never off");
        while rx.interrupt(&mut chip) != After::Mask {}
        assert!(rx.masked());
        // A read that takes nothing turns nothing on.
        assert_eq!(rx.read(&mut []), (0, false));
        assert!(rx.masked());
        let (bytes, unmask) = take(&mut rx, 1);
        assert_eq!((bytes.len(), unmask, rx.masked()), (1, true, false));
        // It is said once.
        assert!(!take(&mut rx, 256).1);
    }

    /// The emulated chip and the host's side of the line: the chip holds 16
    /// bytes and takes no more from the host while it is full.
    struct Line {
        host: VecDeque<u8>,
        fifo: VecDeque<u8>,
        /// The chip's receive interrupt is on.
        enabled: bool,
    }

    impl Line {
        fn fill(&mut self) {
            while self.fifo.len() < 16 {
                let Some(byte) = self.host.pop_front() else {
                    break;
                };
                self.fifo.push_back(byte);
            }
        }

        fn byte(&mut self) -> Option<u8> {
            let byte = self.fifo.pop_front();
            self.fill();
            byte
        }
    }

    #[test]
    fn nothing_is_lost_however_the_reader_and_the_host_take_turns() {
        let sent: Vec<u8> = (0..40_000u32).map(|n| (n.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        let mut line = Line { host: VecDeque::new(), fifo: VecDeque::new(), enabled: true };
        let mut rx = LinkRx::new();
        let (mut at, mut got, mut masks) = (0, Vec::new(), 0);
        let mut seed = 0x9E37_79B9u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as usize
        };
        while got.len() < sent.len() {
            // The host sends a burst.
            let burst = (next() % 3000).min(sent.len() - at);
            line.host.extend(&sent[at..at + burst]);
            at += burst;
            line.fill();
            // The chip asks while it may and has something.
            while line.enabled && !line.fifo.is_empty() {
                let before = rx.len();
                let after = rx.interrupt(&mut || line.byte());
                if after == After::Mask {
                    line.enabled = false;
                    masks += 1;
                }
                assert!(rx.len() - before <= DRAIN_LIMIT && rx.len() <= LINK_RING);
            }
            // The reader takes some, or sleeps through this round.
            if next() % 4 != 0 {
                let (bytes, unmask) = take(&mut rx, 1 + next() % 2000);
                got.extend(bytes);
                assert!(!unmask || !line.enabled, "it is turned on only when it was off");
                line.enabled |= unmask;
            }
        }
        assert!(got == sent, "every byte, once, in its order");
        assert!(masks > 0, "the ring was full at least once in this run");
        assert!(rx.is_empty() && line.host.is_empty() && line.fifo.is_empty());
    }
}
