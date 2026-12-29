use super::*;
use core::num::NonZeroU64;

const BLOCKS: u64 = 69_632;
const WORDS: usize = 1_088;
const INITIAL: [Extent; 6] = [
    extent(2, 4),
    extent(4, 11),
    extent(13, 15),
    extent(63, 65),
    extent(256, 33_024),
    extent(36_000, 68_768),
];
const FIRST: [Extent; 6] = [
    extent(3, 4),
    extent(4, 10),
    extent(13, 19),
    extent(63, 65),
    extent(256, 33_024),
    extent(36_001, 68_768),
];
const SECOND: [Extent; 6] = [
    extent(2, 3),
    extent(4, 10),
    extent(13, 19),
    extent(63, 66),
    extent(256, 33_024),
    extent(36_001, 68_768),
];

const fn extent(start: u64, end: u64) -> Extent {
    Extent { start, end }
}
fn geometry() -> Geometry {
    Geometry::new(512, BLOCKS).unwrap()
}
fn checkpoint(generation: u64, root_lba: u64) -> Checkpoint {
    Checkpoint {
        volume: [0x42; 16],
        generation: NonZeroU64::new(generation).unwrap(),
        root_lba,
        root_checksum: root_lba as u32,
    }
}
fn snapshot() -> Snapshot {
    Snapshot {
        slot: 1,
        current: checkpoint(12, 3),
        previous: checkpoint(7, 2),
    }
}
fn wire(checkpoint: Checkpoint) -> [u8; 512] {
    let mut bytes = [0; 512];
    checkpoint.encode(geometry(), &mut bytes).unwrap();
    bytes
}
fn heap() -> HeapGuard {
    HeapGuard::new_heap(geometry(), snapshot(), &INITIAL, &INITIAL, BLOCKS).unwrap()
}
fn inline() -> Guard<WORDS> {
    Guard::new(geometry(), snapshot(), &INITIAL, &INITIAL).unwrap()
}
fn banks(guard: &HeapGuard) -> [(*const u64, usize); 4] {
    let mut banks = [
        &guard.current.0,
        &guard.previous.0,
        &guard.staged.0,
        &guard.pending.0,
    ]
    .map(|bank| {
        assert_eq!(bank.len(), WORDS);
        (bank.as_ptr(), bank.capacity())
    });
    banks.sort_unstable_by_key(|(pointer, _)| *pointer);
    banks
}
fn compare(inline: &Guard<WORDS>, heap: &HeapGuard) {
    assert_eq!(inline.snapshot, heap.snapshot);
    assert_eq!(inline.counts, heap.counts);
    assert_eq!(inline.phase, heap.phase);
    assert_eq!(inline.in_flight, heap.in_flight);
    assert_eq!(inline.pending_checkpoint, heap.pending_checkpoint);
    assert_eq!(inline.poisoned, heap.poisoned);
    assert_eq!(inline.current.0.as_slice(), heap.current.0.as_slice());
    assert_eq!(inline.previous.0.as_slice(), heap.previous.0.as_slice());
    assert_eq!(inline.staged.0.as_slice(), heap.staged.0.as_slice());
    assert_eq!(inline.pending.0.as_slice(), heap.pending.0.as_slice());
}
fn stage<B: AsRef<[u64]> + AsMut<[u64]>>(guard: &mut GuardCore<B>, lba: u64) {
    guard.begin_stage(lba).unwrap();
    guard.ack_write(lba).unwrap();
}
fn root_flush<B: AsRef<[u64]> + AsMut<[u64]>>(guard: &mut GuardCore<B>) {
    assert_eq!(guard.begin_flush(), Ok(FlushKind::Root));
    guard.ack_root_flush().unwrap();
}
fn checkpoint_flush<B: AsRef<[u64]> + AsMut<[u64]>>(
    guard: &mut GuardCore<B>,
    candidate: Checkpoint,
    claims: &[Extent],
) -> Snapshot {
    let old = guard.snapshot();
    let slot = 1 - old.slot;
    assert_eq!(
        guard.checkpoint_candidate(u64::from(slot), &wire(candidate)),
        Ok(candidate)
    );
    guard
        .begin_checkpoint(u64::from(slot), &wire(candidate), claims)
        .unwrap();
    guard.ack_write(u64::from(slot)).unwrap();
    assert_eq!(guard.begin_flush(), Ok(FlushKind::Checkpoint));
    Snapshot {
        slot,
        current: candidate,
        previous: old.current,
    }
}

#[test]
fn failed_second_publication_counts_only_acknowledged_barriers() {
    for checkpoint_phase in [false, true] {
        let mut guard = heap();
        for lba in [15, 16, 17, 18] {
            stage(&mut guard, lba);
        }
        root_flush(&mut guard);
        let first = checkpoint_flush(&mut guard, checkpoint(13, 18), &FIRST);
        guard.ack_final_flush(first).unwrap();
        for lba in [2, 65] {
            stage(&mut guard, lba);
        }
        let pending = if checkpoint_phase {
            root_flush(&mut guard);
            Some(checkpoint_flush(&mut guard, checkpoint(14, 2), &SECOND))
        } else {
            assert_eq!(guard.begin_flush(), Ok(FlushKind::Root));
            None
        };
        let completed = Counts {
            writes: 7 + u64::from(checkpoint_phase),
            flushes: 2 + u64::from(checkpoint_phase),
            commits: 1,
        };
        assert_eq!(guard.counts(), completed);
        guard.poison();
        let late = match pending {
            Some(observed) => guard.ack_final_flush(observed),
            None => guard.ack_root_flush(),
        };
        assert_eq!(late, Err(Error::Poisoned));
        assert_eq!(guard.snapshot(), first);
        assert_eq!(guard.counts(), completed);
        assert_eq!(guard.finish(), Err(Error::Poisoned));
    }
}

#[test]
fn heap_and_inline_rotate_exact_large_fixture_inventories_twice_without_reallocation() {
    let (mut inline, mut heap) = (inline(), heap());
    let storage = banks(&heap);
    compare(&inline, &heap);
    for lba in [15, 16, 17, 18] {
        stage(&mut inline, lba);
        stage(&mut heap, lba);
        compare(&inline, &heap);
    }
    root_flush(&mut inline);
    root_flush(&mut heap);
    compare(&inline, &heap);
    let candidate = checkpoint(13, 18);
    let observed = checkpoint_flush(&mut inline, candidate, &FIRST);
    assert_eq!(checkpoint_flush(&mut heap, candidate, &FIRST), observed);
    compare(&inline, &heap);
    inline.ack_final_flush(observed).unwrap();
    heap.ack_final_flush(observed).unwrap();
    compare(&inline, &heap);
    assert_eq!(banks(&heap), storage);
    assert!(heap.previous.contains(36_000));
    assert!(!heap.current.contains(36_000));
    assert!(heap.current.contains(63) && heap.current.contains(64));
    assert!(heap.pending.is_empty() && heap.staged.is_empty());

    // The discarded generation-seven root is reusable only after publication.
    // The second newly owned data block touches another bitmap word and the
    // old report's first sector remains reserved by generation twelve.
    for lba in [2, 65] {
        stage(&mut inline, lba);
        stage(&mut heap, lba);
        compare(&inline, &heap);
    }
    root_flush(&mut inline);
    root_flush(&mut heap);
    let candidate = checkpoint(14, 2);
    let observed = checkpoint_flush(&mut inline, candidate, &SECOND);
    assert_eq!(checkpoint_flush(&mut heap, candidate, &SECOND), observed);
    inline.ack_final_flush(observed).unwrap();
    heap.ack_final_flush(observed).unwrap();
    compare(&inline, &heap);
    assert_eq!(banks(&heap), storage);
    assert_eq!(
        heap.finish(),
        Ok(Counts {
            writes: 8,
            flushes: 4,
            commits: 2
        })
    );
    assert!(!heap.previous.contains(36_000) && !heap.current.contains(36_000));
    assert!(heap.pending.is_empty() && heap.staged.is_empty());
}

fn authoritative(guard: &HeapGuard) -> (Snapshot, Counts, [Vec<u64>; 3]) {
    (
        guard.snapshot(),
        guard.counts(),
        [
            guard.current.0.clone(),
            guard.previous.0.clone(),
            guard.staged.0.clone(),
        ],
    )
}

#[test]
fn prospective_inventory_failure_preserves_authoritative_banks_and_counts() {
    for (claims, expected) in [
        (
            &[extent(3, 4), extent(13, 19), extent(18, 20)][..],
            Error::Inventory,
        ),
        (&[extent(3, 4), extent(13, 20)][..], Error::Reachability),
    ] {
        let (mut inline, mut heap) = (inline(), heap());
        let storage = banks(&heap);
        for lba in [15, 16, 17, 18] {
            stage(&mut inline, lba);
            stage(&mut heap, lba);
        }
        root_flush(&mut inline);
        root_flush(&mut heap);
        let before = authoritative(&heap);
        let candidate = wire(checkpoint(13, 18));
        assert_eq!(
            inline.begin_checkpoint(0, &candidate, claims),
            Err(expected)
        );
        assert_eq!(heap.begin_checkpoint(0, &candidate, claims), Err(expected));
        compare(&inline, &heap);
        assert_eq!(authoritative(&heap), before);
        assert_eq!(banks(&heap), storage);
        assert_eq!(heap.pending_checkpoint, None);
        assert_eq!(heap.begin_stage(20), Err(Error::Poisoned));
        assert_eq!(heap.finish(), Err(Error::Poisoned));
    }
}

#[test]
fn rejected_final_observation_never_rotates_or_reuses_backing() {
    let (mut inline, mut heap) = (inline(), heap());
    let storage = banks(&heap);
    for lba in [15, 16, 17, 18] {
        stage(&mut inline, lba);
        stage(&mut heap, lba);
    }
    root_flush(&mut inline);
    root_flush(&mut heap);
    let observed = checkpoint_flush(&mut inline, checkpoint(13, 18), &FIRST);
    assert_eq!(
        checkpoint_flush(&mut heap, checkpoint(13, 18), &FIRST),
        observed
    );
    let before = authoritative(&heap);
    let wrong = Snapshot {
        current: Checkpoint {
            root_checksum: 999,
            ..observed.current
        },
        ..observed
    };
    assert_eq!(inline.ack_final_flush(wrong), Err(Error::Snapshot));
    assert_eq!(heap.ack_final_flush(wrong), Err(Error::Snapshot));
    compare(&inline, &heap);
    assert_eq!(authoritative(&heap), before);
    assert_eq!(banks(&heap), storage);
    assert_eq!(heap.ack_final_flush(observed), Err(Error::Poisoned));
    assert_eq!(heap.finish(), Err(Error::Poisoned));
}

#[test]
fn cap_bounds_and_protected_bitmap_edges_match_inline_guard() {
    assert!(matches!(
        HeapGuard::new_heap(geometry(), snapshot(), &INITIAL, &INITIAL, BLOCKS - 1),
        Err(HeapError::Guard(Error::Geometry))
    ));
    assert!(matches!(
        HeapGuard::new_heap(
            geometry(),
            Snapshot {
                slot: 2,
                ..snapshot()
            },
            &INITIAL,
            &INITIAL,
            BLOCKS
        ),
        Err(HeapError::Guard(Error::Snapshot))
    ));
    assert!(matches!(
        HeapGuard::new_heap(geometry(), snapshot(), &[extent(2, 3)], &INITIAL, BLOCKS),
        Err(HeapError::Guard(Error::Inventory))
    ));
    for (lba, error) in [
        (0, Error::Geometry),
        (BLOCKS, Error::Geometry),
        (63, Error::Protected),
        (64, Error::Protected),
        (68_767, Error::Protected),
    ] {
        let (mut inline, mut heap) = (inline(), heap());
        let storage = banks(&heap);
        assert_eq!(inline.begin_stage(lba), Err(error));
        assert_eq!(heap.begin_stage(lba), Err(error));
        compare(&inline, &heap);
        assert_eq!(banks(&heap), storage);
        assert_eq!(heap.finish(), Err(Error::Poisoned));
    }
    let (mut inline, mut heap) = (inline(), heap());
    stage(&mut inline, BLOCKS - 1);
    stage(&mut heap, BLOCKS - 1);
    compare(&inline, &heap);
    assert_eq!(heap.begin_stage(BLOCKS - 1), Err(Error::Duplicate));
    assert_eq!(inline.begin_stage(BLOCKS - 1), Err(Error::Duplicate));
    compare(&inline, &heap);
}

#[test]
fn partial_bitmap_word_does_not_authorize_padding_bits() {
    let geometry = Geometry::new(512, 65).unwrap();
    let claims = [extent(2, 4)];
    let mut heap = HeapGuard::new_heap(geometry, snapshot(), &claims, &claims, 65).unwrap();
    assert_eq!(heap.current.0.len(), 2);
    assert_eq!(heap.previous.0.len(), 2);
    assert_eq!(heap.pending.0.len(), 2);
    assert_eq!(heap.staged.0.len(), 2);
    stage(&mut heap, 64);
    assert!(heap.staged.contains(64));
    assert_eq!(heap.begin_stage(65), Err(Error::Geometry));
    assert_eq!(heap.finish(), Err(Error::Poisoned));
}
