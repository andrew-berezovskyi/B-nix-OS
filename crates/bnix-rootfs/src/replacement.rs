//! Plan and stage bounded copy-on-write file data and a replacement inode.

use bnix_gpt::Geometry;
use core::{convert::Infallible, num::NonZeroU64};

use crate::{
    Checkpoint, CopyError, RecoveryError,
    commit::WritableBlockDevice,
    inode::{self, Inode, Metadata},
    recover,
    space::{self, Extent},
};

const MAX_DATA_BLOCKS: u64 = 128;
const MAX_STREAM_BYTES: u64 = 32 * 1024 * 1024;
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
    RangeOutsideFile,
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

#[derive(Clone, Copy)]
struct FixedRange {
    first_block: u64,
    end_block: u64,
}

pub struct Plan {
    geometry: Geometry,
    active_slot: u8,
    current: Checkpoint,
    previous: Checkpoint,
    metadata: Metadata,
    placement: Placement,
    fixed_range: Option<FixedRange>,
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

/// Streaming-stage failure with the exact number of completed data blocks.
pub(crate) enum StreamStageError<E, S> {
    Stage {
        error: StageError<E>,
        completed_data_blocks: u64,
    },
    Source {
        logical_offset: u64,
        completed_data_blocks: u64,
        error: S,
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
        Self::with_limit(geometry, snapshot, metadata, MAX_DATA_BLOCKS)
    }

    /// The separate streaming path bounds bytes rather than allocating them.
    pub(crate) fn new_streaming(
        geometry: Geometry,
        snapshot: Snapshot<'_>,
        metadata: Metadata,
    ) -> Result<Self, PlanError> {
        if metadata.len_bytes > MAX_STREAM_BYTES {
            return Err(PlanError::FileTooLarge);
        }
        let limit = MAX_STREAM_BYTES.div_ceil(u64::from(geometry.block_bytes()));
        Self::with_limit(geometry, snapshot, metadata, limit)
    }

    /// Reserve only the sectors intersecting a nonempty fixed-length update.
    /// The old inode's unmodified physical extents remain immutable.
    pub(crate) fn new_range(
        geometry: Geometry,
        snapshot: Snapshot<'_>,
        metadata: Metadata,
        offset: u64,
        end: u64,
    ) -> Result<Self, PlanError> {
        if offset >= end || end > metadata.len_bytes {
            return Err(PlanError::RangeOutsideFile);
        }
        if metadata.len_bytes > MAX_STREAM_BYTES {
            return Err(PlanError::FileTooLarge);
        }
        let width = u64::from(geometry.block_bytes());
        let range = FixedRange {
            first_block: offset / width,
            end_block: end.div_ceil(width),
        };
        Self::reserve(
            geometry,
            snapshot,
            metadata,
            range.end_block - range.first_block,
            MAX_DATA_BLOCKS,
            Some(range),
        )
    }

    fn with_limit(
        geometry: Geometry,
        snapshot: Snapshot<'_>,
        metadata: Metadata,
        max_data_blocks: u64,
    ) -> Result<Self, PlanError> {
        let data_blocks = metadata
            .len_bytes
            .div_ceil(u64::from(geometry.block_bytes()));
        Self::reserve(
            geometry,
            snapshot,
            metadata,
            data_blocks,
            max_data_blocks,
            None,
        )
    }

    fn reserve(
        geometry: Geometry,
        snapshot: Snapshot<'_>,
        metadata: Metadata,
        data_blocks: u64,
        max_data_blocks: u64,
        fixed_range: Option<FixedRange>,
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
        if data_blocks > max_data_blocks {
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
            fixed_range,
        })
    }

    pub fn placement(&self) -> Placement {
        self.placement
    }

    /// Logical origin of the first planned replacement sector. Both inspection
    /// and submission must follow the same immutable fixed-range reservation.
    pub(crate) fn first_offset(&self) -> u64 {
        self.fixed_range.map_or(0, |range| {
            range.first_block * u64::from(self.geometry.block_bytes())
        })
    }

    /// Preflight the exact resulting inode record, including the finite v1
    /// extent capacity. The same encoder runs again before stage writes.
    pub(crate) fn encode_inode(
        &self,
        old_inode: Option<&Inode<'_>>,
        sector: &mut [u8],
    ) -> Result<(), inode::Error> {
        if let Some(range) = self.fixed_range {
            let old = old_inode.ok_or(inode::Error::Inode)?;
            if old.geometry() != self.geometry {
                return Err(inode::Error::Geometry);
            }
            if old.metadata() != self.metadata {
                return Err(inode::Error::Inode);
            }
            let replaced = self.placement.data.ok_or(inode::Error::Coverage)?;
            inode::encode_extents(
                self.geometry,
                self.placement.inode_lba,
                self.metadata,
                replacement_extents(old, range, replaced),
                sector,
            )
        } else {
            inode::encode(
                self.geometry,
                self.placement.inode_lba,
                self.metadata,
                self.placement.data.as_slice(),
                sector,
            )
        }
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
        self.stage_from(device, scratch, None, |_, offset, output| {
            let offset = usize::try_from(offset).expect("bounded payload offset");
            output.copy_from_slice(&payload[offset..offset + output.len()]);
            Ok::<(), Infallible>(())
        })
        .map_err(|error| match error {
            StreamStageError::Stage { error, .. } => error,
            StreamStageError::Source { error, .. } => match error {},
        })
    }

    /// Internal source receives only a private logical-block slice and the
    /// exclusive device borrow for preserving old bytes. The caller owns
    /// recovery and keeps all reservations after any uncertain write.
    pub(crate) fn stage_from<D: WritableBlockDevice, S>(
        self,
        device: &mut D,
        scratch: &mut [u8],
        old_inode: Option<&Inode<'_>>,
        mut fill: impl FnMut(&mut D, u64, &mut [u8]) -> Result<(), S>,
    ) -> Result<Staged, StreamStageError<D::Error, S>> {
        let mut completed = 0;
        let stage_error = |error, completed_data_blocks| StreamStageError::Stage {
            error,
            completed_data_blocks,
        };
        let width = self.geometry.block_bytes() as usize;
        let scratch = scratch
            .get_mut(..2 * width)
            .ok_or_else(|| stage_error(StageError::ScratchSize, completed))?;
        let (transfer_sector, inode_sector) = scratch.split_at_mut(width);
        self.encode_inode(old_inode, inode_sector)
            .map_err(|error| stage_error(StageError::Inode(error), completed))?;

        check_geometry(device, self.geometry).map_err(|error| stage_error(error, completed))?;
        let recovered = recover(device, transfer_sector)
            .map_err(|error| stage_error(StageError::Recovery(error), completed))?;
        let other = recovered
            .other
            .map_err(|error| stage_error(StageError::Alternate(error), completed))?;
        if recovered.slot != self.active_slot
            || recovered.checkpoint != self.current
            || other != self.previous
        {
            return Err(stage_error(StageError::SnapshotChanged, completed));
        }
        let lbas = self
            .placement
            .data
            .into_iter()
            .flat_map(|part| part.start..part.end);
        let mut offset = self.first_offset();
        for lba in lbas {
            let count = (self.metadata.len_bytes - offset).min(width as u64) as usize;
            transfer_sector.fill(0);
            fill(device, offset, &mut transfer_sector[..count]).map_err(|error| {
                StreamStageError::Source {
                    logical_offset: offset,
                    completed_data_blocks: completed,
                    error,
                }
            })?;
            write_exact(device, self.geometry, WriteKind::Data, lba, transfer_sector)
                .map_err(|error| stage_error(error, completed))?;
            completed += 1;
            offset += count as u64;
        }
        write_exact(
            device,
            self.geometry,
            WriteKind::Inode,
            self.placement.inode_lba,
            inode_sector,
        )
        .map_err(|error| stage_error(error, completed))?;
        check_geometry(device, self.geometry).map_err(|error| stage_error(error, completed))?;

        Ok(Staged {
            placement: self.placement,
            inactive_slot: self.active_slot ^ 1,
        })
    }
}

/// The original inode is valid and its extents are in logical order. Slice
/// the immutable prefix and suffix in block units, insert the reserved run,
/// then coalesce only physically adjacent pieces in that same logical order.
fn replacement_extents<'a>(
    old: &Inode<'a>,
    range: FixedRange,
    replaced: Extent,
) -> impl Iterator<Item = Extent> + Clone + 'a {
    let prefix = old
        .extents()
        .scan(0_u64, move |logical, extent| {
            let start = *logical;
            *logical += extent.end - extent.start;
            let end = (*logical).min(range.first_block);
            Some((start < end).then_some(Extent {
                start: extent.start,
                end: extent.start + end.saturating_sub(start),
            }))
        })
        .flatten();
    let suffix = old
        .extents()
        .scan(0_u64, move |logical, extent| {
            let start = *logical;
            *logical += extent.end - extent.start;
            let keep = start.max(range.end_block);
            Some((keep < *logical).then_some(Extent {
                start: extent.end - logical.saturating_sub(keep),
                end: extent.end,
            }))
        })
        .flatten();
    let mut pieces = prefix
        .chain(core::iter::once(replaced))
        .chain(suffix)
        .peekable();
    core::iter::from_fn(move || {
        let mut extent = pieces.next()?;
        while let Some(next) = pieces.next_if(|next| extent.end == next.start) {
            extent.end = next.end;
        }
        Some(extent)
    })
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
