use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::ptr::{null_mut, read_volatile, with_exposed_provenance_mut, write_volatile};
use core::sync::atomic::{AtomicBool, Ordering};

use bnix_memory::{FrameAllocator, heap::Arena};

use super::paging::{Error, HEAP_START, Tables};
use crate::arch::serial;

type HeapArena = Arena<8192>;
pub(crate) const CAPACITY: usize = HeapArena::CAPACITY;

struct KernelHeap {
    ready: AtomicBool,
    locked: AtomicBool,
    arena: UnsafeCell<HeapArena>,
}

#[global_allocator]
static HEAP: KernelHeap = KernelHeap {
    ready: AtomicBool::new(false),
    locked: AtomicBool::new(false),
    arena: UnsafeCell::new(HeapArena::new(HEAP_START as usize).expect("aligned kernel heap")),
};

// SAFETY: The lock serializes all accesses to arena. Interrupt, exception,
// and panic handlers do not allocate or enter the heap lock.
unsafe impl Sync for KernelHeap {}

impl KernelHeap {
    fn with_arena<T>(&self, f: impl FnOnce(&mut HeapArena) -> T) -> T {
        while self.locked.swap(true, Ordering::Acquire) {
            while self.locked.load(Ordering::Relaxed) {
                core::hint::spin_loop();
            }
        }
        // SAFETY: This holder is the sole accessor until the release below.
        // Callbacks are internal and never allocate, reenter, or unwind.
        let result = f(unsafe { &mut *self.arena.get() });
        self.locked.store(false, Ordering::Release);
        result
    }
}

// SAFETY: The initialized arena covers exclusively owned RW/NX mappings for
// the kernel's lifetime. The buddy core returns disjoint aligned blocks and
// bookkeeping is serialized by the lock. Pre-initialization allocation fails.
unsafe impl GlobalAlloc for KernelHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !self.ready.load(Ordering::Acquire) {
            return null_mut();
        }
        self.with_arena(|arena| arena.allocate(layout))
            .map_or(null_mut(), with_exposed_provenance_mut)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // The GlobalAlloc caller supplies the original pointer and layout.
        self.with_arena(|arena| arena.release(ptr.addr(), layout));
    }
}

/// The snapshot releases the heap lock before returning to the scheduler.
#[cfg(not(feature = "vm-test"))]
pub(crate) fn usage() -> bnix_memory::heap::Usage {
    assert!(HEAP.ready.load(Ordering::Acquire));
    HEAP.with_arena(|arena| arena.usage())
}

pub fn init(tables: &mut Tables, frames: &mut FrameAllocator<'_>) -> Result<(), Error> {
    if HEAP.ready.load(Ordering::Relaxed) {
        return Err(Error::AlreadyMapped);
    }
    tables.map_heap(frames)?;
    HEAP.ready.store(true, Ordering::Release);
    probe();
    serial::line(format_args!(
        "BNIX_HEAP_READY base={HEAP_START:#x} bytes={CAPACITY}"
    ));
    Ok(())
}

fn probe() {
    let layout = Layout::new::<u64>();
    // SAFETY: Layout is non-empty. The successful allocation gives exclusive
    // access to eight aligned bytes until they are released with that layout.
    unsafe {
        let pointer = alloc::alloc::alloc_zeroed(layout).cast::<u64>();
        assert!(!pointer.is_null());
        assert_eq!(read_volatile(pointer), 0);
        write_volatile(pointer, 0x27a9_85db_6370_49c1);
        assert_eq!(read_volatile(pointer), 0x27a9_85db_6370_49c1);
        alloc::alloc::dealloc(pointer.cast(), layout);
    }
    assert_eq!(HEAP.with_arena(|arena| arena.usage().allocations), 0);
}

#[cfg(feature = "vm-test")]
mod test;

#[cfg(feature = "vm-test")]
pub use test::self_test;
