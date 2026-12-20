use super::*;
use crate::arch::irq_lock::test_interrupts_enabled;
use bnix_memory::{Extent, FRAME_BYTES, Plan, Region};
use std::collections::BTreeSet;
use std::sync::{Barrier, Mutex};

fn with_allocator(test: impl FnOnce(&mut FrameAllocator<'_>)) {
    let regions = [
        Region {
            base: 0,
            length: 40 * FRAME_BYTES,
            usable: true,
        },
        Region {
            base: 1 << 32,
            length: 40 * FRAME_BYTES,
            usable: true,
        },
    ];
    let plan = Plan::new(regions.into_iter()).unwrap();
    let metadata = plan.metadata();
    let mut extents = std::vec![Extent::default(); metadata.extent_slots];
    let mut bitmap = std::vec![0; metadata.bitmap_words];
    test(&mut plan.initialize(&mut extents, &mut bitmap).unwrap());
}

#[test]
fn shared_frame_handles_serialize_contending_access_and_restore_local_irqs() {
    with_allocator(|frames| {
        let before = frames.available();
        {
            let owner = SharedFrames::new(frames);
            let held = owner.allocator.try_lock().unwrap();
            assert!(!test_interrupts_enabled());
            let attempted = Barrier::new(2);
            std::thread::scope(|scope| {
                let owner = &owner;
                let attempted = &attempted;
                let peer = scope.spawn(move || {
                    assert!(test_interrupts_enabled());
                    // The first acquisition fails while the other CPU owns
                    // the real lock; its simulated local IF must be restored.
                    assert!(owner.allocator.try_lock().is_none());
                    assert!(test_interrupts_enabled());
                    attempted.wait();
                    let mut handle = owner;
                    let reserved = handle.allocate_batch::<4>().unwrap();
                    assert!(test_interrupts_enabled());
                    for frame in reserved {
                        handle.free(frame).unwrap();
                        assert!(test_interrupts_enabled());
                    }
                });
                attempted.wait();
                assert!(!test_interrupts_enabled());
                drop(held);
                assert!(test_interrupts_enabled());
                peer.join().unwrap();
            });
            let handle = &owner;
            assert_eq!(handle.available(), before);
            assert!(test_interrupts_enabled());
        }
        // The underlying exclusive owner becomes available after the scope.
        assert_eq!(frames.available(), before);
    });
}

#[test]
fn independent_shared_handles_conserve_distinct_single_and_batch_frames() {
    with_allocator(|frames| {
        let before = frames.available();
        {
            let owner = SharedFrames::new(frames);
            let phase = Barrier::new(4);
            let live = Mutex::new(BTreeSet::new());
            std::thread::scope(|scope| {
                for _ in 0..4 {
                    let mut handle = &owner;
                    let phase = &phase;
                    let live = &live;
                    scope.spawn(move || {
                        let batch = handle.allocate_batch::<4>().unwrap();
                        let single = handle.allocate().unwrap();
                        assert!(test_interrupts_enabled());
                        assert!(batch.windows(2).all(|pair| pair[0] < pair[1]));
                        {
                            let mut seen = live.lock().unwrap();
                            for frame in batch.into_iter().chain([single]) {
                                assert!(seen.insert(frame));
                            }
                        }
                        phase.wait();
                        assert_eq!(handle.available(), before - 20);
                        assert!(handle.allocate_batch::<81>().is_none());
                        assert_eq!(handle.free(0), Err(FreeError::Unmanaged));
                        assert_eq!(handle.available(), before - 20);
                        assert!(test_interrupts_enabled());
                        phase.wait();
                        for frame in batch.into_iter().chain([single]) {
                            handle.free(frame).unwrap();
                            assert_eq!(handle.free(frame), Err(FreeError::AlreadyFree));
                        }
                        phase.wait();
                        assert_eq!(handle.available(), before);
                        assert!(test_interrupts_enabled());
                    });
                }
            });
            assert_eq!(live.into_inner().unwrap().len(), 20);
        }
        assert_eq!(frames.available(), before);
    });
}

#[test]
fn context_counts_follow_only_their_successful_shared_operations() {
    with_allocator(|frames| {
        let before = frames.available();
        let owner = SharedFrames::new(frames);
        let mut first_handle = &owner;
        let mut second_handle = &owner;
        let mut unrelated = &owner;
        let mut first_owned = 0;
        let mut second_owned = 0;
        let mut first = AccountedFrames::new(&mut first_handle, &mut first_owned);
        let mut second = AccountedFrames::new(&mut second_handle, &mut second_owned);

        let root = first.allocate().unwrap();
        let private = first.allocate_batch::<3>().unwrap();
        let peer = second.allocate_batch::<2>().unwrap();
        let independent = unrelated.allocate().unwrap();
        assert_eq!(*first.owned, 4);
        assert_eq!(*second.owned, 2);
        assert_eq!(first.available(), before - 7);
        assert!(first.allocate_batch::<81>().is_none());
        assert_eq!(first.free(0), Err(FreeError::Unmanaged));
        assert_eq!(*first.owned, 4);
        assert_eq!(*second.owned, 2);
        assert_eq!(first.available(), before - 7);

        second.free(peer[0]).unwrap();
        assert_eq!(second.free(peer[0]), Err(FreeError::AlreadyFree));
        assert_eq!(*second.owned, 1);
        assert_eq!(*first.owned, 4);
        unrelated.free(independent).unwrap();
        assert_eq!(*first.owned, 4);
        assert_eq!(*second.owned, 1);
        for frame in private {
            first.free(frame).unwrap();
        }
        assert_eq!(*first.owned, 1);
        first.free(root).unwrap();
        second.free(peer[1]).unwrap();
        assert_eq!(first_owned, 0);
        assert_eq!(second_owned, 0);
        assert_eq!(unrelated.available(), before);
    });
}

#[test]
fn counter_overflow_and_underflow_fail_before_bitmap_mutation() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    with_allocator(|frames| {
        let available = frames.available();
        let mut owned = usize::MAX;
        let allocation = catch_unwind(AssertUnwindSafe(|| {
            let mut counted = AccountedFrames::new(frames, &mut owned);
            let _ = counted.allocate();
        }));
        assert!(allocation.is_err());
        let batch = catch_unwind(AssertUnwindSafe(|| {
            let mut counted = AccountedFrames::new(frames, &mut owned);
            let _ = counted.allocate_batch::<2>();
        }));
        assert!(batch.is_err());
        assert_eq!(owned, usize::MAX);
        assert_eq!(frames.available(), available);

        let frame = frames.allocate().unwrap();
        assert_eq!(frames.available(), available - 1);
        let mut zero = 0;
        let reclamation = catch_unwind(AssertUnwindSafe(|| {
            let mut counted = AccountedFrames::new(frames, &mut zero);
            counted.free(frame).unwrap();
        }));
        assert!(reclamation.is_err());
        assert_eq!(zero, 0);
        assert_eq!(frames.available(), available - 1);
        frames.free(frame).unwrap();
        assert_eq!(frames.available(), available);
    });
}
