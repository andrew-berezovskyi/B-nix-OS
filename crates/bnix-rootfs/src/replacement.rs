//! Plan and stage bounded copy-on-write file data and a replacement inode.

use bnix_gpt::Geometry;
use core::num::NonZeroU64;

use crate::{
    Checkpoint, CopyError, RecoveryError,
    commit::WritableBlockDevice,
    inode::{self, Metadata},
    recover,
    space::{self, Extent},
};

const MAX_DATA_BLOCKS: u64 = 128;
const METADATA_BLOCKS: u64 = 3;

pub struct OccupiedGeneration<'a> {
    pub checkpoint: Checkpoint,
    pub reachable: &'a [Extent],
}

/// The serialized volume writer must capture both complete reachable maps and
/// keep them and all open-handle and outstanding-writer pins reserved until
/// publication or recovery. Each list is sorted and disjoint internally.
pub struct Snapshot<'a> {
    pub current_slot: u8,
    pub current: OccupiedGeneration<'a>,
    pub previous: OccupiedGeneration<'a>,
    pub pinned: &'a [Extent],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlanError {
    InvalidCheckpointPair,
    GenerationExhausted,
    MissingRootReservation,
    FileTooLarge,
    Allocation(space::Error),
    Full,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Placement {
    pub data: Option<Extent>,
    pub inode_lba: u64,
    pub index_lba: u64,
    pub root_lba: u64,
}

pub struct Plan {
    geometry: Geometry,
    active_slot: u8,
    current: Checkpoint,
    previous: Checkpoint,
    metadata: Metadata,
    placement: Placement,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WriteKind {
    Data,
    Inode,
}

#[derive(Debug, Eq, PartialEq)]
pub enum StageError<E> {
    GeometryChanged,
    ScratchSize,
    PayloadLength,
    Inode(inode::Error),
    Recovery(RecoveryError<E>),
    Alternate(CopyError<E>),
    SnapshotChanged,
    Device {
        part: WriteKind,
        lba: u64,
        error: E,
    },
    TransferLength {
        part: WriteKind,
        lba: u64,
        expected: usize,
        actual: usize,
    },
}

/// All staged writes reported the expected count. These writes are still
/// unpublished and may be volatile.
#[derive(Debug, Eq, PartialEq)]
pub struct Staged {
    placement: Placement,
    inactive_slot: u8,
}

impl Staged {
    pub fn placement(&self) -> Placement {
        self.placement
    }

    pub fn inactive_slot(&self) -> u8 {
        self.inactive_slot
    }
}

impl Plan {
    /// Reserve one run for payload, replacement inode, index and root sectors.
    /// Planning is pure and reports Full when no eligible contiguous run fits.
    pub fn new(
        geometry: Geometry,
        snapshot: Snapshot<'_>,
        metadata: Metadata,
    ) -> Result<Self, PlanError> {
        let current = snapshot.current.checkpoint;
        let previous = snapshot.previous.checkpoint;
        if snapshot.current_slot > 1
            || current.volume != previous.volume
            || current.generation < previous.generation
            || (current.generation == previous.generation
                && (current != previous || snapshot.current_slot != 0))
        {
            return Err(PlanError::InvalidCheckpointPair);
        }
        if current.generation.get() == u64::MAX {
            return Err(PlanError::GenerationExhausted);
        }
        if ![&snapshot.current, &snapshot.previous].iter().all(|owner| {
            owner
                .reachable
                .iter()
                .any(|extent| (extent.start..extent.end).contains(&owner.checkpoint.root_lba))
        }) {
            return Err(PlanError::MissingRootReservation);
        }
        let data_blocks = metadata
            .len_bytes
            .div_ceil(u64::from(geometry.block_bytes()));
        if data_blocks > MAX_DATA_BLOCKS {
            return Err(PlanError::FileTooLarge);
        }
        let blocks = NonZeroU64::new(data_blocks + METADATA_BLOCKS).unwrap();
        let span = space::find_free(
            geometry,
            blocks,
            snapshot.current.reachable,
            snapshot.previous.reachable,
            snapshot.pinned,
        )
        .map_err(|error| match error {
            space::Error::NoSpace => PlanError::Full,
            error => PlanError::Allocation(error),
        })?;
        let inode_lba = span.start + data_blocks;
        let placement = Placement {
            data: (data_blocks != 0).then_some(Extent {
                start: span.start,
                end: inode_lba,
            }),
            inode_lba,
            index_lba: inode_lba + 1,
            root_lba: inode_lba + 2,
        };
        Ok(Self {
            geometry,
            active_slot: snapshot.current_slot,
            current,
            previous,
            metadata,
            placement,
        })
    }

    pub fn placement(&self) -> Placement {
        self.placement
    }

    /// Revalidate both checkpoint identities and slots before staging data and
    /// inode. Supply two logical sectors of scratch. After any write error,
    /// the stated LBA may have changed even if the transfer count was short.
    /// Keep all reservations until recovery establishes safe reuse.
    ///
    /// The same exclusive volume writer must next stage the replacement index
    /// before using the root publisher for the first durability barrier.
    pub fn stage<D: WritableBlockDevice>(
        self,
        device: &mut D,
        payload: &[u8],
        scratch: &mut [u8],
    ) -> Result<Staged, StageError<D::Error>> {
        if u64::try_from(payload.len()).ok() != Some(self.metadata.len_bytes) {
            return Err(StageError::PayloadLength);
        }
        let width = self.geometry.block_bytes() as usize;
        let scratch = scratch
            .get_mut(..2 * width)
            .ok_or(StageError::ScratchSize)?;
        let (transfer_sector, inode_sector) = scratch.split_at_mut(width);
        inode::encode(
            self.geometry,
            self.placement.inode_lba,
            self.metadata,
            self.placement.data.as_slice(),
            inode_sector,
        )
        .map_err(StageError::Inode)?;

        check_geometry(device, self.geometry)?;
        let recovered = recover(device, transfer_sector).map_err(StageError::Recovery)?;
        let other = recovered.other.map_err(StageError::Alternate)?;
        if recovered.slot != self.active_slot
            || recovered.checkpoint != self.current
            || other != self.previous
        {
            return Err(StageError::SnapshotChanged);
        }
        let lbas = self
            .placement
            .data
            .into_iter()
            .flat_map(|part| part.start..part.end);
        for (lba, bytes) in lbas.zip(payload.chunks(width)) {
            transfer_sector[..bytes.len()].copy_from_slice(bytes);
            transfer_sector[bytes.len()..].fill(0);
            write_exact(device, self.geometry, WriteKind::Data, lba, transfer_sector)?;
        }
        write_exact(
            device,
            self.geometry,
            WriteKind::Inode,
            self.placement.inode_lba,
            inode_sector,
        )?;
        check_geometry(device, self.geometry)?;

        Ok(Staged {
            placement: self.placement,
            inactive_slot: self.active_slot ^ 1,
        })
    }
}

fn check_geometry<D: WritableBlockDevice>(
    device: &D,
    geometry: Geometry,
) -> Result<(), StageError<D::Error>> {
    if device.geometry() == geometry {
        return Ok(());
    }
    Err(StageError::GeometryChanged)
}

fn write_exact<D: WritableBlockDevice>(
    device: &mut D,
    geometry: Geometry,
    part: WriteKind,
    lba: u64,
    sector: &[u8],
) -> Result<(), StageError<D::Error>> {
    check_geometry(device, geometry)?;
    let actual = device
        .write_block(lba, sector)
        .map_err(|error| StageError::Device { part, lba, error })?;
    if actual != sector.len() {
        return Err(StageError::TransferLength {
            part,
            lba,
            expected: sector.len(),
            actual,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
