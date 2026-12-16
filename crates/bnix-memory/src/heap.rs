//! Bounded buddy allocation over a contiguous, independently mapped arena.

use core::alloc::Layout;

const MIN_BLOCK: usize = 16;

const FREE: u8 = 0;
const SPLIT: u8 = 1;
const USED: u8 = 2;
const FULL: u8 = 3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub live_bytes: usize,
    pub peak_bytes: usize,
    pub allocations: usize,
}

pub struct Arena<const METADATA: usize> {
    base: usize,
    // Four two-bit nodes per byte. Node zero is unused, so the rest hold
    // exactly one complete binary tree with two leaves per metadata byte.
    nodes: [u8; METADATA],
    usage: Usage,
}

impl<const METADATA: usize> Arena<METADATA> {
    pub const CAPACITY: usize = METADATA * 2 * MIN_BLOCK;

    pub const fn new(base: usize) -> Option<Self> {
        if !METADATA.is_power_of_two()
            || base == 0
            || !base.is_multiple_of(Self::CAPACITY)
            || base.checked_add(Self::CAPACITY).is_none()
        {
            return None;
        }
        Some(Self {
            base,
            nodes: [0; METADATA],
            usage: Usage {
                live_bytes: 0,
                peak_bytes: 0,
                allocations: 0,
            },
        })
    }

    pub fn usage(&self) -> Usage {
        self.usage
    }

    pub fn allocate(&mut self, layout: Layout) -> Option<usize> {
        let size = Self::block_size(layout)?;
        let offset = self.claim(1, Self::CAPACITY, size)?;
        self.usage.live_bytes += size;
        self.usage.allocations += 1;
        self.usage.peak_bytes = self.usage.peak_bytes.max(self.usage.live_bytes);
        Some(self.base + offset)
    }

    /// Release a live block at its original start and allocation order.
    pub fn release(&mut self, address: usize, layout: Layout) -> bool {
        let Some(size) = Self::block_size(layout) else {
            return false;
        };
        let Some(offset) = address.checked_sub(self.base) else {
            return false;
        };
        if offset >= Self::CAPACITY || !offset.is_multiple_of(size) {
            return false;
        }
        let mut node = 1;
        let mut span = Self::CAPACITY;
        while span > size {
            if !matches!(self.state(node), SPLIT | FULL) {
                return false;
            }
            span /= 2;
            node = node * 2 + usize::from(offset & span != 0);
        }
        if self.state(node) != USED {
            return false;
        }
        self.set(node, FREE);
        while node > 1 {
            node /= 2;
            self.refresh(node);
        }
        self.usage.live_bytes -= size;
        self.usage.allocations -= 1;
        true
    }

    fn block_size(layout: Layout) -> Option<usize> {
        let size = layout.size().max(layout.align()).max(MIN_BLOCK);
        (layout.size() != 0 && size <= Self::CAPACITY).then(|| size.next_power_of_two())
    }

    fn state(&self, node: usize) -> u8 {
        (self.nodes[node / 4] >> ((node % 4) * 2)) & 3
    }

    fn set(&mut self, node: usize, state: u8) {
        let shift = (node % 4) * 2;
        let entry = &mut self.nodes[node / 4];
        *entry = (*entry & !(3 << shift)) | (state << shift);
    }

    fn refresh(&mut self, node: usize) {
        let left = self.state(node * 2);
        let right = self.state(node * 2 + 1);
        self.set(
            node,
            match (left, right) {
                (FREE, FREE) => FREE,
                (USED | FULL, USED | FULL) => FULL,
                _ => SPLIT,
            },
        );
    }

    fn claim(&mut self, node: usize, span: usize, size: usize) -> Option<usize> {
        let state = self.state(node);
        if span == size {
            return (state == FREE).then(|| {
                self.set(node, USED);
                0
            });
        }
        if matches!(state, USED | FULL) {
            return None;
        }
        let half = span / 2;
        let offset = self.claim(node * 2, half, size).or_else(|| {
            self.claim(node * 2 + 1, half, size)
                .map(|offset| half + offset)
        })?;
        self.refresh(node);
        Some(offset)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: usize = 0x1000;
    type TestArena = Arena<16>;

    #[test]
    fn validates_layout_and_frees() {
        assert!(TestArena::new(BASE + 8).is_none());
        assert!(TestArena::new(usize::MAX - TestArena::CAPACITY + 1).is_none());
        assert!(Arena::<0>::new(BASE).is_none());
        let mut arena = TestArena::new(BASE).unwrap();
        let aligned = Layout::from_size_align(65, 128).unwrap();
        let other_order = Layout::from_size_align(32, 32).unwrap();
        assert_eq!(arena.allocate(Layout::from_size_align(0, 1).unwrap()), None);
        assert_eq!(
            arena.allocate(Layout::from_size_align(1, 1024).unwrap()),
            None
        );
        let address = arena.allocate(aligned).unwrap();
        assert!(address.is_multiple_of(128));
        assert!(!arena.release(address + 1, aligned));
        assert!(!arena.release(address, other_order));
        assert!(!arena.release(BASE - 16, aligned));
        assert!(arena.release(address, aligned));
        assert!(!arena.release(address, aligned));
        assert_eq!(
            arena.usage(),
            Usage {
                live_bytes: 0,
                peak_bytes: 128,
                allocations: 0
            }
        );
    }

    #[test]
    fn coalesces_only_free_buddies_and_recovers_from_oom() {
        let mut arena = TestArena::new(BASE).unwrap();
        let small = Layout::from_size_align(64, 16).unwrap();
        let pair = Layout::from_size_align(128, 16).unwrap();
        let whole = Layout::from_size_align(TestArena::CAPACITY, 16).unwrap();
        let blocks = core::array::from_fn::<_, 8, _>(|_| arena.allocate(small).unwrap());
        assert!(arena.allocate(small).is_none());
        assert!(arena.release(blocks[1], small));
        assert!(arena.release(blocks[2], small));
        assert!(arena.allocate(pair).is_none());
        assert!(arena.release(blocks[0], small));
        assert_eq!(arena.allocate(pair), Some(blocks[0]));
        assert!(arena.release(blocks[0], pair));
        for address in &blocks[3..] {
            assert!(arena.release(*address, small));
        }
        assert_eq!(arena.allocate(whole), Some(BASE));
        assert_eq!(arena.usage().live_bytes, TestArena::CAPACITY);
    }
}
