use super::super::layout::contract::{
    Scratch, Tree, TreeView, check_pair, check_tree, check_views, resources,
};
use super::*;
use core::num::NonZeroU32;

#[path = "combined/guard_input.rs"]
mod guard_input;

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
fn reusable_banks_keep_their_full_allocation_and_validate_only_the_completed_prefix() {
    let limits = resources(9);
    for phase in [8, 9] {
        let (slot, mut selected, mut peer) = observations(phase);
        // Reserve both banks to fit the larger tree before scanning either one.
        // A tail from the other scan is not part of this inventory.
        for tree in [&mut selected, &mut peer] {
            tree.claims.resize(limits.planner.claims, extent(90, 91));
        }
        let identity = |tree: &Tree| {
            (
                tree.claims.as_ptr(),
                tree.claims.len(),
                tree.claims.capacity(),
            )
        };
        let before = (identity(&selected), identity(&peer));
        fn view(tree: &Tree) -> Result<TreeView<'_>, &'static str> {
            TreeView::from_scan(tree.point, &tree.sector, &tree.summary, &tree.claims)
        }
        {
            let current = view(&selected).unwrap();
            let retained = view(&peer).unwrap();
            check_views(geometry(), slot, &current, &retained, &limits).unwrap();
            check_tree(geometry(), &current, peer.point, &limits).unwrap();
            check_tree(geometry(), &retained, selected.point, &limits).unwrap();
            // The G8 tree keeps root 2 when scanning with G7 and root
            // 1109 when scanning with G9. The peer key alone is insufficient.
            if phase == 9 {
                let (_, _, old_peer) = observations(8);
                assert!(check_tree(geometry(), &retained, old_peer.point, &limits).is_err());
            }
        }
        assert_eq!((identity(&selected), identity(&peer)), before);
        assert!(check_pair(geometry(), slot, &selected, &peer, &limits).is_err());
        for tree in [&selected, &peer] {
            let short = tree.summary.extent_count - 1;
            assert!(
                TreeView::from_scan(
                    tree.point,
                    &tree.sector,
                    &tree.summary,
                    &tree.claims[..short]
                )
                .is_err()
            );
            assert!(
                TreeView::from_scan(tree.point, &tree.sector[..511], &tree.summary, &tree.claims)
                    .is_err()
            );
        }
        peer.claims[0] = extent(1106, 1107);
        assert!(
            check_views(
                geometry(),
                slot,
                &view(&selected).unwrap(),
                &view(&peer).unwrap(),
                &limits
            )
            .is_err()
        );
        assert_eq!((identity(&selected), identity(&peer)), before);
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

/// Replay the exact pair with inline backing by default and with the actual
/// HeapGuard in the explicit alloc-enabled host harness. Acknowledgements
/// are model inputs, not evidence of a transport flush.
#[test]
fn exact_combined_patch_claims_cross_two_publication_barriers() {
    use bnix_rootfs::publication_guard::{Counts, FlushKind, Guard, Snapshot};

    let (old_slot, mut current, mut peer) = observations(8);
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
    // Keep both planner banks at their publication size. Only their scanned
    // prefixes belong to the old trees and may enter the protection maps.
    let mut workspace = guard_input::Workspace::for_patch(&mut current, &mut peer);
    let verified = workspace
        .validate(geometry(), old_slot, &mut current, &mut peer)
        .unwrap();
    assert_eq!(verified.state, old);
    #[cfg(not(feature = "storage-write-service"))]
    let mut guard = Guard::<2048>::new(
        geometry(),
        verified.state,
        verified.current,
        verified.previous,
    )
    .unwrap();
    #[cfg(feature = "storage-write-service")]
    let mut guard = verified.heap_guard().unwrap();
    // Restore the arrays to ordinary scratch use before staging. Neither
    // retained claim map can depend on later contents of the loan banks.
    current.claims.fill(extent(0, 0));
    peer.claims.fill(extent(0, 0));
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
