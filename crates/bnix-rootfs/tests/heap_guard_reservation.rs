//! Cargo builds this file as its own host executable. Keep the allocator
//! isolated from the library test harness and from every production target.
#![cfg(feature = "alloc")]

use bnix_gpt::Geometry;
use bnix_rootfs::{
    Checkpoint,
    publication_guard::{Counts, Error, HeapError, HeapGuard, Snapshot},
    space::Extent,
};
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    num::NonZeroU64,
    ptr,
};

const BLOCKS: u64 = 131_072;
const BANK: Layout = Layout::new::<[u64; 2048]>();

#[derive(Clone, Copy, Default)]
struct Probe {
    refuse: usize,
    requests: usize,
    live: [usize; 4],
    released: usize,
    unexpected: bool,
}

thread_local! {
    // Constant, destructor-free TLS. The allocator must never allocate, lock,
    // format diagnostics or unwind while inspecting a request. Other threads
    // and the inactive harness always use System without fault injection.
    static PROBE: Cell<Option<Probe>> = const { Cell::new(None) };
}

fn observe(action: impl FnOnce(&mut Probe)) {
    let _ = PROBE.try_with(|cell| {
        if let Some(mut trace) = cell.get() {
            action(&mut trace);
            cell.set(Some(trace));
        }
    });
}

#[global_allocator]
static ALLOCATOR: Instrumented = Instrumented;

struct Instrumented;

// SAFETY: A refused reservation returns null without acquiring storage. All
// other calls forward the original pointer and layout unchanged to System.
// Addresses are compared for accounting only, never reconstructed or read.
unsafe impl GlobalAlloc for Instrumented {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let mut refuse = false;
        observe(|probe| {
            probe.requests = probe.requests.saturating_add(1);
            probe.unexpected |= layout != BANK;
            refuse = layout == BANK && probe.requests == probe.refuse;
        });
        if refuse {
            return ptr::null_mut();
        }
        // SAFETY: This is the original nonzero layout from the caller.
        let block = unsafe { System.alloc(layout) };
        observe(|probe| {
            probe.unexpected |= block.is_null() || probe.live.contains(&block.addr());
            if let Some(entry) = probe.live.iter_mut().find(|entry| **entry == 0) {
                *entry = block.addr();
            } else {
                probe.unexpected = true;
            }
        });
        block
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        observe(|probe| {
            probe.unexpected |= layout != BANK;
            if let Some(entry) = probe.live.iter_mut().find(|entry| **entry == block.addr()) {
                *entry = 0;
                probe.released = probe.released.saturating_add(1);
            } else {
                probe.unexpected = true;
            }
        });
        // SAFETY: Only allocations returned by System reach this call, with
        // their original layout. The probe never frees a block itself.
        unsafe { System.dealloc(block, layout) };
    }
}

fn checkpoint(generation: u64, root_lba: u64) -> Checkpoint {
    Checkpoint {
        volume: [0x43; 16],
        generation: NonZeroU64::new(generation).unwrap(),
        root_lba,
        root_checksum: 1,
    }
}

#[test]
fn publication_guard_retires_every_owned_bank_on_each_reservation_failure() {
    let geometry = Geometry::new(512, BLOCKS).unwrap();
    let state = Snapshot {
        slot: 1,
        current: checkpoint(8, 3),
        previous: checkpoint(7, 2),
    };
    let claims = [Extent { start: 2, end: 4 }];
    let short = Err(HeapError::Guard(Error::Geometry));
    let invalid = Err(HeapError::Guard(Error::Inventory));
    // A short cap, each failed reservation, an invalid scan after allocation,
    // then a usable owner. No assertion formatting during observation.
    for (refuse, cap, previous, expected, requests, frees) in [
        (0, BLOCKS - 1, &claims[..], short, 0, 0),
        (1, BLOCKS, &claims[..], Err(HeapError::Allocation), 1, 0),
        (2, BLOCKS, &claims[..], Err(HeapError::Allocation), 2, 1),
        (3, BLOCKS, &claims[..], Err(HeapError::Allocation), 3, 2),
        (4, BLOCKS, &claims[..], Err(HeapError::Allocation), 4, 3),
        (0, BLOCKS, &[], invalid, 4, 4),
        (0, BLOCKS, &claims[..], Ok(state), 4, 4),
    ] {
        PROBE.with(|cell| {
            cell.set(Some(Probe {
                refuse,
                ..Probe::default()
            }))
        });
        let result = HeapGuard::new_heap(geometry, state, &claims, previous, cap);
        let held = PROBE.with(Cell::get).unwrap();
        let observed = result.map(|guard| {
            let status = (
                guard.finish(),
                guard.check_stage(2),
                guard.check_stage(3),
                guard.check_stage(BLOCKS - 1),
            );
            (guard.snapshot(), status)
        });
        let retired = PROBE.with(Cell::take).unwrap();
        assert!(
            !retired.unexpected,
            "unexpected address or layout at reservation {refuse}"
        );
        assert_eq!((held.requests, retired.requests), (requests, requests));
        assert_eq!(retired.released, frees);
        assert_eq!(retired.live, [0; 4]);
        assert_eq!(observed.map(|row| row.0), expected);
        if let Ok((_, status)) = observed {
            assert_eq!(held.released, 0);
            assert!(held.live.iter().all(|address| *address != 0));
            assert_eq!(
                status,
                (
                    Ok(Counts::default()),
                    Err(Error::Protected),
                    Err(Error::Protected),
                    Ok(())
                )
            );
        } else {
            assert_eq!(held.released, frees);
            assert_eq!(held.live, [0; 4]);
        }
    }
}
