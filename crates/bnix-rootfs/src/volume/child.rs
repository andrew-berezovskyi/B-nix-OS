//! Version-zero child directory inode metadata.

use bnix_gpt::Geometry;
use bnix_initramfs::crc32;
use core::num::NonZeroU64;

use super::{
    CHECKSUM, Error, RECORD, RootDirectory, decode_extent, read_u64, validate_extents,
    validate_mode, validate_sector,
};
use crate::space::Extent;

const MAGIC: &[u8; 8] = b"BNIXSDR0";
const HEADER: usize = 56;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Metadata {
    pub directory: RootDirectory,
    pub parent: NonZeroU64,
}

/// Encode a child descriptor bound to its partition geometry and sector.
/// Zero leaf extents represent an empty child directory.
/// A rejected descriptor leaves the destination unchanged.
pub fn encode(
    geometry: Geometry,
    lba: u64,
    metadata: Metadata,
    leaves: &[Extent],
    sector: &mut [u8],
) -> Result<(), Error> {
    validate_sector(geometry, lba, sector.len())?;
    validate_metadata(metadata)?;
    if leaves.len() > (sector.len() - HEADER - CHECKSUM) / RECORD {
        return Err(Error::Full);
    }
    validate_extents(geometry, lba, leaves.len(), |index| leaves[index])?;

    let directory = metadata.directory;
    sector.fill(0);
    sector[..8].copy_from_slice(MAGIC);
    sector[8..12].copy_from_slice(&geometry.block_bytes().to_le_bytes());
    sector[12..14].copy_from_slice(&directory.mode.to_le_bytes());
    sector[14..16].copy_from_slice(&(leaves.len() as u16).to_le_bytes());
    sector[16..24].copy_from_slice(&geometry.block_count().to_le_bytes());
    sector[24..32].copy_from_slice(&lba.to_le_bytes());
    sector[32..40].copy_from_slice(&directory.inode.get().to_le_bytes());
    sector[40..48].copy_from_slice(&metadata.parent.get().to_le_bytes());
    sector[48..52].copy_from_slice(&directory.uid.to_le_bytes());
    sector[52..56].copy_from_slice(&directory.gid.to_le_bytes());
    let end = HEADER + leaves.len() * RECORD;
    for (record, extent) in sector[HEADER..end].chunks_exact_mut(RECORD).zip(leaves) {
        record[..8].copy_from_slice(&extent.start.to_le_bytes());
        record[8..].copy_from_slice(&extent.end.to_le_bytes());
    }
    let checksum = crc32(&sector[..end]);
    sector[end..end + CHECKSUM].copy_from_slice(&checksum.to_le_bytes());
    Ok(())
}

pub struct Child<'sector> {
    pub metadata: Metadata,
    leaves: &'sector [u8],
}

impl<'sector> Child<'sector> {
    pub fn parse(geometry: Geometry, lba: u64, sector: &'sector [u8]) -> Result<Self, Error> {
        validate_sector(geometry, lba, sector.len())?;
        if &sector[..8] != MAGIC {
            return Err(Error::Header);
        }
        let count = usize::from(u16::from_le_bytes(sector[14..16].try_into().unwrap()));
        let end = HEADER + count * RECORD;
        if end + CHECKSUM > sector.len() || sector[end + CHECKSUM..].iter().any(|&byte| byte != 0) {
            return Err(Error::Header);
        }
        if crc32(&sector[..end]).to_le_bytes() != sector[end..end + CHECKSUM] {
            return Err(Error::Checksum);
        }
        if sector[8..12] != geometry.block_bytes().to_le_bytes()
            || sector[16..24] != geometry.block_count().to_le_bytes()
        {
            return Err(Error::Geometry);
        }
        if sector[24..32] != lba.to_le_bytes() {
            return Err(Error::Location);
        }

        let metadata = Metadata {
            directory: RootDirectory {
                inode: NonZeroU64::new(read_u64(&sector[32..40])).ok_or(Error::Identity)?,
                uid: u32::from_le_bytes(sector[48..52].try_into().unwrap()),
                gid: u32::from_le_bytes(sector[52..56].try_into().unwrap()),
                mode: u16::from_le_bytes(sector[12..14].try_into().unwrap()),
            },
            parent: NonZeroU64::new(read_u64(&sector[40..48])).ok_or(Error::Identity)?,
        };
        validate_metadata(metadata)?;
        let leaves = &sector[HEADER..end];
        validate_extents(geometry, lba, count, |index| {
            decode_extent(&leaves[index * RECORD..(index + 1) * RECORD])
        })?;
        Ok(Self { metadata, leaves })
    }

    pub fn leaf_extents(&self) -> impl ExactSizeIterator<Item = Extent> + '_ {
        self.leaves.chunks_exact(RECORD).map(decode_extent)
    }
}

fn validate_metadata(metadata: Metadata) -> Result<(), Error> {
    if metadata.directory.inode == metadata.parent {
        return Err(Error::Identity);
    }
    validate_mode(metadata.directory.mode)
}
