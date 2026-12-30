//! Exclusive read-only volume ownership with credential-bound descriptor tables.

use bnix_gpt::block::BlockDevice;
use bnix_vfs::{Descriptors, ReadBackend, Seek};
use core::num::{NonZeroU32, NonZeroU64};

use crate::{
    Checkpoint, CopyError, RecoveryError,
    file::Credentials,
    inventory,
    publication_guard::Snapshot,
    recover,
    volume_read::{self, Limits, OpenFile, PathScratch, Reader},
};

#[derive(Debug, Eq, PartialEq)]
pub enum MountError<E> {
    Recovery(RecoveryError<E>),
    Peer(CopyError<E>),
    VolumeMismatch,
    Inventory(inventory::Error<E>),
    Reader(volume_read::Error<E>),
    SnapshotChanged,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Error<E> {
    Released,
    DuplicateProcess,
    ProcessLimit,
    UnknownProcess,
    DescriptorLimit,
    InvalidDescriptor,
    Lookup(volume_read::Error<E>),
    Descriptor(bnix_vfs::Error<volume_read::Error<E>>),
}

/// Actual live ownership, derived from the volume's own process tables.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct OwnershipSummary {
    pub registered_processes: usize,
    pub open_descriptors: usize,
}

/// A logical owner has finished. The checkpoint records its last verified
/// identity; if recovery is required, do not assume it is still selected on
/// the device. This record does not attest to device reset or new durability.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReleaseEvidence {
    pub last_verified_checkpoint: Checkpoint,
    pub recovery_required: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReleaseError {
    Busy(OwnershipSummary),
}

/// Shared logical state of the read-only and writable owners. Writable
/// terminal I/O failures preserve the recovery distinction after release.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Lifecycle {
    Active,
    RecoveryRequired,
    Released { recovery_required: bool },
}

impl Lifecycle {
    pub(crate) fn is_released(self) -> bool {
        matches!(self, Self::Released { .. })
    }

    pub(crate) fn requires_recovery(self) -> bool {
        matches!(
            self,
            Self::RecoveryRequired
                | Self::Released {
                    recovery_required: true
                }
        )
    }

    pub(crate) fn finish(
        &mut self,
        checkpoint: Checkpoint,
        ownership: OwnershipSummary,
    ) -> Result<ReleaseEvidence, ReleaseError> {
        if ownership != OwnershipSummary::default() {
            return Err(ReleaseError::Busy(ownership));
        }
        let recovery_required = self.requires_recovery();
        *self = Self::Released { recovery_required };
        Ok(ReleaseEvidence {
            last_verified_checkpoint: checkpoint,
            recovery_required,
        })
    }
}

struct Process<const FILES: usize> {
    id: NonZeroU64,
    credentials: Credentials,
    descriptors: Descriptors<OpenFile, FILES>,
}

/// Borrows one exclusive, stable read-only device and owns every open handle.
/// The caller must guarantee media stability and pass authenticated process
/// identities and credentials from its scheduler or service boundary.
/// Dropping this owner closes all handles before its exclusive borrow ends.
/// To verify orderly shutdown, explicitly finish after retiring all callers.
/// Finishing disables the logical owner but retains the Rust device borrow
/// until the caller drops it; the transport owner still owes its own teardown.
pub struct MountedVolume<'device, 'root, D, const PROCESSES: usize, const FILES: usize> {
    processes: [Option<Process<FILES>>; PROCESSES],
    reader: Reader<'device, 'root, D>,
    summary: inventory::Summary,
    lifecycle: Lifecycle,
}

pub struct ReadScratch<'a> {
    pub inode: &'a mut [u8],
    pub sector: &'a mut [u8],
    pub limit: NonZeroU32,
}

impl<'device, 'root, D: BlockDevice, const PROCESSES: usize, const FILES: usize>
    MountedVolume<'device, 'root, D, PROCESSES, FILES>
{
    /// Require both checkpoint records to be valid, scan the selected full
    /// inventory, and reopen exactly that checkpoint before granting access.
    /// A degraded peer requires a separate explicit recovery policy.
    pub fn mount(
        device: &'device mut D,
        expected_volume: [u8; 16],
        root: &'root mut [u8],
        scratch: inventory::Scratch<'_>,
        block_budget: u32,
    ) -> Result<Self, MountError<D::Error>> {
        Self::open_pair(device, expected_volume, None, root, scratch, block_budget)
    }

    /// Require the exact physical slot and both checkpoint identities admitted
    /// by the caller's earlier scans on this same exclusive, fixed-geometry device.
    /// This supplements the mount's own inventory scan and second recovery.
    pub fn mount_snapshot(
        device: &'device mut D,
        expected_volume: [u8; 16],
        expected: Snapshot,
        root: &'root mut [u8],
        scratch: inventory::Scratch<'_>,
        block_budget: u32,
    ) -> Result<Self, MountError<D::Error>> {
        Self::open_pair(
            device,
            expected_volume,
            Some(expected),
            root,
            scratch,
            block_budget,
        )
    }

    pub(crate) fn open_pair(
        device: &'device mut D,
        expected_volume: [u8; 16],
        expected: Option<Snapshot>,
        root: &'root mut [u8],
        scratch: inventory::Scratch<'_>,
        block_budget: u32,
    ) -> Result<Self, MountError<D::Error>> {
        let geometry = device.geometry();
        let recovered = recover(device, scratch.root).map_err(MountError::Recovery)?;
        if recovered.checkpoint.volume != expected_volume {
            return Err(MountError::VolumeMismatch);
        }
        let peer = recovered.other.map_err(MountError::Peer)?;
        if expected.is_some_and(|pair| {
            pair.slot != recovered.slot
                || pair.current != recovered.checkpoint
                || pair.previous != peer
        }) {
            return Err(MountError::SnapshotChanged);
        }
        let summary = inventory::scan(
            device,
            recovered.checkpoint,
            Some(peer),
            scratch,
            block_budget,
        )
        .map_err(MountError::Inventory)?;
        if device.geometry() != geometry {
            return Err(MountError::SnapshotChanged);
        }
        let reopened = recover(device, root).map_err(MountError::Recovery)?;
        if reopened.slot != recovered.slot
            || reopened.checkpoint != recovered.checkpoint
            || reopened.other.as_ref().ok() != Some(&peer)
        {
            return Err(MountError::SnapshotChanged);
        }
        let reader = Reader::open_recovered(device, geometry, expected_volume, root, reopened)
            .map_err(MountError::Reader)?;
        if reader.checkpoint() != recovered.checkpoint {
            return Err(MountError::SnapshotChanged);
        }
        Ok(Self {
            processes: [const { None }; PROCESSES],
            reader,
            summary,
            lifecycle: Lifecycle::Active,
        })
    }

    pub fn checkpoint(&self) -> Checkpoint {
        self.reader.checkpoint()
    }

    pub fn summary(&self) -> &inventory::Summary {
        &self.summary
    }

    pub fn ownership(&self) -> OwnershipSummary {
        OwnershipSummary {
            registered_processes: self.processes.iter().flatten().count(),
            open_descriptors: self
                .processes
                .iter()
                .flatten()
                .map(|process| process.descriptors.open_count())
                .sum(),
        }
    }

    /// Finish an already-drained logical owner without backend access.
    /// Busy leaves processes, descriptors and cursors intact. Repeating a
    /// successful finish returns the same evidence and cannot reopen it.
    pub fn finish_release(&mut self) -> Result<ReleaseEvidence, ReleaseError> {
        let checkpoint = self.checkpoint();
        let ownership = self.ownership();
        self.lifecycle.finish(checkpoint, ownership)
    }

    fn check_not_released(&self) -> Result<(), Error<D::Error>> {
        if self.lifecycle.is_released() {
            Err(Error::Released)
        } else {
            Ok(())
        }
    }

    /// Register one live caller identity. Its credentials stay fixed until
    /// removal. The service must not reuse an identity while stale calls exist.
    pub fn register(
        &mut self,
        id: NonZeroU64,
        credentials: Credentials,
    ) -> Result<(), Error<D::Error>> {
        self.check_not_released()?;
        if self
            .processes
            .iter()
            .flatten()
            .any(|process| process.id == id)
        {
            return Err(Error::DuplicateProcess);
        }
        let slot = self
            .processes
            .iter_mut()
            .find(|slot| slot.is_none())
            .ok_or(Error::ProcessLimit)?;
        *slot = Some(Process {
            id,
            credentials,
            descriptors: Descriptors::new(),
        });
        Ok(())
    }

    /// Remove a caller and drop all its open handles and cursors together.
    pub fn remove(&mut self, id: NonZeroU64) -> Result<(), Error<D::Error>> {
        self.check_not_released()?;
        let slot = self
            .processes
            .iter_mut()
            .find(|slot| slot.as_ref().is_some_and(|process| process.id == id))
            .ok_or(Error::UnknownProcess)?;
        *slot = None;
        Ok(())
    }

    pub fn open(
        &mut self,
        id: NonZeroU64,
        path: &str,
        scratch: PathScratch<'_>,
        limits: Limits,
    ) -> Result<usize, Error<D::Error>> {
        self.check_not_released()?;
        let process = process(&mut self.processes, id).ok_or(Error::UnknownProcess)?;
        if process.descriptors.is_full() {
            return Err(Error::DescriptorLimit);
        }
        let file = self
            .reader
            .open_path(path, process.credentials, scratch, limits)
            .map_err(Error::Lookup)?;
        process
            .descriptors
            .insert(file)
            .map_err(|_| Error::DescriptorLimit)
    }

    pub fn read(
        &mut self,
        id: NonZeroU64,
        descriptor: usize,
        output: &mut [u8],
        scratch: ReadScratch<'_>,
    ) -> Result<usize, Error<D::Error>> {
        self.check_not_released()?;
        let process = process(&mut self.processes, id).ok_or(Error::UnknownProcess)?;
        process
            .descriptors
            .read_with(
                descriptor,
                output,
                &mut Backend {
                    reader: &mut self.reader,
                    scratch,
                },
            )
            .map_err(Error::Descriptor)
    }

    pub fn seek(
        &mut self,
        id: NonZeroU64,
        descriptor: usize,
        seek: Seek,
    ) -> Result<u64, Error<D::Error>> {
        self.check_not_released()?;
        let process = process(&mut self.processes, id).ok_or(Error::UnknownProcess)?;
        process
            .descriptors
            .seek_with(
                descriptor,
                seek,
                &mut Backend {
                    reader: &mut self.reader,
                    // Seeking uses length only, never data transfer scratch.
                    scratch: ReadScratch {
                        inode: &mut [],
                        sector: &mut [],
                        limit: NonZeroU32::MIN,
                    },
                },
            )
            .map_err(Error::Descriptor)
    }

    pub fn close(&mut self, id: NonZeroU64, descriptor: usize) -> Result<(), Error<D::Error>> {
        self.check_not_released()?;
        let process = process(&mut self.processes, id).ok_or(Error::UnknownProcess)?;
        process
            .descriptors
            .close(descriptor)
            .ok_or(Error::InvalidDescriptor)?;
        Ok(())
    }
}

fn process<const FILES: usize, const PROCESSES: usize>(
    processes: &mut [Option<Process<FILES>>; PROCESSES],
    id: NonZeroU64,
) -> Option<&mut Process<FILES>> {
    processes
        .iter_mut()
        .flatten()
        .find(|process| process.id == id)
}

struct Backend<'a, 'device, 'root, D> {
    reader: &'a mut Reader<'device, 'root, D>,
    scratch: ReadScratch<'a>,
}

impl<D: BlockDevice> ReadBackend<OpenFile> for Backend<'_, '_, '_, D> {
    type Error = volume_read::Error<D::Error>;

    fn length(&mut self, file: &mut OpenFile) -> Result<u64, Self::Error> {
        self.reader.open_length(file)
    }

    fn read_at(
        &mut self,
        file: &mut OpenFile,
        offset: u64,
        output: &mut [u8],
    ) -> Result<usize, Self::Error> {
        self.reader.read_open(
            file,
            offset,
            output,
            self.scratch.inode,
            self.scratch.sector,
            self.scratch.limit,
        )
    }
}
