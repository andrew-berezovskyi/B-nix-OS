//! Portable block reads and read-only GPT discovery.

use super::{CopyLocation, Error, Geometry, Header, Table};
use core::ops::Range;

pub mod partition;

pub trait BlockDevice {
    type Error;

    /// Logical sector bytes and total addressable logical sectors.
    fn geometry(&self) -> Geometry;

    /// Returns the number of bytes transferred into the buffer. The
    /// caller provides exactly one byte range for the entire LBA range.
    /// On error the buffer may be partially filled and must be discarded.
    fn read_blocks(&mut self, lbas: Range<u64>, bytes: &mut [u8]) -> Result<usize, Self::Error>;
}

#[derive(Debug, Eq, PartialEq)]
pub enum CopyError<E> {
    Read(E),
    ReadLength { expected: usize, actual: usize },
    Format(Error),
}

#[derive(Debug, Eq, PartialEq)]
pub enum DiscoveryError<E> {
    Geometry,
    HeaderBuffer {
        required: usize,
    },
    ArrayBuffer {
        location: CopyLocation,
        required: usize,
    },
    BothInvalid {
        primary: CopyError<E>,
        backup: CopyError<E>,
    },
    InconsistentCopies,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Copies<E> {
    Matched,
    PrimaryOnly { backup: CopyError<E> },
    BackupOnly { primary: CopyError<E> },
}

pub struct Discovered<'a, E> {
    pub header: Header,
    pub table: Table<'a>,
    pub copies: Copies<E>,
}

/// Read both GPT copies from one stable device snapshot. Two valid copies
/// must match exactly in disk identity, usable LBAs, entry size and entry
/// bytes. A single valid copy may be used in read-only degraded mode.
/// Invalid copies and transport errors remain observable in the result.
pub fn discover<'a, D: BlockDevice>(
    device: &mut D,
    header_block: &mut [u8],
    primary_array: &'a mut [u8],
    backup_array: &'a mut [u8],
) -> Result<Discovered<'a, D::Error>, DiscoveryError<D::Error>> {
    let geometry = device.geometry();
    if !geometry.supports_gpt() {
        return Err(DiscoveryError::Geometry);
    }
    let block_bytes = geometry.block_bytes as usize;
    let header_block = header_block
        .get_mut(..block_bytes)
        .ok_or(DiscoveryError::HeaderBuffer {
            required: block_bytes,
        })?;

    let primary = read_copy(
        device,
        geometry,
        CopyLocation::Primary,
        header_block,
        primary_array,
    )?;
    let backup = read_copy(
        device,
        geometry,
        CopyLocation::Backup,
        header_block,
        backup_array,
    )?;
    match (primary, backup) {
        (Ok((header, table)), Ok((other_header, other_table))) => {
            if header.disk_guid != other_header.disk_guid
                || header.usable != other_header.usable
                || table.entry_bytes != other_table.entry_bytes
                || table.records != other_table.records
            {
                return Err(DiscoveryError::InconsistentCopies);
            }
            Ok(Discovered {
                header,
                table,
                copies: Copies::Matched,
            })
        }
        (Ok((header, table)), Err(backup)) => Ok(Discovered {
            header,
            table,
            copies: Copies::PrimaryOnly { backup },
        }),
        (Err(primary), Ok((header, table))) => Ok(Discovered {
            header,
            table,
            copies: Copies::BackupOnly { primary },
        }),
        (Err(primary), Err(backup)) => Err(DiscoveryError::BothInvalid { primary, backup }),
    }
}

type ReadCopy<'a, E> = Result<Result<(Header, Table<'a>), CopyError<E>>, DiscoveryError<E>>;

fn read_copy<'a, D: BlockDevice>(
    device: &mut D,
    geometry: Geometry,
    location: CopyLocation,
    header_block: &mut [u8],
    entry_blocks: &'a mut [u8],
) -> ReadCopy<'a, D::Error> {
    let lba = geometry.header_lba(location);
    if let Err(error) = read_exact(device, lba..lba + 1, header_block) {
        return Ok(Err(error.into()));
    }
    let header = match Header::parse(geometry, location, header_block) {
        Ok(header) => header,
        Err(error) => return Ok(Err(CopyError::Format(error))),
    };
    // The checked header bounds entry bytes to MAX_ARRAY_BYTES and sector
    // size to 4096. Rounding cannot overflow the supported target.
    let required = header
        .array_bytes
        .next_multiple_of(geometry.block_bytes as usize);
    let entries = entry_blocks
        .get_mut(..required)
        .ok_or(DiscoveryError::ArrayBuffer { location, required })?;
    if let Err(error) = read_exact(device, header.entry_lbas(), entries) {
        return Ok(Err(error.into()));
    }
    match header.partitions(entries) {
        Ok(table) => Ok(Ok((header, table))),
        Err(error) => Ok(Err(CopyError::Format(error))),
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum TransferError<E> {
    Read(E),
    ReadLength { expected: usize, actual: usize },
}

impl<E> From<TransferError<E>> for CopyError<E> {
    fn from(error: TransferError<E>) -> Self {
        match error {
            TransferError::Read(error) => Self::Read(error),
            TransferError::ReadLength { expected, actual } => Self::ReadLength { expected, actual },
        }
    }
}

fn read_exact<D: BlockDevice>(
    device: &mut D,
    lbas: Range<u64>,
    buffer: &mut [u8],
) -> Result<(), TransferError<D::Error>> {
    let actual = device
        .read_blocks(lbas, buffer)
        .map_err(TransferError::Read)?;
    if actual != buffer.len() {
        return Err(TransferError::ReadLength {
            expected: buffer.len(),
            actual,
        });
    }
    Ok(())
}
