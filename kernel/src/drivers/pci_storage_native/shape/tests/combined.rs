use super::super::layout::contract::{Scratch, Tree, check_pair, resources};
use super::*;
use core::num::NonZeroU32;

// Reconstruct the physical claim list from independently described wire
// objects in logical order, as inventory::scan would insert them.
fn observations(current: u64) -> (u8, Tree, Tree) {
    let lba = |state| match state {
        7 => 2,
        8 => 3,
        9 => 1109,
        10 => 1114,
        _ => unreachable!(),
    };
    let scan = |generation, peer| {
        let at = lba(generation);
        let mut leaves = vec![extent(4, 55)];
        let mut index = vec![extent(55, 90)];
        let mut payload = vec![extent(70000, 102768), extent(2000, 34768)];
        let mut metadata: Vec<_> = (90..1105).collect();
        if generation >= 9 {
            metadata[0] = 1107;
            index = vec![extent(1108, 1109), extent(56, 90)];
            payload = vec![
                extent(70000, 102767),
                extent(1105, 1107),
                extent(2001, 34768),
            ];
        }
        if generation == 10 {
            leaves = vec![extent(4, 54), extent(1110, 1111)];
            index = vec![extent(1108, 1109), extent(56, 89), extent(1111, 1113)];
            metadata.push(1113);
        }
        let sector = root(geometry(), at, &leaves, &index);
        let mut claims: Vec<_> = [at, lba(peer)]
            .into_iter()
            .chain(metadata.iter().copied())
            .map(|id| extent(id, id + 1))
            .chain(leaves)
            .chain(index)
            .chain(payload)
            .collect();
        claims.sort_unstable_by_key(|e| e.start);
        let summary = inventory::Summary {
            directories: 1,
            files: metadata.len(),
            file_bytes: 33554432,
            owned_blocks: 2 + claims.iter().map(|e| e.end - e.start).sum::<u64>(),
            extent_count: claims.len(),
        };
        Tree {
            point: checkpoint(at, generation, &sector),
            sector,
            summary,
            claims,
        }
    };
    (
        u8::from(current != 9),
        scan(current, current - 1),
        scan(current - 1, current),
    )
}

#[test]
fn both_recovered_roots_need_the_exact_combined_maps_in_logical_order() {
    for phase in 8..=10 {
        let (slot, current, peer) = observations(phase);
        let limits = resources(phase);
        check_pair(geometry(), slot, &current, &peer, &limits).unwrap();
        for (tree, other) in [(&current, &peer), (&peer, &current)] {
            let pair =
                Pair::admit(geometry(), geometry(), VOLUME, tree.point, other.point).unwrap();
            assert_eq!(
                pair.inspect(geometry(), &tree.sector, OWNER, limits.scan)
                    .unwrap()
                    .single_pages(),
                Err("native-root-shape")
            );
        }
        assert!(check_pair(geometry(), slot ^ 1, &current, &peer, &limits).is_err());
        assert!(check_pair(geometry(), slot, &peer, &current, &limits).is_err());
        assert!(
            check_pair(
                Geometry::new(512, 131071).unwrap(),
                slot,
                &current,
                &peer,
                &limits
            )
            .is_err()
        );
    }
}

#[test]
fn equal_counts_cannot_hide_reordered_pages_relocated_claims_or_foreign_peers() {
    let (slot, mut selected, mut peer) = observations(9);
    let limits = resources(9);
    let accepted = |a: &Tree, b: &Tree| check_pair(geometry(), slot, a, b, &limits).is_ok();
    let original = selected.sector;
    // This still parses and has exactly the same physically sorted claims.
    selected.sector = root(
        geometry(),
        1109,
        &[extent(4, 55)],
        &[extent(56, 90), extent(1108, 1109)],
    );
    selected.point.root_checksum = root_checksum(&selected.sector);
    assert!(!accepted(&selected, &peer));
    selected.sector = original;
    selected.point.root_checksum = root_checksum(&original);
    peer.point.volume[2] = 0x42;
    assert!(!accepted(&selected, &peer));
    peer.point.volume = VOLUME;
    peer.point.root_checksum ^= 1;
    assert!(!accepted(&selected, &peer));
    peer.point.root_checksum ^= 1;
    peer.summary.file_bytes -= 1;
    assert!(!accepted(&selected, &peer));
    peer.summary.file_bytes += 1;
    peer.claims[0] = extent(2, 3);
    assert!(!accepted(&selected, &peer));
    peer.claims[0] = extent(3, 4);
    selected.claims.pop();
    assert!(!accepted(&selected, &peer));
}

#[test]
fn each_scratch_bank_and_both_lookup_limits_are_checked_before_use() {
    type Reduce = fn(&mut Scratch);
    let reductions: [Reduce; 8] = [
        |s| s.planner.nodes -= 1,
        |s| s.planner.jobs = 0,
        |s| s.planner.claims -= 1,
        |s| s.previous_claims -= 1,
        |s| s.lookup -= 1,
        |s| s.scan -= 1,
        |s| s.path.directory_blocks = NonZeroU32::new(50).unwrap(),
        |s| s.path.index_blocks = NonZeroU32::new(s.path.index_blocks.get() - 1).unwrap(),
    ];
    for phase in 8..=10 {
        let (slot, current, peer) = observations(phase);
        for reduce in reductions {
            let mut limits = resources(phase);
            reduce(&mut limits);
            assert!(check_pair(geometry(), slot, &current, &peer, &limits).is_err());
        }
        if phase > 8 {
            assert!(check_pair(geometry(), slot, &current, &peer, &resources(phase - 1)).is_err());
        }
    }
}

/// Host-only replay over the independent combined generation maps. The
/// inline Guard<2048> shares guard logic but uses fixed arrays, not HeapGuard.
/// Acknowledgements are model inputs, not evidence of a transport flush.
#[test]
fn exact_combined_patch_claims_cross_two_publication_barriers() {
    use bnix_rootfs::publication_guard::{Counts, FlushKind, Guard, Snapshot};

    let (old_slot, current, peer) = observations(8);
    let (new_slot, patched, retained) = observations(9);
    check_pair(geometry(), old_slot, &current, &peer, &resources(8)).unwrap();
    check_pair(geometry(), new_slot, &patched, &retained, &resources(9)).unwrap();
    assert_eq!(current.point, retained.point);
    let old = Snapshot {
        slot: old_slot,
        current: current.point,
        previous: peer.point,
    };
    let new = Snapshot {
        slot: new_slot,
        current: patched.point,
        previous: retained.point,
    };
    let mut guard = Guard::<2048>::new(geometry(), old, &current.claims, &peer.claims).unwrap();
    let slot = u64::from(new_slot);
    let mut checkpoint = [0; WIDTH];
    patched.point.encode(geometry(), &mut checkpoint).unwrap();

    for block in [1105, 1106, 1107, 1108, 1109] {
        guard.begin_stage(block).unwrap();
        guard.ack_write(block).unwrap();
    }
    assert_eq!(guard.begin_flush(), Ok(FlushKind::Root));
    assert_eq!(guard.snapshot(), old);
    guard.ack_root_flush().unwrap();
    assert_eq!(
        guard.checkpoint_candidate(slot, &checkpoint),
        Ok(patched.point)
    );
    guard
        .begin_checkpoint(slot, &checkpoint, &patched.claims)
        .unwrap();
    guard.ack_write(slot).unwrap();
    assert_eq!(guard.begin_flush(), Ok(FlushKind::Checkpoint));
    assert_eq!(guard.snapshot(), old);
    guard.ack_final_flush(new).unwrap();
    assert_eq!(guard.snapshot(), new);
    assert_eq!(
        guard.finish(),
        Ok(Counts {
            writes: 6,
            flushes: 2,
            commits: 1
        })
    );
    // Newly staged metadata is now part of the current tree. Its displaced
    // predecessor remains pinned by the other slot through this publication.
    for block in [90, 1107] {
        let mut fresh =
            Guard::<2048>::new(geometry(), new, &patched.claims, &retained.claims).unwrap();
        assert_eq!(
            fresh.begin_stage(block),
            Err(bnix_rootfs::publication_guard::Error::Protected)
        );
    }
}
