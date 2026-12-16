use alloc::alloc::{alloc, alloc_zeroed, dealloc};

use super::*;

struct Allocation {
    pointer: *mut u8,
    layout: Layout,
    pattern: u8,
}

impl Allocation {
    fn new(layout: Layout, pattern: u8) -> Self {
        // SAFETY: Every test requests a nonzero Layout. The successful result
        // is private until Drop, and both volatile stores are in its range.
        let pointer = unsafe {
            let pointer = alloc(layout);
            assert!(!pointer.is_null());
            let address = pointer.addr();
            assert!(address.is_multiple_of(layout.align()));
            assert!((HEAP_START as usize..HEAP_START as usize + CAPACITY).contains(&address));
            write_volatile(pointer, pattern);
            write_volatile(pointer.add(layout.size() - 1), pattern);
            pointer
        };
        Self {
            pointer,
            layout,
            pattern,
        }
    }
}

impl Drop for Allocation {
    fn drop(&mut self) {
        // SAFETY: Allocation owns both initialized bytes and supplies the
        // original layout and pointer to dealloc exactly once.
        unsafe {
            assert_eq!(read_volatile(self.pointer), self.pattern);
            assert_eq!(
                read_volatile(self.pointer.add(self.layout.size() - 1)),
                self.pattern
            );
            dealloc(self.pointer, self.layout);
        }
    }
}

pub fn self_test() {
    const CYCLES: usize = 10_000;
    const PAGE: usize = 4096;
    let mut slots: [Option<Allocation>; 32] = core::array::from_fn(|_| None);
    let mut random = 0x3d9a_d717_u32;
    for iteration in 0..CYCLES {
        random ^= random << 13;
        random ^= random >> 17;
        random ^= random << 5;
        let slot = random as usize % slots.len();
        drop(slots[slot].take());
        let size = 1 + ((random >> 8) as usize & 0x7ff);
        let align = 1 << ((random >> 24) as usize % 13);
        let layout = Layout::from_size_align(size, align).unwrap();
        let allocation = Allocation::new(layout, iteration as u8);
        let start = allocation.pointer.addr();
        assert!(slots.iter().flatten().all(|other| {
            let address = other.pointer.addr();
            address + other.layout.size() <= start || start + size <= address
        }));
        slots[slot] = Some(allocation);
    }
    drop(slots);
    let usage = HEAP.with_arena(|arena| arena.usage());
    assert_eq!((usage.live_bytes, usage.allocations), (0, 0));
    assert!(usage.peak_bytes > 0 && usage.peak_bytes <= CAPACITY);

    let page = Layout::from_size_align(PAGE, PAGE).unwrap();
    let two_pages = Layout::from_size_align(2 * PAGE, PAGE).unwrap();
    let entire = Layout::from_size_align(CAPACITY, CAPACITY).unwrap();
    let mut pages: [Option<Allocation>; CAPACITY / PAGE] =
        core::array::from_fn(|index| Some(Allocation::new(page, index as u8)));
    let full = HEAP.with_arena(|arena| arena.usage());
    assert_eq!(
        (full.live_bytes, full.allocations),
        (CAPACITY, CAPACITY / PAGE)
    );
    // SAFETY: The non-empty layout is valid. Call the allocator directly
    // because the compiler may assume infallibility for alloc::alloc calls.
    assert!(unsafe { HEAP.alloc(page) }.is_null());
    for slot in pages.iter_mut().skip(1).step_by(2) {
        drop(slot.take());
    }
    // SAFETY: The live allocation in every aligned pair must prevent a fit.
    assert!(unsafe { HEAP.alloc(two_pages) }.is_null());
    drop(pages);

    // SAFETY: The whole arena should have coalesced. The returned pointer is
    // checked before its initialized first and last bytes are read and freed.
    unsafe {
        let pointer = alloc_zeroed(entire);
        assert_eq!(pointer.addr(), HEAP_START as usize);
        assert_eq!(read_volatile(pointer), 0);
        assert_eq!(read_volatile(pointer.add(CAPACITY - 1)), 0);
        dealloc(pointer, entire);
    }
    let usage = HEAP.with_arena(|arena| arena.usage());
    assert_eq!(
        (usage.live_bytes, usage.allocations, usage.peak_bytes),
        (0, 0, CAPACITY)
    );
    serial::line(format_args!(
        "BNIX_HEAP_OK cycles={CYCLES} live={} allocations={} peak={} oom=1 coalesced=1",
        usage.live_bytes, usage.allocations, usage.peak_bytes
    ));
}
