//! Host-only metadata contract for the portable tag 0x43 wire oracle.
//! Inputs represent recovered slots and two completed, independent scans.
//! This predicate cannot select a guest profile, authorize a write, or check
//! payload bytes. Complete media and logical byte checks remain separate.

use super::*;
use bnix_rootfs::volume_read::Limits;
use core::num::NonZeroU32;

struct Tree {
    point: Checkpoint,
    sector: [u8; WIDTH],
    summary: inventory::Summary,
    claims: Vec<Extent>,
}

struct Scratch {
    planner: Demand,
    previous_claims: usize,
    lookup: usize,
    scan: u32,
    path: Limits,
}

// The two checkpoint sectors are implicit. Roots, including the separately
// retained peer, are explicit one-block claims. Compare the exact used prefix
// rather than total bytes: a moved unrelated inode can preserve every count.
fn exact_claims(tree: &Tree, retained: u64) -> bool {
    let patched = tree.point.generation.get() >= 9;
    let created = tree.point.generation.get() == 10;
    let one = |lba| extent(lba, lba + 1);
    let mut observed = tree.claims.iter().copied();
    let mut next = |claim| observed.next() == Some(claim);
    let first = tree.point.root_lba.min(retained);
    let second = tree.point.root_lba.max(retained);
    // Consume the exact sorted inventory. Root claims at 2/3 are displaced
    // independently when their generation ceases to be one of the pair.
    if (first < 4 && !next(one(first)))
        || (second < 4 && !next(one(second)))
        || !next(extent(4, if created { 54 } else { 55 }))
        || !next(extent(
            if patched { 56 } else { 55 },
            if created { 89 } else { 90 },
        ))
        || !(90 + u64::from(patched)..1105).all(|lba| next(one(lba)))
    {
        return false;
    }
    if patched && (!next(extent(1105, 1107)) || !next(one(1107)) || !next(one(1108))) {
        return false;
    }
    if first >= 4 && !next(one(first)) || second == 1109 && !next(one(second)) {
        return false;
    }
    if created && (!next(one(1110)) || !next(extent(1111, 1113)) || !next(one(1113))) {
        return false;
    }
    if second == 1114 && !next(one(second)) {
        return false;
    }
    next(extent(if patched { 2001 } else { 2000 }, 34768))
        && next(extent(70000, if patched { 102767 } else { 102768 }))
        && observed.next().is_none()
}

fn check_pair(
    observed: Geometry,
    slot: u8,
    selected: &Tree,
    retained: &Tree,
    scratch: &Scratch,
) -> Result<(), &'static str> {
    const MISMATCH: &str = "combined-metadata";
    let key = |tree: &Tree| (tree.point.generation.get(), tree.point.root_lba);
    match (slot, key(selected), key(retained)) {
        (1, (8, 3), (7, 2)) | (0, (9, 1109), (8, 3)) | (1, (10, 1114), (9, 1109)) => {}
        _ => return Err(MISMATCH),
    }
    for (tree, peer) in [(selected, retained), (retained, selected)] {
        let pair = Pair::admit(observed, geometry(), VOLUME, tree.point, peer.point)?;
        let layout = pair.inspect(observed, &tree.sector, OWNER, scratch.scan)?;
        let generation = tree.point.generation.get();
        let (files, claims, owned, leaves, index): (_, _, _, &[_], &[_]) = match generation {
            7 | 8 => (1015, 1021, 66641, &[extent(4, 55)], &[extent(55, 90)]),
            9 => (
                1015,
                1023,
                66641,
                &[extent(4, 55)],
                &[extent(1108, 1109), extent(56, 90)],
            ),
            10 => (
                1016,
                1026,
                66643,
                &[extent(4, 54), extent(1110, 1111)],
                &[extent(1108, 1109), extent(56, 89), extent(1111, 1113)],
            ),
            _ => return Err(MISMATCH),
        };
        if !layout.root.directory_extents().eq(leaves.iter().copied())
            || !layout.root.index_extents().eq(index.iter().copied())
            || layout.leaves > scratch.path.directory_blocks.get()
            || layout.index > scratch.path.index_blocks.get()
            || tree.summary
                != (inventory::Summary {
                    directories: 1,
                    files,
                    file_bytes: 32 * 1024 * 1024,
                    owned_blocks: owned,
                    extent_count: claims,
                })
            || tree.claims.len() != claims
            || !exact_claims(tree, peer.point.root_lba)
        {
            return Err(MISMATCH);
        }
        let demand = layout.demand(&tree.summary)?;
        demand.require_capacity(
            scratch.planner.nodes,
            scratch.planner.jobs,
            scratch.planner.claims.min(scratch.previous_claims),
            scratch.lookup,
        )?;
    }
    Ok(())
}

fn resources(generation: u64) -> Scratch {
    let files = if generation == 10 { 1016 } else { 1015 };
    let count = match generation {
        8 => 1021,
        9 => 1023,
        10 => 1026,
        _ => unreachable!(),
    };
    let pages = if generation == 10 { 36 } else { 35 };
    Scratch {
        planner: Demand {
            nodes: files,
            jobs: 1,
            claims: count,
        },
        previous_claims: count,
        lookup: files,
        scan: 51 + pages,
        path: Limits {
            directory_blocks: NonZeroU32::new(51).unwrap(),
            index_blocks: NonZeroU32::new(pages).unwrap(),
            data_transfer: NonZeroU32::MIN,
        },
    }
}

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
