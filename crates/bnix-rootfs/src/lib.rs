//! Experimental, versioned root checkpoint sectors.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(feature = "alloc")]
extern crate alloc;

pub mod space;

use bnix_gpt::{Geometry, block::BlockDevice};
use bnix_initramfs::crc32;
use core::num::NonZeroU64;

pub mod commit;
pub mod directory;
pub mod directory_read;
pub mod file;
pub mod file_write;
pub mod inode;
pub mod inode_index;
pub mod inventory;
pub mod mounted;
pub mod namespace_edit;
pub mod publication_guard;
pub mod replacement;
pub mod volume;
pub mod volume_read;
pub mod writable_mount;

const MAGIC: &[u8; 8] = b"BNIXROOT";
const VERSION: u16 = 1;
const HEADER: u16 = 64;
const FIRST_ROOT_LBA: u64 = 2;

/// Compute a version-one checkpoint's CRC-32C over its complete root sector.
///
/// A typed root's inner checksum uses IEEE CRC-32. The different polynomial
/// avoids the fixed residue obtained by applying IEEE CRC-32 to the root
/// including its inner checksum. This remains an integrity check.
pub fn root_checksum(sector: &[u8]) -> u32 {
    const REFLECTED_CASTAGNOLI: u32 = 0x82f6_3b78;
    let mut crc = u32::MAX;
    for &byte in sector {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let polynomial = if crc & 1 != 0 {
                REFLECTED_CASTAGNOLI
            } else {
                0
            };
            crc = (crc >> 1) ^ polynomial;
        }
    }
    !crc
}

#[derive(Debug, Eq, PartialEq)]
pub enum CopyError<E> {
    Device(E),
    TransferLength { expected: usize, actual: usize },
    Format(FormatError),
    RootChecksum,
}

#[derive(Debug, Eq, PartialEq)]
pub enum RecoveryError<E> {
    ScratchSize,
    Conflict,
    BothInvalid(CopyError<E>, CopyError<E>),
}

#[derive(Debug, Eq, PartialEq)]
pub struct Recovered<E> {
    pub slot: u8,
    pub checkpoint: Checkpoint,
    pub other: Result<Checkpoint, CopyError<E>>,
}

/// Verify both records and their referenced root sectors in a stable volume
/// snapshot. A filesystem owner still needs to validate the complete tree.
pub fn recover<D: BlockDevice>(
    device: &mut D,
    scratch: &mut [u8],
) -> Result<Recovered<D::Error>, RecoveryError<D::Error>> {
    let geometry = device.geometry();
    let sector = scratch
        .get_mut(..geometry.block_bytes() as usize)
        .ok_or(RecoveryError::ScratchSize)?;
    let first = read_copy(device, geometry, 0, sector);
    let second = read_copy(device, geometry, 1, sector);
    match (first, second) {
        (Ok(a), Ok(b)) if a.volume != b.volume || a.generation == b.generation && a != b => {
            Err(RecoveryError::Conflict)
        }
        (Ok(a), Ok(b)) if a.generation < b.generation => Ok(Recovered {
            slot: 1,
            checkpoint: b,
            other: Ok(a),
        }),
        (Ok(checkpoint), other) => Ok(Recovered {
            slot: 0,
            checkpoint,
            other,
        }),
        (Err(first), Ok(checkpoint)) => Ok(Recovered {
            slot: 1,
            checkpoint,
            other: Err(first),
        }),
        (Err(first), Err(second)) => Err(RecoveryError::BothInvalid(first, second)),
    }
}

fn read_copy<D: BlockDevice>(
    device: &mut D,
    geometry: Geometry,
    slot: u64,
    sector: &mut [u8],
) -> Result<Checkpoint, CopyError<D::Error>> {
    if slot >= geometry.block_count() {
        return Err(CopyError::Format(FormatError::Geometry));
    }
    read_sector(device, slot, sector)?;
    let checkpoint = Checkpoint::decode(geometry, sector).map_err(CopyError::Format)?;
    read_sector(device, checkpoint.root_lba, sector)?;
    if root_checksum(sector) != checkpoint.root_checksum {
        return Err(CopyError::RootChecksum);
    }
    Ok(checkpoint)
}

fn read_sector<D: BlockDevice>(
    device: &mut D,
    lba: u64,
    sector: &mut [u8],
) -> Result<(), CopyError<D::Error>> {
    let count = device
        .read_blocks(lba..lba + 1, sector)
        .map_err(CopyError::Device)?;
    if count != sector.len() {
        return Err(CopyError::TransferLength {
            expected: sector.len(),
            actual: count,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FormatError {
    SectorSize,
    Header,
    UnsupportedVersion(u16),
    Checksum,
    Layout,
    Geometry,
    Generation,
    Volume,
    RootLba,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Checkpoint {
    pub volume: [u8; 16],
    pub generation: NonZeroU64,
    pub root_lba: u64,
    /// CRC-32C of the complete root sector in checkpoint version one.
    pub root_checksum: u32,
}

impl Checkpoint {
    pub fn encode(self, geometry: Geometry, sector: &mut [u8]) -> Result<(), FormatError> {
        if sector.len() != geometry.block_bytes() as usize {
            return Err(FormatError::SectorSize);
        }
        self.validate(geometry)?;
        sector.fill(0);
        sector[..8].copy_from_slice(MAGIC);
        sector[8..10].copy_from_slice(&VERSION.to_le_bytes());
        sector[10..12].copy_from_slice(&HEADER.to_le_bytes());
        sector[12..16].copy_from_slice(&geometry.block_bytes().to_le_bytes());
        sector[16..24].copy_from_slice(&geometry.block_count().to_le_bytes());
        sector[24..32].copy_from_slice(&self.generation.get().to_le_bytes());
        sector[32..40].copy_from_slice(&self.root_lba.to_le_bytes());
        sector[40..56].copy_from_slice(&self.volume);
        sector[56..60].copy_from_slice(&self.root_checksum.to_le_bytes());
        let checksum = crc32(&sector[..60]);
        sector[60..64].copy_from_slice(&checksum.to_le_bytes());
        Ok(())
    }

    pub fn decode(geometry: Geometry, sector: &[u8]) -> Result<Self, FormatError> {
        if sector.len() != geometry.block_bytes() as usize {
            return Err(FormatError::SectorSize);
        }
        if &sector[..8] != MAGIC {
            return Err(FormatError::Header);
        }
        let version = u16::from_le_bytes(sector[8..10].try_into().unwrap());
        if version != VERSION {
            return Err(FormatError::UnsupportedVersion(version));
        }
        if crc32(&sector[..60]).to_le_bytes() != sector[60..64] {
            return Err(FormatError::Checksum);
        }
        if sector[10..12] != HEADER.to_le_bytes()
            || sector[usize::from(HEADER)..].iter().any(|&byte| byte != 0)
        {
            return Err(FormatError::Layout);
        }
        if sector[12..16] != geometry.block_bytes().to_le_bytes()
            || sector[16..24] != geometry.block_count().to_le_bytes()
        {
            return Err(FormatError::Geometry);
        }
        let checkpoint = Self {
            volume: sector[40..56].try_into().unwrap(),
            generation: NonZeroU64::new(u64::from_le_bytes(sector[24..32].try_into().unwrap()))
                .ok_or(FormatError::Generation)?,
            root_lba: u64::from_le_bytes(sector[32..40].try_into().unwrap()),
            root_checksum: u32::from_le_bytes(sector[56..60].try_into().unwrap()),
        };
        checkpoint.validate(geometry)?;
        Ok(checkpoint)
    }

    fn validate(self, geometry: Geometry) -> Result<(), FormatError> {
        if !(FIRST_ROOT_LBA..geometry.block_count()).contains(&self.root_lba) {
            return Err(FormatError::RootLba);
        }
        if self.volume == [0; 16] {
            return Err(FormatError::Volume);
        }
        Ok(())
    }
}
