//! Experimental ordered single-sector root checkpoint publication.

use bnix_gpt::{Geometry, block::BlockDevice};
use bnix_initramfs::crc32;
use core::num::NonZeroU64;

use crate::{Checkpoint, CopyError, FIRST_ROOT_LBA, FormatError, RecoveryError, recover};

/// Exclusive access to a writable partition with stable geometry. A flush
/// succeeds only after preceding writes have reached the durable backend.
/// A write can modify the volume even when it returns an error or short count.
pub trait WritableBlockDevice: BlockDevice {
    fn write_block(&mut self, lba: u64, sector: &[u8]) -> Result<usize, Self::Error>;

    fn flush(&mut self) -> Result<(), Self::Error>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    RootWrite,
    RootFlush,
    CheckpointWrite,
    CheckpointFlush,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Error<E> {
    ScratchSize,
    RootSize,
    GeometryChanged,
    Recovery(RecoveryError<E>),
    AlternateUncertain(CopyError<E>),
    Format(FormatError),
    RootInUse,
    GenerationExhausted,
    Device {
        phase: Phase,
        error: E,
    },
    TransferLength {
        phase: Phase,
        expected: usize,
        actual: usize,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Committed {
    pub slot: u8,
    pub checkpoint: Checkpoint,
}

/// Publish one initialized root sector and acknowledge only after both ordered
/// flushes complete. The caller owns an exclusive stable partition snapshot,
/// and must reserve the new sector outside all reachable data and metadata
/// and open-handle pins. This function independently protects root sectors
/// named by both validated checkpoints. After an I/O failure, reopen the
/// durable snapshot and recover before attempting another commit.
///
/// One sector of caller-owned scratch is required. Only the new root and the
/// inactive checkpoint receive writes. The contents of the root sector and
/// allocation policy belong to the caller.
pub fn publish<D: WritableBlockDevice>(
    device: &mut D,
    root_lba: u64,
    root: &[u8],
    scratch: &mut [u8],
) -> Result<Committed, Error<D::Error>> {
    let geometry = device.geometry();
    let sector_bytes = geometry.block_bytes() as usize;
    let record = scratch.get_mut(..sector_bytes).ok_or(Error::ScratchSize)?;
    if root.len() != sector_bytes {
        return Err(Error::RootSize);
    }
    if !(FIRST_ROOT_LBA..geometry.block_count()).contains(&root_lba) {
        return Err(Error::Format(FormatError::RootLba));
    }

    let recovered = recover(device, record).map_err(Error::Recovery)?;
    let prior = recovered.checkpoint;
    let other_root = match recovered.other {
        Ok(other) => Some(other.root_lba),
        Err(error @ (CopyError::Device(_) | CopyError::TransferLength { .. })) => {
            return Err(Error::AlternateUncertain(error));
        }
        Err(CopyError::Format(_) | CopyError::RootChecksum) => None,
    };
    if root_lba == prior.root_lba || other_root == Some(root_lba) {
        return Err(Error::RootInUse);
    }

    let generation = prior
        .generation
        .get()
        .checked_add(1)
        .and_then(NonZeroU64::new)
        .ok_or(Error::GenerationExhausted)?;
    let checkpoint = Checkpoint {
        volume: prior.volume,
        generation,
        root_lba,
        root_checksum: crc32(root),
    };
    checkpoint.encode(geometry, record).map_err(Error::Format)?;
    let slot = recovered.slot ^ 1;

    write_exact(device, geometry, Phase::RootWrite, root_lba, root)?;
    flush(device, geometry, Phase::RootFlush)?;
    write_exact(
        device,
        geometry,
        Phase::CheckpointWrite,
        u64::from(slot),
        record,
    )?;
    flush(device, geometry, Phase::CheckpointFlush)?;
    check_geometry(device, geometry)?;
    Ok(Committed { slot, checkpoint })
}

fn write_exact<D: WritableBlockDevice>(
    device: &mut D,
    geometry: Geometry,
    phase: Phase,
    lba: u64,
    sector: &[u8],
) -> Result<(), Error<D::Error>> {
    check_geometry(device, geometry)?;
    let actual = device
        .write_block(lba, sector)
        .map_err(|error| Error::Device { phase, error })?;
    if actual != sector.len() {
        return Err(Error::TransferLength {
            phase,
            expected: sector.len(),
            actual,
        });
    }
    Ok(())
}

fn flush<D: WritableBlockDevice>(
    device: &mut D,
    geometry: Geometry,
    phase: Phase,
) -> Result<(), Error<D::Error>> {
    check_geometry(device, geometry)?;
    device
        .flush()
        .map_err(|error| Error::Device { phase, error })
}

fn check_geometry<D: BlockDevice>(device: &D, expected: Geometry) -> Result<(), Error<D::Error>> {
    if device.geometry() != expected {
        return Err(Error::GeometryChanged);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
