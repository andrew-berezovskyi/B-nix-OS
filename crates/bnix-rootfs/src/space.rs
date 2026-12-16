//! Find free ranges while preserving both recoverable roots and open pins.

use bnix_gpt::Geometry;
use core::num::NonZeroU64;

use super::FIRST_ROOT_LBA;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Extent {
    pub start: u64,
    pub end: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidExtent,
    UnorderedExtents,
    NoSpace,
}

/// Find a contiguous range in the supplied volume snapshot. The three
/// lists are ordered and disjoint internally and may overlap one another.
/// The caller holds the exclusive allocator owner until reserving the result.
pub fn find_free(
    geometry: Geometry,
    blocks: NonZeroU64,
    current: &[Extent],
    previous: &[Extent],
    pinned: &[Extent],
) -> Result<Extent, Error> {
    let volume_end = geometry.block_count();
    let mut lists = [current, previous, pinned];
    for list in lists {
        validate(volume_end, list)?;
    }

    let blocks = blocks.get();
    let mut cursor = FIRST_ROOT_LBA;
    while let Some(list) = lists
        .iter_mut()
        .filter(|list| !list.is_empty())
        .min_by_key(|list| list[0].start)
    {
        let (extent, rest) = list.split_first().unwrap();
        *list = rest;
        if extent.start.saturating_sub(cursor) >= blocks {
            return Ok(Extent {
                start: cursor,
                end: cursor + blocks,
            });
        }
        cursor = cursor.max(extent.end);
    }
    if volume_end.saturating_sub(cursor) >= blocks {
        return Ok(Extent {
            start: cursor,
            end: cursor + blocks,
        });
    }
    Err(Error::NoSpace)
}

fn validate(volume_end: u64, extents: &[Extent]) -> Result<(), Error> {
    let mut previous_end = FIRST_ROOT_LBA;
    for &extent in extents {
        if extent.start < FIRST_ROOT_LBA || extent.start >= extent.end || extent.end > volume_end {
            return Err(Error::InvalidExtent);
        }
        if extent.start < previous_end {
            return Err(Error::UnorderedExtents);
        }
        previous_end = extent.end;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
