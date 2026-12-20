//! Bounded reads from a validated regular inode.

use bnix_gpt::{Geometry, block::BlockDevice};
use core::{num::NonZeroU32, ops::Range};

use crate::inode::{Inode, Metadata};

/// Effective user and primary group for this provisional permission check.
/// Supplementary groups and system policy belong to the credential owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Credentials {
    pub uid: u32,
    pub gid: u32,
}

/// Access granted when a native filesystem owner opens an existing file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Access {
    ReadOnly,
    WriteOnly,
    ReadWrite,
}

impl Access {
    pub const fn permits_read(self) -> bool {
        matches!(self, Self::ReadOnly | Self::ReadWrite)
    }

    pub const fn permits_write(self) -> bool {
        matches!(self, Self::WriteOnly | Self::ReadWrite)
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum Error<E> {
    Denied,
    GeometryChanged,
    ScratchSize { required: usize },
    Device(E),
    TransferLength { expected: usize, actual: usize },
    Coverage,
}

/// Read bytes at the logical offset, in inode extent order, up to EOF.
/// The caller owns the stable partition snapshot that supplied the inode.
/// It also supplies a nonzero device transfer limit in logical sectors.
/// Scratch must hold one sector if either end of the transfer is unaligned.
/// A successful read leaves unused output untouched. After an I/O error the
/// caller discards the staging output, which may have been partially filled.
pub fn read_at<D: BlockDevice>(
    device: &mut D,
    inode: &Inode<'_>,
    credentials: Credentials,
    offset: u64,
    output: &mut [u8],
    scratch: &mut [u8],
    max_blocks_per_transfer: NonZeroU32,
) -> Result<usize, Error<D::Error>> {
    if !may_read(inode.metadata(), credentials) {
        return Err(Error::Denied);
    }
    read_at_authorized(
        device,
        inode,
        offset,
        output,
        scratch,
        max_blocks_per_transfer,
    )
}

/// Transfer after the trusted filesystem owner has established permission.
/// A write-only COW transaction may preserve old bytes in private staging
/// buffers without granting its caller read access. This never exposes data
/// directly to a process and must not be used as a public read entry point.
pub(crate) fn read_at_authorized<D: BlockDevice>(
    device: &mut D,
    inode: &Inode<'_>,
    offset: u64,
    output: &mut [u8],
    scratch: &mut [u8],
    max_blocks_per_transfer: NonZeroU32,
) -> Result<usize, Error<D::Error>> {
    let metadata = inode.metadata();
    let count = metadata
        .len_bytes
        .saturating_sub(offset)
        .min(output.len() as u64) as usize;
    if count == 0 {
        return Ok(0);
    }

    let geometry = inode.geometry();
    let block_bytes = u64::from(geometry.block_bytes());
    let sector_bytes = block_bytes as usize;
    let mut within = (offset % block_bytes) as usize;
    // Count is at most the logical bytes remaining, so the end cannot wrap.
    let end = offset + count as u64;
    if (within != 0 || !end.is_multiple_of(block_bytes)) && scratch.len() < sector_bytes {
        return Err(Error::ScratchSize {
            required: sector_bytes,
        });
    }

    let mut skip = offset / block_bytes;
    let mut output = &mut output[..count];
    for extent in inode.extents() {
        let extent_blocks = extent.end - extent.start;
        if skip >= extent_blocks {
            skip -= extent_blocks;
            continue;
        }
        let mut lba = extent.start + skip;
        skip = 0;
        while lba < extent.end && !output.is_empty() {
            if within != 0 || output.len() < sector_bytes {
                let sector = &mut scratch[..sector_bytes];
                read_exact(device, geometry, lba..lba + 1, sector)?;
                let bytes = output.len().min(sector_bytes - within);
                let (part, rest) = output.split_at_mut(bytes);
                part.copy_from_slice(&sector[within..within + bytes]);
                output = rest;
                within = 0;
                lba += 1;
            } else {
                let blocks = (extent.end - lba)
                    .min((output.len() / sector_bytes) as u64)
                    .min(u64::from(max_blocks_per_transfer.get()));
                let bytes = blocks as usize * sector_bytes;
                let (part, rest) = output.split_at_mut(bytes);
                read_exact(device, geometry, lba..lba + blocks, part)?;
                output = rest;
                lba += blocks;
            }
        }
        if output.is_empty() {
            return Ok(count);
        }
    }
    Err(Error::Coverage)
}

pub(crate) fn may_read(metadata: Metadata, credentials: Credentials) -> bool {
    permission(metadata, credentials, 0o400)
}

pub(crate) fn may_write(metadata: Metadata, credentials: Credentials) -> bool {
    permission(metadata, credentials, 0o200)
}

fn permission(metadata: Metadata, credentials: Credentials, owner_bit: u16) -> bool {
    let bit = if credentials.uid == metadata.uid {
        owner_bit
    } else if credentials.gid == metadata.gid {
        owner_bit >> 3
    } else {
        owner_bit >> 6
    };
    metadata.mode & bit != 0
}
fn read_exact<D: BlockDevice>(
    device: &mut D,
    geometry: Geometry,
    lbas: Range<u64>,
    output: &mut [u8],
) -> Result<(), Error<D::Error>> {
    if device.geometry() != geometry {
        return Err(Error::GeometryChanged);
    }
    let actual = device.read_blocks(lbas, output).map_err(Error::Device)?;
    if actual != output.len() {
        return Err(Error::TransferLength {
            expected: output.len(),
            actual,
        });
    }
    if device.geometry() != geometry {
        return Err(Error::GeometryChanged);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
