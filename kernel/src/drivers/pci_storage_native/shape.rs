//! Partition-relative root metadata bounds for the ordinary native inventory.
//! This helper admits no endpoint or mutation. The caller still scans the full
//! tree and applies its exact enrolled profile shape and byte predicates.

extern crate alloc;

use self::alloc::vec::Vec;
use bnix_gpt::Geometry;
use bnix_rootfs::{Checkpoint, inventory, root_checksum, space::Extent, volume};

#[cfg(any(test, feature = "storage-write-service"))]
#[path = "shape/planner.rs"]
pub(crate) mod planner;

// All enrolled native roots have a single 512-byte index page. Every non-root
// identity fits one 16-byte entry and can claim up to 29 payload extents.
pub(crate) const SINGLE_PAGE: Demand = {
    const ENTRIES: usize = (512 - 32 - 4) / 16;
    Demand {
        nodes: ENTRIES,
        jobs: ENTRIES,
        claims: 4 + ENTRIES * 29,
    }
};

pub(crate) fn filled<T: Clone>(length: usize, value: T) -> Result<Vec<T>, &'static str> {
    let mut buffer = Vec::new();
    buffer
        .try_reserve_exact(length)
        .map_err(|_| "native-inventory-allocation")?;
    buffer.resize(length, value);
    Ok(buffer)
}

pub(crate) struct Pair {
    geometry: Geometry,
    current: Checkpoint,
    peer_root: u64,
}

impl Pair {
    pub(crate) fn admit(
        geometry: Geometry,
        expected_geometry: Geometry,
        volume: [u8; 16],
        current: Checkpoint,
        peer: Checkpoint,
    ) -> Result<Self, &'static str> {
        if geometry != expected_geometry {
            return Err("native-geometry");
        }
        // Checkpoint slots 0/1 are not metadata locations. The two scoped
        // generations have separately retained roots in either scan order.
        let roots = 2..geometry.block_count();
        if volume == [0; 16]
            || current.volume != volume
            || peer.volume != volume
            || !roots.contains(&current.root_lba)
            || !roots.contains(&peer.root_lba)
            || current.root_lba == peer.root_lba
        {
            return Err("native-checkpoint-identity");
        }
        Ok(Self {
            geometry,
            current,
            peer_root: peer.root_lba,
        })
    }

    pub(crate) fn inspect<'a>(
        &self,
        observed: Geometry,
        sector: &'a [u8],
        owner: volume::RootDirectory,
        budget: u32,
    ) -> Result<Layout<'a>, &'static str> {
        if observed != self.geometry {
            return Err("native-geometry");
        }
        // The v1 descriptor parser already binds geometry and location, checks
        // CRC, and rejects reserved sectors, empty or reversed ranges, the
        // selected root, out-of-volume extents and all pairwise overlap.
        let root = volume::Root::parse(observed, self.current.root_lba, sector)
            .map_err(|_| "native-root-format")?;
        if root_checksum(sector) != self.current.root_checksum || root.directory != owner {
            return Err("native-root-shape");
        }
        let mut remaining = budget;
        let leaves = self.pages(root.directory_extents(), &mut remaining)?;
        let index = self.pages(root.index_extents(), &mut remaining)?;
        Ok(Layout {
            geometry: observed,
            root,
            leaves,
            index,
        })
    }

    fn pages(
        &self,
        extents: impl Iterator<Item = Extent>,
        remaining: &mut u32,
    ) -> Result<u32, &'static str> {
        let before = *remaining;
        for extent in extents {
            if (extent.start..extent.end).contains(&self.peer_root) {
                return Err("native-root-shape");
            }
            let count = extent
                .end
                .checked_sub(extent.start)
                .and_then(|length| u32::try_from(length).ok())
                .ok_or("native-root-shape")?;
            *remaining = remaining.checked_sub(count).ok_or("native-root-shape")?;
        }
        if before == *remaining {
            return Err("native-root-shape");
        }
        Ok(before - *remaining)
    }
}

/// Keep the parsed extent iterators in logical order. A bounded multi-page
/// map alone never authorizes use by any of the ordinary single-page callers.
pub(crate) struct Layout<'a> {
    geometry: Geometry,
    root: volume::Root<'a>,
    leaves: u32,
    index: u32,
}

/// Counters for one fully scanned tree. No device-supplied counter is an
/// allocation authority. The exclusive owner provides all limits up front.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Demand {
    pub(crate) nodes: usize,
    pub(crate) jobs: usize,
    pub(crate) claims: usize,
}

impl Demand {
    /// The canonical name lookup stores one record per validated non-root
    /// identity, including each child directory. The root inode is implicit.
    pub(crate) fn require_capacity(
        self,
        nodes: usize,
        jobs: usize,
        claims: usize,
        lookup: usize,
    ) -> Result<(), &'static str> {
        if self.nodes > nodes || self.jobs > jobs || self.claims > claims || self.nodes > lookup {
            return Err("native-inventory-capacity");
        }
        Ok(())
    }
}

impl Layout<'_> {
    /// Check the decoded full inventory against the exact metadata footprint.
    /// Claims count distinct extents, not individual file payload sectors.
    /// Both checkpoints themselves are reserved outside the extent array.
    pub(crate) fn demand(&self, summary: &inventory::Summary) -> Result<Demand, &'static str> {
        const ERROR: &str = "native-inventory-capacity";
        let children = summary.directories.checked_sub(1).ok_or(ERROR)?;
        let nodes = summary.files.checked_add(children).ok_or(ERROR)?;
        // A v1 page contains 32 header bytes, 16 per inode and 4 checksum
        // bytes. Bound by encoded length even on partially filled pages.
        let width = self.geometry.block_bytes();
        let per_page = width.checked_sub(32 + 4).ok_or(ERROR)? / 16;
        let ceiling = self.index.checked_mul(per_page).ok_or(ERROR)?;
        if nodes > usize::try_from(ceiling).map_err(|_| ERROR)? {
            return Err(ERROR);
        }
        // Two distinct retained roots, each non-root metadata sector, and
        // each physically separate directory and index extent consume claims.
        let metadata = nodes
            .checked_add(2)
            .and_then(|total| total.checked_add(self.root.directory_extents().len()))
            .and_then(|total| total.checked_add(self.root.index_extents().len()))
            .ok_or(ERROR)?;
        let other = summary.extent_count.checked_sub(metadata).ok_or(ERROR)?;
        // Every additional child leaf or payload extent owns at least one
        // sector. Logical regular-file bytes must also fit the selected tree.
        let payload = summary.file_bytes.div_ceil(u64::from(width));
        let minimum = (4u64)
            .checked_add(u64::from(self.leaves))
            .and_then(|total| total.checked_add(u64::from(self.index)))
            .and_then(|total| total.checked_add(u64::try_from(nodes).ok()?))
            .and_then(|total| total.checked_add(payload.max(u64::try_from(other).ok()?)))
            .ok_or(ERROR)?;
        if !(minimum..=self.geometry.block_count()).contains(&summary.owned_blocks) {
            return Err(ERROR);
        }
        Ok(Demand {
            nodes,
            // A root-only tree queues no children. Retain one bounded job
            // slot so the owner can share the same nonempty scratch shape.
            jobs: children.max(1),
            claims: summary.extent_count,
        })
    }

    pub(crate) fn single_pages(&self) -> Result<(u64, u64), &'static str> {
        if (self.leaves, self.index) != (1, 1) {
            return Err("native-root-shape");
        }
        let leaf = self
            .root
            .directory_extents()
            .next()
            .ok_or("native-root-shape")?;
        let index = self
            .root
            .index_extents()
            .next()
            .ok_or("native-root-shape")?;
        Ok((leaf.start, index.start))
    }
}

#[cfg(test)]
#[path = "shape/tests.rs"]
mod tests;
