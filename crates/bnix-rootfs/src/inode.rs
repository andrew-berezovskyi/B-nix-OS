//! Checksummed regular-file inode sectors in the experimental root format.

use bnix_gpt::Geometry;
use bnix_initramfs::crc32;
use core::num::NonZeroU64;

use super::{FIRST_ROOT_LBA, space::Extent};

const MAGIC: &[u8; 8] = b"BNIXFIL0";
const HEADER: usize = 56;
const RECORD: usize = 16;
const CHECKSUM: usize = 4;
const PERMISSIONS: u16 = 0o777;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Metadata {
    pub inode: NonZeroU64,
    pub len_bytes: u64,
    pub uid: u32,
    pub gid: u32,
    pub mode: u16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    SectorSize,
    Header,
    Checksum,
    Geometry,
    Location,
    Inode,
    Mode,
    TooManyExtents,
    Extent,
    Overlap,
    Coverage,
}

/// Encode one regular inode without modifying the destination on failure.
/// Extent order is file order. Extents cover a dense file, with the final
/// block possibly extending past the logical byte length.
pub fn encode(
    geometry: Geometry,
    inode_lba: u64,
    metadata: Metadata,
    extents: &[Extent],
    sector: &mut [u8],
) -> Result<(), Error> {
    encode_extents(
        geometry,
        inode_lba,
        metadata,
        extents.iter().copied(),
        sector,
    )
}

/// Internal streaming metadata encoder; validation and destination atomicity
/// are identical to the slice-based public API.
pub(crate) fn encode_extents(
    geometry: Geometry,
    inode_lba: u64,
    metadata: Metadata,
    extents: impl Iterator<Item = Extent> + Clone,
    sector: &mut [u8],
) -> Result<(), Error> {
    validate_location(geometry, sector.len(), inode_lba)?;
    let count = extents.clone().count();
    let end = records_end(count, sector.len())?;
    validate_mode(metadata.mode)?;
    validate_extents(geometry, inode_lba, metadata.len_bytes, extents.clone())?;

    sector.fill(0);
    sector[..8].copy_from_slice(MAGIC);
    sector[8..16].copy_from_slice(&metadata.inode.get().to_le_bytes());
    sector[16..24].copy_from_slice(&metadata.len_bytes.to_le_bytes());
    sector[24..28].copy_from_slice(&metadata.uid.to_le_bytes());
    sector[28..32].copy_from_slice(&metadata.gid.to_le_bytes());
    sector[32..34].copy_from_slice(&metadata.mode.to_le_bytes());
    sector[34..36].copy_from_slice(&(count as u16).to_le_bytes());
    sector[36..40].copy_from_slice(&geometry.block_bytes().to_le_bytes());
    sector[40..48].copy_from_slice(&geometry.block_count().to_le_bytes());
    sector[48..56].copy_from_slice(&inode_lba.to_le_bytes());
    for (record, extent) in sector[HEADER..end].chunks_exact_mut(RECORD).zip(extents) {
        record[..8].copy_from_slice(&extent.start.to_le_bytes());
        record[8..].copy_from_slice(&extent.end.to_le_bytes());
    }
    let checksum = crc32(&sector[..end]);
    sector[end..end + CHECKSUM].copy_from_slice(&checksum.to_le_bytes());
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Inode<'a> {
    geometry: Geometry,
    metadata: Metadata,
    records: &'a [u8],
    checksum: u32,
}

impl<'a> Inode<'a> {
    /// Validate the complete sector before exposing metadata or extents.
    /// The supplied geometry and LBA come from the caller's partition view.
    /// The caller still validates directory identity and whole-tree ownership.
    pub fn parse(geometry: Geometry, inode_lba: u64, sector: &'a [u8]) -> Result<Self, Error> {
        validate_location(geometry, sector.len(), inode_lba)?;
        if &sector[..8] != MAGIC {
            return Err(Error::Header);
        }
        let end = records_end(usize::from(le16(sector, 34)), sector.len())?;
        if sector[end + CHECKSUM..].iter().any(|&byte| byte != 0) {
            return Err(Error::Header);
        }
        let checksum = le32(sector, end);
        if crc32(&sector[..end]) != checksum {
            return Err(Error::Checksum);
        }
        if le32(sector, 36) != geometry.block_bytes() || le64(sector, 40) != geometry.block_count()
        {
            return Err(Error::Geometry);
        }
        if le64(sector, 48) != inode_lba {
            return Err(Error::Location);
        }

        let metadata = Metadata {
            inode: NonZeroU64::new(le64(sector, 8)).ok_or(Error::Inode)?,
            len_bytes: le64(sector, 16),
            uid: le32(sector, 24),
            gid: le32(sector, 28),
            mode: le16(sector, 32),
        };
        validate_mode(metadata.mode)?;
        let records = &sector[HEADER..end];
        validate_extents(
            geometry,
            inode_lba,
            metadata.len_bytes,
            records.chunks_exact(RECORD).map(read_extent),
        )?;
        Ok(Self {
            geometry,
            metadata,
            records,
            checksum,
        })
    }

    pub const fn geometry(&self) -> Geometry {
        self.geometry
    }

    pub const fn metadata(&self) -> Metadata {
        self.metadata
    }

    pub(crate) const fn checksum(&self) -> u32 {
        self.checksum
    }

    pub fn extents(&self) -> impl ExactSizeIterator<Item = Extent> + Clone + 'a {
        self.records.chunks_exact(RECORD).map(read_extent)
    }
}

fn validate_location(geometry: Geometry, sector_size: usize, inode_lba: u64) -> Result<(), Error> {
    if sector_size != geometry.block_bytes() as usize {
        return Err(Error::SectorSize);
    }
    if !(FIRST_ROOT_LBA..geometry.block_count()).contains(&inode_lba) {
        return Err(Error::Location);
    }
    Ok(())
}

fn records_end(count: usize, sector_size: usize) -> Result<usize, Error> {
    if count > (sector_size - HEADER - CHECKSUM) / RECORD {
        return Err(Error::TooManyExtents);
    }
    Ok(HEADER + count * RECORD)
}

pub(crate) fn validate_mode(mode: u16) -> Result<(), Error> {
    if mode & !PERMISSIONS != 0 {
        return Err(Error::Mode);
    }
    Ok(())
}

fn validate_extents(
    geometry: Geometry,
    inode_lba: u64,
    bytes: u64,
    extents: impl Iterator<Item = Extent> + Clone,
) -> Result<(), Error> {
    let required = bytes.div_ceil(u64::from(geometry.block_bytes()));
    let mut covered = 0_u64;
    for (index, extent) in extents.clone().enumerate() {
        if extent.start < FIRST_ROOT_LBA
            || extent.start >= extent.end
            || extent.end > geometry.block_count()
            || (extent.start..extent.end).contains(&inode_lba)
        {
            return Err(Error::Extent);
        }
        if extents
            .clone()
            .take(index)
            .any(|prior| extent.start < prior.end && prior.start < extent.end)
        {
            return Err(Error::Overlap);
        }
        covered = covered
            .checked_add(extent.end - extent.start)
            .ok_or(Error::Coverage)?;
    }
    if covered != required {
        return Err(Error::Coverage);
    }
    Ok(())
}

fn read_extent(bytes: &[u8]) -> Extent {
    Extent {
        start: le64(bytes, 0),
        end: le64(bytes, 8),
    }
}

fn le16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap())
}

fn le32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn le64(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

#[cfg(test)]
mod tests;
