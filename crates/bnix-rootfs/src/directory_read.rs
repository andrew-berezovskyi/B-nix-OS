//! Checked lookup across the leaf extents of one read-only directory.

use bnix_gpt::{Geometry, block::BlockDevice};
use core::num::{NonZeroU32, NonZeroU64};

use crate::{
    FIRST_ROOT_LBA,
    directory::{self, Directory, Kind},
    space::Extent,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InodeRef {
    pub inode: NonZeroU64,
    pub kind: Kind,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Error<E> {
    InvalidExtent,
    Budget,
    ScratchSize,
    GeometryChanged,
    Read {
        lba: u64,
        error: E,
    },
    TransferLength {
        lba: u64,
        expected: usize,
        actual: usize,
    },
    Leaf {
        lba: u64,
        error: directory::Error,
    },
    WrongOwner {
        lba: u64,
    },
    UnorderedLeaves {
        lba: u64,
    },
}

/// Validate every leaf before returning a match, including leaves after the
/// requested name. Extents are supplied in logical directory order. The
/// device snapshot and directory owner remain stable during the call.
pub fn lookup<D: BlockDevice>(
    device: &mut D,
    owner: NonZeroU64,
    extents: &[Extent],
    budget: NonZeroU32,
    name: &str,
    scratch: &mut [u8],
) -> Result<Option<InodeRef>, Error<D::Error>> {
    let geometry = device.geometry();
    validate_extents(geometry, extents, budget)?;
    let sector = scratch
        .get_mut(..geometry.block_bytes() as usize)
        .ok_or(Error::ScratchSize)?;
    let mut previous = [0; 255];
    let mut previous_len = 0;
    let mut found = None;
    for lba in extents.iter().flat_map(|extent| extent.start..extent.end) {
        if device.geometry() != geometry {
            return Err(Error::GeometryChanged);
        }
        let count = device
            .read_blocks(lba..lba + 1, sector)
            .map_err(|error| Error::Read { lba, error })?;
        if count != sector.len() {
            return Err(Error::TransferLength {
                lba,
                expected: sector.len(),
                actual: count,
            });
        }
        let page = Directory::parse(sector).map_err(|error| Error::Leaf { lba, error })?;
        if page.owner() != owner {
            return Err(Error::WrongOwner { lba });
        }
        for entry in page.entries() {
            if entry.name.as_bytes() <= &previous[..previous_len] {
                return Err(Error::UnorderedLeaves { lba });
            }
            previous_len = entry.name.len();
            previous[..previous_len].copy_from_slice(entry.name.as_bytes());
            if entry.name == name {
                found = Some(InodeRef {
                    inode: entry.inode,
                    kind: entry.kind,
                });
            }
        }
    }
    if device.geometry() != geometry {
        return Err(Error::GeometryChanged);
    }
    Ok(found)
}

fn validate_extents<E>(
    geometry: Geometry,
    extents: &[Extent],
    budget: NonZeroU32,
) -> Result<(), Error<E>> {
    // One metadata sector can describe at most 256 pairs of block addresses.
    if extents.len() > 256 || extents.len() > budget.get() as usize {
        return Err(Error::Budget);
    }
    let mut remaining = u64::from(budget.get());
    for (index, &extent) in extents.iter().enumerate() {
        if extent.start < FIRST_ROOT_LBA
            || extent.start >= extent.end
            || extent.end > geometry.block_count()
            || extents[..index]
                .iter()
                .any(|prior| prior.start < extent.end && extent.start < prior.end)
        {
            return Err(Error::InvalidExtent);
        }
        remaining = remaining
            .checked_sub(extent.end - extent.start)
            .ok_or(Error::Budget)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
