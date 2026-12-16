#![no_std]
#![forbid(unsafe_code)]

//! Read-only GPT validation for bounded block reads. A device owner supplies
//! the geometry and bytes at the requested LBAs from the same disk snapshot.

use core::ops::{Range, RangeInclusive};

pub mod block;

const HEADER_BYTES: usize = 92;
const MIN_ARRAY_BYTES: usize = 16 * 1024;
const MAX_ARRAY_BYTES: usize = 1024 * 1024;
const MAX_ENTRIES: u32 = 2048;
const EMPTY_GUID: [u8; 16] = [0; 16];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Geometry,
    Header,
    HeaderCrc,
    Layout,
    EntryShape,
    EntryBytes,
    EntryCrc,
    PartitionRange,
    PartitionGuid,
    PartitionOverlap,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CopyLocation {
    Primary,
    Backup,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Geometry {
    block_bytes: u32,
    block_count: u64,
}

impl Geometry {
    pub fn new(block_bytes: u32, block_count: u64) -> Result<Self, Error> {
        if !(512..=4096).contains(&block_bytes)
            || !block_bytes.is_power_of_two()
            || block_count == 0
        {
            return Err(Error::Geometry);
        }
        Ok(Self {
            block_bytes,
            block_count,
        })
    }

    pub fn block_bytes(self) -> u32 {
        self.block_bytes
    }

    pub fn block_count(self) -> u64 {
        self.block_count
    }

    fn supports_gpt(self) -> bool {
        self.block_count >= 6
    }

    pub fn header_lba(self, location: CopyLocation) -> u64 {
        match location {
            CopyLocation::Primary => 1,
            CopyLocation::Backup => self.block_count - 1,
        }
    }
}

/// A validated header and its bounded read plan for the partition entries.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Header {
    disk_guid: [u8; 16],
    usable: RangeInclusive<u64>,
    array_lbas: Range<u64>,
    array_bytes: usize,
    array_crc: u32,
    entry_bytes: usize,
    block_bytes: u32,
}

impl Header {
    pub fn parse(geometry: Geometry, location: CopyLocation, block: &[u8]) -> Result<Self, Error> {
        if !geometry.supports_gpt() {
            return Err(Error::Geometry);
        }
        if block.len() != geometry.block_bytes as usize
            || &block[..8] != b"EFI PART"
            || u32_at(block, 8) != 0x0001_0000
            || u32_at(block, 20) != 0
        {
            return Err(Error::Header);
        }
        let header_bytes = u32_at(block, 12) as usize;
        if !(HEADER_BYTES..=block.len()).contains(&header_bytes) {
            return Err(Error::Header);
        }
        let crc = crc32(
            block[..header_bytes]
                .iter()
                .enumerate()
                .map(|(index, &byte)| {
                    // The header CRC is computed with its own field cleared.
                    if (16..20).contains(&index) { 0 } else { byte }
                }),
        );
        if crc != u32_at(block, 16) {
            return Err(Error::HeaderCrc);
        }

        let current = geometry.header_lba(location);
        let last_block = geometry.header_lba(CopyLocation::Backup);
        let alternate = match location {
            CopyLocation::Primary => last_block,
            CopyLocation::Backup => 1,
        };
        let first_usable = u64_at(block, 40);
        let last_usable = u64_at(block, 48);
        let disk_guid = block[56..72].try_into().unwrap();
        if u64_at(block, 24) != current
            || u64_at(block, 32) != alternate
            || first_usable < 2
            || first_usable > last_usable
            || last_usable >= last_block
            || disk_guid == EMPTY_GUID
        {
            return Err(Error::Layout);
        }

        let count = u32_at(block, 80);
        let size = u32_at(block, 84);
        if !(1..=MAX_ENTRIES).contains(&count) || size < 128 || !size.is_power_of_two() {
            return Err(Error::EntryShape);
        }
        let bytes = u64::from(count) * u64::from(size);
        if bytes > MAX_ARRAY_BYTES as u64 {
            return Err(Error::EntryShape);
        }

        let start = u64_at(block, 72);
        let block_bytes = u64::from(geometry.block_bytes);
        let blocks = bytes.div_ceil(block_bytes);
        let reserved = blocks.max((MIN_ARRAY_BYTES as u64).div_ceil(block_bytes));
        let end = start.checked_add(blocks).ok_or(Error::Layout)?;
        let array_fits = match location {
            CopyLocation::Primary => start >= 2 && end <= first_usable,
            CopyLocation::Backup => start > last_usable && end <= last_block,
        };
        // Both sides must have room for the mandatory entry arrays even when
        // the other copy has not been read.
        if !array_fits || first_usable - 2 < reserved || last_block - last_usable - 1 < reserved {
            return Err(Error::Layout);
        }

        Ok(Self {
            disk_guid,
            usable: first_usable..=last_usable,
            array_lbas: start..end,
            array_bytes: bytes as usize,
            array_crc: u32_at(block, 88),
            entry_bytes: size as usize,
            block_bytes: geometry.block_bytes,
        })
    }

    pub fn disk_guid(&self) -> [u8; 16] {
        self.disk_guid
    }

    pub fn usable_lbas(&self) -> RangeInclusive<u64> {
        self.usable.clone()
    }

    pub fn entry_lbas(&self) -> Range<u64> {
        self.array_lbas.clone()
    }

    /// Validate the complete array before exposing any partition to callers.
    /// The buffer may include the final sector's padding.
    pub fn partitions<'a>(&self, bytes: &'a [u8]) -> Result<Table<'a>, Error> {
        if bytes.len() != self.array_bytes
            && bytes.len() != self.array_bytes.next_multiple_of(self.block_bytes as usize)
        {
            return Err(Error::EntryBytes);
        }
        let records = &bytes[..self.array_bytes];
        if crc32(records.iter().copied()) != self.array_crc {
            return Err(Error::EntryCrc);
        }

        for (index, entry) in records.chunks_exact(self.entry_bytes).enumerate() {
            let Some(partition) = decode_partition(index, entry) else {
                continue;
            };
            if partition.first_lba > partition.last_lba
                || !self.usable.contains(&partition.first_lba)
                || !self.usable.contains(&partition.last_lba)
            {
                return Err(Error::PartitionRange);
            }
            if partition.unique_guid == EMPTY_GUID {
                return Err(Error::PartitionGuid);
            }
            for (prior_index, prior) in records[..index * self.entry_bytes]
                .chunks_exact(self.entry_bytes)
                .enumerate()
            {
                let Some(prior) = decode_partition(prior_index, prior) else {
                    continue;
                };
                if prior.unique_guid == partition.unique_guid {
                    return Err(Error::PartitionGuid);
                }
                if prior.first_lba <= partition.last_lba && partition.first_lba <= prior.last_lba {
                    return Err(Error::PartitionOverlap);
                }
            }
        }
        Ok(Table {
            records,
            entry_bytes: self.entry_bytes,
        })
    }
}

pub struct Table<'a> {
    records: &'a [u8],
    entry_bytes: usize,
}

impl Table<'_> {
    pub fn iter(&self) -> impl Iterator<Item = Partition> + '_ {
        self.records
            .chunks_exact(self.entry_bytes)
            .enumerate()
            .filter_map(|(index, entry)| decode_partition(index, entry))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Partition {
    /// One-based position in the on-disk entry array.
    pub slot: u32,
    /// GUID values retain the wire representation specified by UEFI.
    pub type_guid: [u8; 16],
    pub unique_guid: [u8; 16],
    pub first_lba: u64,
    pub last_lba: u64,
    pub attributes: u64,
}

impl Partition {
    pub fn lbas(self) -> RangeInclusive<u64> {
        self.first_lba..=self.last_lba
    }
}

fn decode_partition(index: usize, entry: &[u8]) -> Option<Partition> {
    let type_guid = entry[..16].try_into().unwrap();
    if type_guid == EMPTY_GUID {
        return None;
    }
    Some(Partition {
        slot: index as u32 + 1,
        type_guid,
        unique_guid: entry[16..32].try_into().unwrap(),
        first_lba: u64_at(entry, 32),
        last_lba: u64_at(entry, 40),
        attributes: u64_at(entry, 48),
    })
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

fn crc32(bytes: impl IntoIterator<Item = u8>) -> u32 {
    let mut crc = u32::MAX;
    for byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

#[cfg(test)]
mod tests;
