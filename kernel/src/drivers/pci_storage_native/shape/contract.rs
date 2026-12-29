//! Read-only metadata contract for the portable tag 0x43 wire oracle.
//! Inputs represent recovered slots and two completed, independent scans.
//! This predicate cannot select a guest profile, authorize a write, or check
//! payload bytes. Complete media and logical byte checks remain separate.

extern crate alloc;
use self::alloc::vec::Vec;
use super::*;
use bnix_rootfs::volume_read::Limits;
use core::num::{NonZeroU32, NonZeroU64};

pub(crate) const WIDTH: usize = 512;
pub(crate) const OWNER: volume::RootDirectory = volume::RootDirectory {
    inode: NonZeroU64::MIN,
    uid: 1001,
    gid: 2002,
    mode: 0o750,
};
pub(crate) const VOLUME: [u8; 16] = [
    3, 0, 0x43, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
];

pub(crate) const fn guid(kind: u8) -> [u8; 16] {
    let mut id = VOLUME;
    id[0] = kind;
    id
}

pub(crate) fn geometry() -> Geometry {
    Geometry::new(WIDTH as u32, 131_072).unwrap()
}
pub(crate) fn extent(start: u64, end: u64) -> Extent {
    Extent { start, end }
}

pub(crate) struct Tree {
    pub(crate) point: Checkpoint,
    pub(crate) sector: [u8; WIDTH],
    pub(crate) summary: inventory::Summary,
    pub(crate) claims: Vec<Extent>,
}

pub(crate) struct Scratch {
    pub(crate) planner: Demand,
    pub(crate) previous_claims: usize,
    pub(crate) lookup: usize,
    pub(crate) scan: u32,
    pub(crate) path: Limits,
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

pub(crate) fn check_pair(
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
        let pair = Pair::admit(observed, geometry(), guid(3), tree.point, peer.point)?;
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
        // The normal shallow verifier must keep refusing every combined root.
        if layout.single_pages().is_ok() {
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

pub(crate) fn resources(generation: u64) -> Scratch {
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
