//! Partition-relative root metadata bounds for the ordinary native inventory.
//! This helper admits no endpoint or mutation. The caller still scans the full
//! tree and applies its exact enrolled profile shape and byte predicates.

use bnix_gpt::Geometry;
use bnix_rootfs::{Checkpoint, root_checksum, space::Extent, volume};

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
    root: volume::Root<'a>,
    leaves: u32,
    index: u32,
}

impl Layout<'_> {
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
