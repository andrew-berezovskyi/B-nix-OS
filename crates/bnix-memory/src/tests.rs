extern crate std;

use super::*;
use std::collections::BTreeSet;
use std::vec;

const HIGH: u64 = 1 << 32;

fn region(base: u64, pages: u64, usable: bool) -> Region {
    Region {
        base,
        length: pages * FRAME_BYTES,
        usable,
    }
}

fn sample() -> [Region; 3] {
    [
        region(0, 5, true),
        region(5 * FRAME_BYTES, 1, false),
        region(HIGH, 67, true),
    ]
}

fn with_allocator(test: impl FnOnce(&mut FrameAllocator<'_>, Metadata)) {
    let plan = Plan::new(sample().into_iter()).unwrap();
    let metadata = plan.metadata();
    let mut extents = vec![Extent::default(); metadata.extent_slots];
    let mut words = vec![u64::MAX; metadata.bitmap_words];
    let mut allocator = plan.initialize(&mut extents, &mut words).unwrap();
    test(&mut allocator, metadata);
}

#[test]
fn skips_zero_reserved_holes_and_metadata_through_exhaustion() {
    with_allocator(|frames, metadata| {
        assert_eq!(metadata.base, FRAME_BYTES);
        assert_eq!(frames.free(0), Err(FreeError::Unmanaged));
        assert_eq!(frames.free(metadata.base), Err(FreeError::Unmanaged));
        assert_eq!(frames.free(5 * FRAME_BYTES), Err(FreeError::Unmanaged));
        assert_eq!(frames.free(6 * FRAME_BYTES), Err(FreeError::Unmanaged));
        assert_eq!(frames.free(HIGH - FRAME_BYTES), Err(FreeError::Unmanaged));
        assert_eq!(frames.free(HIGH + 1), Err(FreeError::Unaligned));
        assert_eq!(frames.capacity(), 70);
        for expected in (2..5)
            .map(|page| page * FRAME_BYTES)
            .chain((0..67).map(|page| HIGH + page * FRAME_BYTES))
        {
            assert_eq!(frames.allocate(), Some(expected));
        }
        assert_eq!(frames.allocate(), None);
        assert_eq!(frames.available(), 0);
        assert_eq!(frames.free(HIGH), Ok(()));
        assert_eq!(frames.free(HIGH), Err(FreeError::AlreadyFree));
        assert_eq!(frames.allocate(), Some(HIGH));
        assert_eq!(frames.allocate(), None);
    });
}

#[test]
fn honors_threshold_alignment_and_frees_only_managed_frames() {
    with_allocator(|frames, _| {
        assert_eq!(
            frames.allocate_at_or_above(HIGH + 1),
            Some(HIGH + FRAME_BYTES)
        );
        assert_eq!(frames.allocate_at_or_above(u64::MAX), None);
        assert_eq!(frames.allocate_at_or_above(HIGH + 67 * FRAME_BYTES), None);
        assert_eq!(frames.allocate(), Some(8192));
        assert_eq!(frames.free(HIGH), Err(FreeError::AlreadyFree));
        assert_eq!(frames.allocate_at_or_above(HIGH - FRAME_BYTES), Some(HIGH));
    });
}

#[test]
fn rejects_bad_map_inputs() {
    for input in [
        [region(0, 3, true), region(2 * FRAME_BYTES, 1, false)],
        [region(0, 3, false), region(2 * FRAME_BYTES, 3, true)],
        [region(0, 3, true), region(2 * FRAME_BYTES, 3, true)],
    ] {
        assert_eq!(
            Plan::new(input.into_iter()).err(),
            Some(InitError::OverlappingUsable)
        );
    }
    for input in [
        region(u64::MAX, 1, false),
        region(1, 3, true),
        region(FRAME_BYTES, 0, true),
    ] {
        assert_eq!(
            Plan::new([input].into_iter()).err(),
            Some(InitError::InvalidMap)
        );
    }
    assert_eq!(
        Plan::new([region(HIGH, 2, true), region(0, 2, true)].into_iter()).err(),
        Some(InitError::InvalidMap)
    );
    assert_eq!(
        Plan::new([region(0, 2, true)].into_iter()).err(),
        Some(InitError::NoFreeFrames)
    );
    assert!(
        Plan::new(
            [
                region(0, 3, false),
                region(FRAME_BYTES, 3, false),
                region(HIGH, 3, true)
            ]
            .into_iter()
        )
        .is_ok()
    );
}

#[test]
fn metadata_must_fit_wholly_in_one_usable_range() {
    let fragmented = (1..=500).map(|i| region(i * 3 * FRAME_BYTES, 1, true));
    assert_eq!(
        Plan::new(fragmented).err(),
        Some(InitError::NoMetadataSpace)
    );
    let plan = Plan::new(sample().into_iter()).unwrap();
    assert_eq!(
        plan.initialize(&mut [], &mut []).err(),
        Some(InitError::WrongStorageSize)
    );
}

#[test]
fn randomized_allocations_match_an_independent_model() {
    with_allocator(|frames, _| {
        let mut live = BTreeSet::new();
        let mut random = 0x819c_54fdu32;
        for _ in 0..30_000 {
            random ^= random << 13;
            random ^= random >> 17;
            random ^= random << 5;
            if random % 7 < 4 {
                if let Some(frame) = frames.allocate() {
                    assert!(live.insert(frame));
                } else {
                    assert_eq!(live.len(), frames.capacity());
                }
            } else if let Some(frame) = live
                .iter()
                .nth((random >> 8) as usize % live.len().max(1))
                .copied()
            {
                frames.free(frame).unwrap();
                assert_eq!(frames.free(frame), Err(FreeError::AlreadyFree));
                live.remove(&frame);
            }
            assert_eq!(live.len() + frames.available(), frames.capacity());
        }
        for frame in live {
            frames.free(frame).unwrap();
        }
        assert_eq!(frames.available(), frames.capacity());
    });
}

#[test]
fn exact_batch_reserves_sparse_frames_and_preserves_state_on_exhaustion() {
    with_allocator(|frames, _| {
        let original = frames.bitmap.to_vec();
        let hint = frames.first_word;
        assert_eq!(frames.allocate_batch::<71>(), None);
        assert_eq!(frames.allocate_batch::<0>(), Some([]));
        frames.free_batch(&[]).unwrap();
        assert_eq!(&*frames.bitmap, original.as_slice());
        assert_eq!(frames.first_word, hint);
        assert_eq!(frames.available(), 70);

        let batch = frames.allocate_batch::<70>().unwrap();
        assert!(
            batch.into_iter().eq((2..5)
                .map(|page| page * FRAME_BYTES)
                .chain((0..67).map(|page| HIGH + page * FRAME_BYTES)))
        );
        let full = frames.bitmap.to_vec();
        let full_hint = frames.first_word;
        assert_eq!(frames.allocate_batch::<1>(), None);
        assert_eq!(&*frames.bitmap, full.as_slice());
        assert_eq!(frames.first_word, full_hint);
        assert_eq!(frames.available(), 0);
        frames.free_batch(&batch).unwrap();
        assert_eq!(frames.available(), frames.capacity());
        assert_eq!(&*frames.bitmap, original.as_slice());
        assert_eq!(frames.first_word, hint);
        assert_eq!(frames.allocate_batch::<70>(), Some(batch));
        frames.free_batch(&batch).unwrap();
    });
}

#[test]
fn batch_order_survives_interleaved_single_operations_and_bitmap_words() {
    with_allocator(|frames, _| {
        let high = frames
            .allocate_at_or_above(HIGH + 64 * FRAME_BYTES)
            .unwrap();
        let low = frames.allocate_batch::<4>().unwrap();
        assert_eq!(
            low,
            [2 * FRAME_BYTES, 3 * FRAME_BYTES, 4 * FRAME_BYTES, HIGH]
        );
        let middle = frames.allocate_batch::<60>().unwrap();
        assert!(
            middle
                .into_iter()
                .eq((1..=60).map(|page| HIGH + page * FRAME_BYTES))
        );
        let boundary = frames.allocate_batch::<2>().unwrap();
        assert_eq!(boundary, [HIGH + 61 * FRAME_BYTES, HIGH + 62 * FRAME_BYTES]);
        assert_eq!(frames.first_word, 1);
        frames.free(low[1]).unwrap();
        frames.free(high).unwrap();
        assert_eq!(frames.first_word, 0);
        let reused = frames.allocate_batch::<3>().unwrap();
        assert_eq!(reused, [low[1], HIGH + 63 * FRAME_BYTES, high]);
        assert_eq!(frames.available(), 2);
        let last = frames.allocate_batch::<2>().unwrap();
        assert_eq!(last, [HIGH + 65 * FRAME_BYTES, HIGH + 66 * FRAME_BYTES]);
        assert_eq!(frames.available(), 0);
        for live in [
            &[low[0], low[2], low[3]][..],
            &middle[..],
            &boundary[..],
            &reused[..],
            &last[..],
        ] {
            frames.free_batch(live).unwrap();
        }
        assert_eq!(frames.available(), frames.capacity());
        assert_eq!(frames.allocate(), Some(low[0]));
        frames.free(low[0]).unwrap();
    });
}

fn assert_batch_refused(frames: &mut FrameAllocator<'_>, batch: &[u64], error: BatchFreeError) {
    let original = frames.bitmap.to_vec();
    let available = frames.available();
    let hint = frames.first_word;
    assert_eq!(frames.free_batch(batch), Err(error));
    assert_eq!(&*frames.bitmap, original.as_slice());
    assert_eq!(frames.available(), available);
    assert_eq!(frames.first_word, hint);
}

#[test]
fn invalid_batch_reclamation_retains_every_live_prefix_and_search_hint() {
    with_allocator(|frames, metadata| {
        let [a, b, c, d] = frames.allocate_batch::<4>().unwrap();
        frames.free(d).unwrap();
        assert_batch_refused(
            frames,
            &[a, b, d],
            BatchFreeError::Frame {
                index: 2,
                error: FreeError::AlreadyFree,
            },
        );
        assert_batch_refused(
            frames,
            &[a, c, 5 * FRAME_BYTES],
            BatchFreeError::Frame {
                index: 2,
                error: FreeError::Unmanaged,
            },
        );
        assert_batch_refused(
            frames,
            &[a, c, d + 1],
            BatchFreeError::Frame {
                index: 2,
                error: FreeError::Unaligned,
            },
        );
        assert_batch_refused(
            frames,
            &[a, b, b],
            BatchFreeError::NotStrictlyIncreasing { index: 2 },
        );
        assert_batch_refused(
            frames,
            &[a, c, b],
            BatchFreeError::NotStrictlyIncreasing { index: 2 },
        );
        assert_batch_refused(
            frames,
            &[metadata.base, a],
            BatchFreeError::Frame {
                index: 0,
                error: FreeError::Unmanaged,
            },
        );
        frames.free_batch(&[a, b, c]).unwrap();
        assert_eq!(frames.available(), frames.capacity());
        assert_eq!(frames.allocate_batch::<4>(), Some([a, b, c, d]));
        frames.free_batch(&[a, b, c, d]).unwrap();
    });
}
