//! Provisional root sector for a shallow read-only namespace.

use bnix_gpt::Geometry;
use bnix_initramfs::crc32;
use core::num::NonZeroU64;

use crate::{FIRST_ROOT_LBA, file::Credentials, space::Extent};

pub mod child;

const MAGIC: &[u8; 8] = b"BNIXVOL0";
const HEADER: usize = 48;
const RECORD: usize = 16;
const CHECKSUM: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RootDirectory {
    pub inode: NonZeroU64,
    pub uid: u32,
    pub gid: u32,
    pub mode: u16,
}

impl RootDirectory {
    pub fn searchable(self, credentials: Credentials) -> bool {
        self.mode & self.search_bit(credentials) != 0
    }

    pub(crate) fn modifiable(self, credentials: Credentials) -> bool {
        let search = self.search_bit(credentials);
        let required = search | search << 1;
        self.mode & required == required
    }

    fn search_bit(self, credentials: Credentials) -> u16 {
        if credentials.uid == self.uid {
            0o100
        } else if credentials.gid == self.gid {
            0o010
        } else {
            0o001
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Geometry,
    Location,
    Header,
    Checksum,
    Identity,
    Mode,
    Extent,
    Full,
}

pub fn encode(
    geometry: Geometry,
    lba: u64,
    directory: RootDirectory,
    leaves: &[Extent],
    index: &[Extent],
    sector: &mut [u8],
) -> Result<(), Error> {
    validate_sector(geometry, lba, sector.len())?;
    validate_mode(directory.mode)?;
    let count = leaves.len().checked_add(index.len()).ok_or(Error::Full)?;
    if count > (sector.len() - HEADER - CHECKSUM) / RECORD {
        return Err(Error::Full);
    }
    validate_extents(geometry, lba, count, |i| {
        leaves
            .get(i)
            .copied()
            .unwrap_or_else(|| index[i - leaves.len()])
    })?;
    sector.fill(0);
    sector[..8].copy_from_slice(MAGIC);
    sector[8..12].copy_from_slice(&geometry.block_bytes().to_le_bytes());
    sector[12..14].copy_from_slice(&directory.mode.to_le_bytes());
    sector[14] = leaves.len() as u8;
    sector[15] = index.len() as u8;
    sector[16..24].copy_from_slice(&geometry.block_count().to_le_bytes());
    sector[24..32].copy_from_slice(&lba.to_le_bytes());
    sector[32..40].copy_from_slice(&directory.inode.get().to_le_bytes());
    sector[40..44].copy_from_slice(&directory.uid.to_le_bytes());
    sector[44..48].copy_from_slice(&directory.gid.to_le_bytes());
    let end = HEADER + count * RECORD;
    for (record, extent) in sector[HEADER..end]
        .chunks_exact_mut(RECORD)
        .zip(leaves.iter().chain(index))
    {
        record[..8].copy_from_slice(&extent.start.to_le_bytes());
        record[8..].copy_from_slice(&extent.end.to_le_bytes());
    }
    let checksum = crc32(&sector[..end]);
    sector[end..end + CHECKSUM].copy_from_slice(&checksum.to_le_bytes());
    Ok(())
}

pub struct Root<'a> {
    pub directory: RootDirectory,
    leaves: &'a [u8],
    index: &'a [u8],
}

impl<'a> Root<'a> {
    pub fn parse(geometry: Geometry, lba: u64, sector: &'a [u8]) -> Result<Self, Error> {
        validate_sector(geometry, lba, sector.len())?;
        if &sector[..8] != MAGIC {
            return Err(Error::Header);
        }
        let leaves = usize::from(sector[14]);
        let count = leaves + usize::from(sector[15]);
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
        let mode = u16::from_le_bytes(sector[12..14].try_into().unwrap());
        validate_mode(mode)?;
        let directory = RootDirectory {
            inode: NonZeroU64::new(read_u64(&sector[32..40])).ok_or(Error::Identity)?,
            uid: u32::from_le_bytes(sector[40..44].try_into().unwrap()),
            gid: u32::from_le_bytes(sector[44..48].try_into().unwrap()),
            mode,
        };
        let records = &sector[HEADER..end];
        validate_extents(geometry, lba, count, |i| {
            decode_extent(&records[i * RECORD..(i + 1) * RECORD])
        })?;
        let (leaves, index) = records.split_at(leaves * RECORD);
        Ok(Self {
            directory,
            leaves,
            index,
        })
    }

    pub fn directory_extents(&self) -> impl ExactSizeIterator<Item = Extent> + '_ {
        self.leaves.chunks_exact(RECORD).map(decode_extent)
    }

    pub fn index_extents(&self) -> impl ExactSizeIterator<Item = Extent> + '_ {
        self.index.chunks_exact(RECORD).map(decode_extent)
    }
}

fn read_u64(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes.try_into().unwrap())
}

fn decode_extent(bytes: &[u8]) -> Extent {
    Extent {
        start: read_u64(&bytes[..8]),
        end: read_u64(&bytes[8..]),
    }
}

fn validate_sector(geometry: Geometry, lba: u64, length: usize) -> Result<(), Error> {
    if geometry.block_bytes() as usize != length {
        return Err(Error::Geometry);
    }
    if !(FIRST_ROOT_LBA..geometry.block_count()).contains(&lba) {
        return Err(Error::Location);
    }
    Ok(())
}

pub(crate) fn validate_mode(mode: u16) -> Result<(), Error> {
    if mode & !0o777 != 0 {
        return Err(Error::Mode);
    }
    Ok(())
}

fn validate_extents(
    geometry: Geometry,
    lba: u64,
    count: usize,
    extent: impl Fn(usize) -> Extent,
) -> Result<(), Error> {
    for index in 0..count {
        let current = extent(index);
        if current.start < FIRST_ROOT_LBA
            || current.start >= current.end
            || current.end > geometry.block_count()
            || (current.start..current.end).contains(&lba)
            || (0..index)
                .map(&extent)
                .any(|prior| prior.start < current.end && current.start < prior.end)
        {
            return Err(Error::Extent);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
