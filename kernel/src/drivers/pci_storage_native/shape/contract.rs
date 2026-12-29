//! Read-only metadata contract for the portable tag 0x43 wire oracle.
//! Inputs represent recovered slots and two completed, independent scans.
//! This predicate cannot select a guest profile, authorize a write, or check
//! payload bytes. Complete media and logical byte checks remain separate.

#[cfg(test)]
extern crate alloc;
#[cfg(test)]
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

/// Owned independent host observation. Unlike reusable scan banks, its
/// claim list must have exactly the reported length.
#[cfg(test)]
pub(crate) struct Tree {
    pub(crate) point: Checkpoint,
    pub(crate) sector: [u8; WIDTH],
    pub(crate) summary: inventory::Summary,
    pub(crate) claims: Vec<Extent>,
}

/// Borrow only the used prefix of a completed scan. The retained and
/// selected banks may be larger than their summaries, and stay with the owner.
pub(crate) struct TreeView<'a> {
    point: Checkpoint,
    sector: &'a [u8; WIDTH],
    summary: &'a inventory::Summary,
    claims: &'a [Extent],
}

impl<'a> TreeView<'a> {
    pub(crate) fn from_scan(
        point: Checkpoint,
        sector: &'a [u8],
        summary: &'a inventory::Summary,
        bank: &'a [Extent],
    ) -> Result<Self, &'static str> {
        Ok(Self {
            point,
            sector: sector.try_into().map_err(|_| "combined-scratch")?,
            summary,
            claims: bank.get(..summary.extent_count).ok_or("combined-scratch")?,
        })
    }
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
fn exact_claims(tree: &TreeView<'_>, retained: u64) -> bool {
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

#[cfg(test)]
pub(crate) fn check_pair(
    observed: Geometry,
    slot: u8,
    selected: &Tree,
    retained: &Tree,
    scratch: &Scratch,
) -> Result<(), &'static str> {
    fn view(tree: &Tree) -> Result<TreeView<'_>, &'static str> {
        if tree.claims.len() != tree.summary.extent_count {
            return Err("combined-metadata");
        }
        TreeView::from_scan(tree.point, &tree.sector, &tree.summary, &tree.claims)
    }
    check_views(observed, slot, &view(selected)?, &view(retained)?, scratch)
}

const MISMATCH: &str = "combined-metadata";

pub(crate) fn expected_slot(selected: Checkpoint, retained: Checkpoint) -> Option<u8> {
    let key = |point: Checkpoint| (point.generation.get(), point.root_lba);
    match (key(selected), key(retained)) {
        ((8, 3), (7, 2)) | ((10, 1114), (9, 1109)) => Some(1),
        ((9, 1109), (8, 3)) => Some(0),
        _ => None,
    }
}

pub(crate) fn check_views(
    observed: Geometry,
    slot: u8,
    selected: &TreeView<'_>,
    retained: &TreeView<'_>,
    scratch: &Scratch,
) -> Result<(), &'static str> {
    if expected_slot(selected.point, retained.point) != Some(slot) {
        return Err(MISMATCH);
    }
    check_tree(observed, selected, retained.point, scratch)?;
    check_tree(observed, retained, selected.point, scratch)
}

/// Check one completed inventory against its exact companion root. This
/// cannot establish slot order or validate the companion's own inventory.
pub(crate) fn check_tree(
    observed: Geometry,
    tree: &TreeView<'_>,
    peer: Checkpoint,
    scratch: &Scratch,
) -> Result<(), &'static str> {
    if expected_slot(tree.point, peer).is_none() && expected_slot(peer, tree.point).is_none() {
        return Err(MISMATCH);
    }
    let pair = Pair::admit(observed, geometry(), guid(3), tree.point, peer)?;
    let layout = pair.inspect(observed, tree.sector, OWNER, scratch.scan)?;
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
        || *tree.summary
            != (inventory::Summary {
                directories: 1,
                files,
                file_bytes: 32 * 1024 * 1024,
                owned_blocks: owned,
                extent_count: claims,
            })
        || tree.claims.len() != claims
        || !exact_claims(tree, peer.root_lba)
    {
        return Err(MISMATCH);
    }
    // The normal shallow verifier must keep refusing every combined root.
    if layout.single_pages().is_ok() {
        return Err(MISMATCH);
    }
    let demand = layout.demand(tree.summary)?;
    demand.require_capacity(
        scratch.planner.nodes,
        scratch.planner.jobs,
        scratch.planner.claims.min(scratch.previous_claims),
        scratch.lookup,
    )?;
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
