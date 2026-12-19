//! The bytes that arrived from a device and that no program has read yet:
//! the serial console's (docs/11 section 8.12), the keyboard's, and the
//! link's (docs/13 section 8.1). The interrupt handler puts them in, the
//! read call takes them out, in the order they came. A byte that finds the
//! ring full is dropped and counted; the link's handler asks first
//! (`linkrx`), and drops none.

use stillkey_abi::CONSOLE_RING;

/// A ring of `N` bytes.
pub struct RingOf<const N: usize> {
    bytes: [u8; N],
    /// The place of the oldest byte.
    first: usize,
    len: usize,
    dropped: u64,
}

/// The console's ring, and the keyboard's.
pub type Ring = RingOf<CONSOLE_RING>;

impl<const N: usize> Default for RingOf<N> {
    fn default() -> RingOf<N> {
        RingOf::new()
    }
}

impl<const N: usize> RingOf<N> {
    pub const fn new() -> RingOf<N> {
        RingOf { bytes: [0; N], first: 0, len: 0, dropped: 0 }
    }

    /// Keeps the byte. `false` when the ring is full: the byte is dropped.
    pub fn push(&mut self, byte: u8) -> bool {
        if self.len == N {
            self.dropped = self.dropped.saturating_add(1);
            return false;
        }
        self.bytes[(self.first + self.len) % N] = byte;
        self.len += 1;
        true
    }

    /// The oldest byte, which leaves the ring.
    pub fn pop(&mut self) -> Option<u8> {
        if self.len == 0 {
            return None;
        }
        let byte = self.bytes[self.first];
        self.first = (self.first + 1) % N;
        self.len -= 1;
        Some(byte)
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Whether the next byte would be dropped.
    pub fn is_full(&self) -> bool {
        self.len == N
    }

    /// How many bytes found the ring full.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_come_out_in_the_order_they_went_in() {
        let mut ring = Ring::new();
        assert_eq!(ring.pop(), None);
        for byte in *b"grant 12\r" {
            assert!(ring.push(byte));
        }
        assert_eq!(ring.len(), 9);
        let out: Vec<u8> = core::iter::from_fn(|| ring.pop()).collect();
        assert_eq!(out, b"grant 12\r");
        assert!(ring.is_empty());
        assert_eq!(ring.dropped(), 0);
    }

    #[test]
    fn the_257th_byte_is_dropped_and_counted() {
        let mut ring = Ring::new();
        for index in 0..CONSOLE_RING {
            assert!(ring.push(index as u8));
        }
        assert!(!ring.push(0xEE));
        assert!(!ring.push(0xEF));
        assert_eq!((ring.len(), ring.dropped()), (CONSOLE_RING, 2));
        // What was kept is what came first.
        assert_eq!(ring.pop(), Some(0));
        assert!(ring.push(0x77));
        let out: Vec<u8> = core::iter::from_fn(|| ring.pop()).collect();
        assert_eq!(out.len(), CONSOLE_RING);
        assert_eq!((out[0], out[CONSOLE_RING - 2], out[CONSOLE_RING - 1]), (1, 255, 0x77));
    }

    #[test]
    fn the_order_holds_when_the_ring_wraps_many_times() {
        let mut ring = Ring::new();
        let (mut next_in, mut next_out) = (0u32, 0u32);
        for round in 0..1000 {
            for _ in 0..(round % 7 + 1) {
                if ring.push(next_in as u8) {
                    next_in += 1;
                }
            }
            for _ in 0..(round % 5 + 1) {
                if let Some(byte) = ring.pop() {
                    assert_eq!(byte, next_out as u8);
                    next_out += 1;
                }
            }
        }
        assert_eq!(ring.len() as u32, next_in - next_out);
        assert!(next_out > 2 * CONSOLE_RING as u32);
    }

    #[test]
    fn a_ring_of_another_size_holds_that_many_bytes_and_says_when_it_is_full() {
        let mut ring = RingOf::<4096>::new();
        for index in 0..4096u32 {
            assert!(!ring.is_full());
            assert!(ring.push(index as u8));
        }
        assert!(ring.is_full());
        assert_eq!((ring.len(), ring.dropped()), (4096, 0));
        assert!(!ring.push(0xEE));
        assert_eq!((ring.len(), ring.dropped()), (4096, 1));
        assert_eq!(ring.pop(), Some(0));
        assert!(!ring.is_full());
        let out: Vec<u8> = core::iter::from_fn(|| ring.pop()).collect();
        assert_eq!((out.len(), out[0], out[4094]), (4095, 1, 255));
    }

    #[test]
    fn the_console_s_ring_is_as_it_was() {
        let mut ring = Ring::new();
        assert!(!ring.is_full());
        for index in 0..CONSOLE_RING {
            ring.push(index as u8);
        }
        assert!(ring.is_full());
        assert_eq!(core::mem::size_of::<Ring>(), core::mem::size_of::<RingOf<256>>());
    }
}
