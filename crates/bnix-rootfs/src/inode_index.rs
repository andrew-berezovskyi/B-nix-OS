//! Provisional mapping from stable inode identities to movable metadata sectors.

use bnix_gpt::Geometry;
use bnix_initramfs::crc32;
use core::num::NonZeroU64;

use crate::FIRST_ROOT_LBA;

const MAGIC: &[u8; 8] = b"BNIXIDX0";
const HEADER: usize = 32;
const RECORD: usize = 16;
const CHECKSUM: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Entry {
    pub inode: NonZeroU64,
    pub metadata_lba: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    SectorSize,
    Geometry,
    Header,
    Checksum,
    Inode,
    Location,
    Order,
    AliasedMetadata,
    Full,
}

pub fn encode(
    geometry: Geometry,
    location: u64,
    entries: &[Entry],
    sector: &mut [u8],
) -> Result<(), Error> {
    encode_entries(geometry, location, entries.iter().copied(), sector)
}

pub(crate) fn encode_entries(
    geometry: Geometry,
    location: u64,
    entries: impl Iterator<Item = Entry> + Clone,
    sector: &mut [u8],
) -> Result<(), Error> {
    validate_sector(geometry, location, sector.len())?;
    let capacity = entry_capacity(sector.len());
    if entries.size_hint().0 > capacity {
        return Err(Error::Full);
    }
    let mut count = 0;
    let mut previous = None;
    for (index, entry) in entries.clone().enumerate() {
        if index == capacity {
            return Err(Error::Full);
        }
        validate_location(geometry, location, entry.metadata_lba)?;
        if previous.is_some_and(|prior| prior >= entry.inode) {
            return Err(Error::Order);
        }
        if entries
            .clone()
            .take(index)
            .any(|prior| prior.metadata_lba == entry.metadata_lba)
        {
            return Err(Error::AliasedMetadata);
        }
        previous = Some(entry.inode);
        count += 1;
    }
    sector.fill(0);
    sector[..8].copy_from_slice(MAGIC);
    sector[8..12].copy_from_slice(&geometry.block_bytes().to_le_bytes());
    sector[12..14].copy_from_slice(&(count as u16).to_le_bytes());
    sector[16..24].copy_from_slice(&geometry.block_count().to_le_bytes());
    sector[24..32].copy_from_slice(&location.to_le_bytes());
    let end = HEADER + count * RECORD;
    for (record, entry) in sector[HEADER..end].chunks_exact_mut(RECORD).zip(entries) {
        record[..8].copy_from_slice(&entry.inode.get().to_le_bytes());
        record[8..].copy_from_slice(&entry.metadata_lba.to_le_bytes());
    }
    let checksum = crc32(&sector[..end]);
    sector[end..end + CHECKSUM].copy_from_slice(&checksum.to_le_bytes());
    Ok(())
}

pub struct Index<'a> {
    records: &'a [u8],
}

impl<'a> Index<'a> {
    pub fn parse(geometry: Geometry, location: u64, sector: &'a [u8]) -> Result<Self, Error> {
        validate_sector(geometry, location, sector.len())?;
        if &sector[..8] != MAGIC || sector[14..16] != [0, 0] {
            return Err(Error::Header);
        }
        let count = usize::from(u16::from_le_bytes(sector[12..14].try_into().unwrap()));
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
        if sector[24..32] != location.to_le_bytes() {
            return Err(Error::Location);
        }
        let records = &sector[HEADER..end];
        let mut previous = None;
        for (index, record) in records.chunks_exact(RECORD).enumerate() {
            let inode = NonZeroU64::new(read_u64(&record[..8])).ok_or(Error::Inode)?;
            if previous.is_some_and(|prior| prior >= inode) {
                return Err(Error::Order);
            }
            previous = Some(inode);
            let metadata_lba = read_u64(&record[8..]);
            validate_location(geometry, location, metadata_lba)?;
            if records[..index * RECORD]
                .chunks_exact(RECORD)
                .any(|prior| read_u64(&prior[8..]) == metadata_lba)
            {
                return Err(Error::AliasedMetadata);
            }
        }
        Ok(Self { records })
    }

    pub fn lookup(&self, inode: NonZeroU64) -> Option<u64> {
        let mut first = 0;
        let mut end = self.records.len() / RECORD;
        while first < end {
            let middle = first + (end - first) / 2;
            let record = &self.records[middle * RECORD..(middle + 1) * RECORD];
            match read_u64(&record[..8]).cmp(&inode.get()) {
                core::cmp::Ordering::Less => first = middle + 1,
                core::cmp::Ordering::Equal => return Some(read_u64(&record[8..])),
                core::cmp::Ordering::Greater => end = middle,
            }
        }
        None
    }

    /// Whether a validated page needs an additional page for one insertion.
    pub(crate) fn is_full(&self, geometry: Geometry) -> bool {
        self.records.len() / RECORD == entry_capacity(geometry.block_bytes() as usize)
    }

    pub fn entries(&self) -> impl ExactSizeIterator<Item = Entry> + Clone + '_ {
        self.records.chunks_exact(RECORD).map(|record| Entry {
            inode: NonZeroU64::new(read_u64(&record[..8])).expect("validated inode identity"),
            metadata_lba: read_u64(&record[8..]),
        })
    }

    pub fn bounds(&self) -> Option<(NonZeroU64, NonZeroU64)> {
        let last = self.records.len().checked_sub(RECORD)?;
        Some((
            NonZeroU64::new(read_u64(&self.records[..8]))?,
            NonZeroU64::new(read_u64(&self.records[last..last + 8]))?,
        ))
    }
}

fn entry_capacity(sector_bytes: usize) -> usize {
    (sector_bytes - HEADER - CHECKSUM) / RECORD
}

fn read_u64(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes.try_into().unwrap())
}

fn validate_sector(geometry: Geometry, location: u64, length: usize) -> Result<(), Error> {
    if geometry.block_bytes() as usize != length {
        return Err(Error::SectorSize);
    }
    if !(FIRST_ROOT_LBA..geometry.block_count()).contains(&location) {
        return Err(Error::Location);
    }
    Ok(())
}

fn validate_location(geometry: Geometry, index_lba: u64, metadata_lba: u64) -> Result<(), Error> {
    if metadata_lba == index_lba
        || !(FIRST_ROOT_LBA..geometry.block_count()).contains(&metadata_lba)
    {
        return Err(Error::Location);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
