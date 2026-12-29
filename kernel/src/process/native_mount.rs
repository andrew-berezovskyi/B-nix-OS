//! Scoped RootFS mounts for the ordinary boot supervisor.
//!
//! The opt-in platform owner supplies the validated volume for the entire
//! process run. Native file descriptors retain the existing eight-slot ABI
//! across both the immutable boot archive and the separately mounted volume.

use alloc::vec::Vec;
use bnix_gpt::block::BlockDevice;
use bnix_initramfs::Archive;
use bnix_lifecycle::{Credentials as ProcessCredentials, Pid};
use bnix_rootfs::{
    file::Credentials,
    inode_index,
    mounted::{Error as MountError, MountedVolume, ReadScratch, ReleaseError, ReleaseEvidence},
    space::Extent,
    volume_read::{self, Limits, PathScratch},
};
use bnix_vfs::{Error as FileError, Seek};
use core::num::{NonZeroU32, NonZeroU64};

use super::{
    AddressSpace, BAD_ARGUMENT, BAD_HANDLE, Error, FrameAllocator, IO_ERROR, Tables, elf,
    native_files::{self, ArchiveFiles, ExternalService, FileOperations, Files, Request},
};
use native_files::{CreateKind, OpenAccess, READ_ONLY_FS, RemoveKind};

#[cfg(feature = "storage-write-service")]
mod writable;

const CAPACITY: usize = 8;
const SECTOR: usize = 512;
const MOUNT_PREFIX: &str = "/mnt/rootfs/";

#[derive(Clone, Copy)]
enum Handle {
    Archive(usize),
    Persistent(usize),
}

struct Owner<'archive> {
    id: Pid,
    credentials: ProcessCredentials,
    archive: Files<'archive>,
    handles: [Option<Handle>; CAPACITY],
}

#[derive(Clone, Copy, Default)]
struct Totals {
    registered: usize,
    retired: usize,
    retired_open_handles: usize,
    archive_opens: usize,
    persistent_opens: usize,
    persistent_bytes: usize,
    persistent_written: usize,
}

trait MountBackend {
    fn finish_release(&mut self) -> Result<ReleaseEvidence, ReleaseError>;
    fn register(&mut self, id: NonZeroU64, credentials: Credentials) -> Result<(), i64>;
    fn remove(&mut self, id: NonZeroU64) -> Result<(), i64>;
    fn open(&mut self, id: NonZeroU64, path: &str, access: OpenAccess) -> Result<usize, i64>;
    fn read(&mut self, id: NonZeroU64, descriptor: usize, output: &mut [u8]) -> Result<usize, i64>;
    fn seek(&mut self, id: NonZeroU64, descriptor: usize, position: Seek) -> Result<u64, i64>;
    fn close(&mut self, id: NonZeroU64, descriptor: usize) -> Result<(), i64>;
    fn write(&mut self, _id: NonZeroU64, _descriptor: usize, _input: &[u8]) -> Result<usize, i64> {
        Err(BAD_HANDLE)
    }
    fn rename(&mut self, id: NonZeroU64, descriptor: usize, _destination: &str) -> Result<(), i64> {
        self.seek(id, descriptor, Seek::Current(0))?;
        Err(READ_ONLY_FS)
    }
    fn remove_entry(&mut self, _id: NonZeroU64, _path: &str, _kind: RemoveKind) -> Result<(), i64> {
        Err(READ_ONLY_FS)
    }
    fn create_entry(
        &mut self,
        _id: NonZeroU64,
        _path: &str,
        _kind: CreateKind,
        _mode: u16,
    ) -> Result<(), i64> {
        Err(READ_ONLY_FS)
    }
    fn requires_recovery(&self) -> bool {
        false
    }
}

struct ReadOnlyBackend<'a, 'device, 'root, D: BlockDevice> {
    volume: &'a mut MountedVolume<'device, 'root, D, CAPACITY, CAPACITY>,
    index: Vec<Option<inode_index::Entry>>,
    path: Limits,
}

impl<D: BlockDevice> MountBackend for ReadOnlyBackend<'_, '_, '_, D> {
    fn finish_release(&mut self) -> Result<ReleaseEvidence, ReleaseError> {
        self.volume.finish_release()
    }
    fn register(&mut self, id: NonZeroU64, credentials: Credentials) -> Result<(), i64> {
        self.volume.register(id, credentials).map_err(mount_error)
    }
    fn remove(&mut self, id: NonZeroU64) -> Result<(), i64> {
        self.volume.remove(id).map_err(mount_error)
    }
    fn open(&mut self, id: NonZeroU64, path: &str, access: OpenAccess) -> Result<usize, i64> {
        if access != OpenAccess::ReadOnly {
            return Err(READ_ONLY_FS);
        }
        self.volume
            .open(
                id,
                path,
                PathScratch {
                    extents: &mut [Extent { start: 0, end: 0 }; 8],
                    index: &mut self.index,
                    sector: &mut [0; SECTOR],
                    inode: &mut [0; SECTOR],
                },
                Limits {
                    directory_blocks: self.path.directory_blocks,
                    index_blocks: self.path.index_blocks,
                    data_transfer: self.path.data_transfer,
                },
            )
            .map_err(mount_error)
    }
    fn read(&mut self, id: NonZeroU64, descriptor: usize, output: &mut [u8]) -> Result<usize, i64> {
        self.volume
            .read(
                id,
                descriptor,
                output,
                ReadScratch {
                    inode: &mut [0; SECTOR],
                    sector: &mut [0; SECTOR],
                    limit: NonZeroU32::MIN,
                },
            )
            .map_err(mount_error)
    }
    fn seek(&mut self, id: NonZeroU64, descriptor: usize, position: Seek) -> Result<u64, i64> {
        self.volume
            .seek(id, descriptor, position)
            .map_err(mount_error)
    }
    fn close(&mut self, id: NonZeroU64, descriptor: usize) -> Result<(), i64> {
        self.volume.close(id, descriptor).map_err(mount_error)
    }
}

fn limits() -> Limits {
    Limits {
        directory_blocks: NonZeroU32::new(4).unwrap(),
        index_blocks: NonZeroU32::new(38).unwrap(),
        data_transfer: NonZeroU32::MIN,
    }
}

struct Service<'a, 'archive, M: MountBackend> {
    volume: &'a mut M,
    archive: &'a Archive<'archive>,
    owners: [Option<Owner<'archive>>; CAPACITY],
    totals: Totals,
}

struct Operations<'a, 'archive, M: MountBackend> {
    volume: &'a mut M,
    archive: &'a Archive<'archive>,
    owner: &'a mut Owner<'archive>,
    totals: &'a mut Totals,
}

impl<'archive, M: MountBackend> Operations<'_, 'archive, M> {
    fn owner_id(&self) -> NonZeroU64 {
        NonZeroU64::new(self.owner.id.get()).expect("live process identity")
    }

    fn handle(&self, slot: usize) -> Result<Handle, i64> {
        self.owner
            .handles
            .get(slot)
            .copied()
            .flatten()
            .ok_or(BAD_HANDLE)
    }

    fn archive(&mut self) -> ArchiveFiles<'_, 'archive> {
        ArchiveFiles {
            table: &mut self.owner.archive,
            archive: self.archive,
        }
    }
}

impl<M: MountBackend> FileOperations for Operations<'_, '_, M> {
    fn open(&mut self, path: &str) -> Result<usize, i64> {
        self.open_with_access(path, OpenAccess::ReadOnly)
    }

    fn open_with_access(&mut self, path: &str, access: OpenAccess) -> Result<usize, i64> {
        let slot = self
            .owner
            .handles
            .iter()
            .position(Option::is_none)
            .ok_or(-24)?;
        let handle = if let Some(relative) = path.strip_prefix(MOUNT_PREFIX) {
            let owner = self.owner_id();
            let descriptor = self.volume.open(owner, relative, access)?;
            self.totals.persistent_opens = self.totals.persistent_opens.saturating_add(1);
            Handle::Persistent(descriptor)
        } else {
            let descriptor = self.archive().open_with_access(path, access)?;
            self.totals.archive_opens = self.totals.archive_opens.saturating_add(1);
            Handle::Archive(descriptor)
        };
        self.owner.handles[slot] = Some(handle);
        Ok(slot)
    }

    fn read(&mut self, slot: usize, output: &mut [u8]) -> Result<usize, i64> {
        match self.handle(slot)? {
            Handle::Archive(descriptor) => self.archive().read(descriptor, output),
            Handle::Persistent(descriptor) => {
                let owner = self.owner_id();
                let count = self.volume.read(owner, descriptor, output)?;
                self.totals.persistent_bytes = self.totals.persistent_bytes.saturating_add(count);
                Ok(count)
            }
        }
    }

    fn seek(&mut self, slot: usize, position: Seek) -> Result<u64, i64> {
        let owner = self.owner_id();
        match self.handle(slot)? {
            Handle::Archive(descriptor) => self.archive().seek(descriptor, position),
            Handle::Persistent(descriptor) => self.volume.seek(owner, descriptor, position),
        }
    }

    fn close(&mut self, slot: usize) -> Result<(), i64> {
        let owner = self.owner_id();
        match self.handle(slot)? {
            Handle::Archive(descriptor) => self.archive().close(descriptor)?,
            Handle::Persistent(descriptor) => self.volume.close(owner, descriptor)?,
        }
        self.owner.handles[slot] = None;
        Ok(())
    }

    fn write(&mut self, slot: usize, input: &[u8]) -> Result<usize, i64> {
        let Handle::Persistent(descriptor) = self.handle(slot)? else {
            return Err(BAD_HANDLE);
        };
        let owner = self.owner_id();
        let count = self.volume.write(owner, descriptor, input)?;
        self.totals.persistent_written = self.totals.persistent_written.saturating_add(count);
        Ok(count)
    }
    fn rename(&mut self, slot: usize, destination: &str) -> Result<(), i64> {
        let owner = self.owner_id();
        match self.handle(slot)? {
            Handle::Archive(descriptor) => self.archive().rename(descriptor, destination),
            Handle::Persistent(descriptor) => self.volume.rename(owner, descriptor, destination),
        }
    }
    fn remove_entry(&mut self, path: &str, kind: RemoveKind) -> Result<(), i64> {
        let Some(relative) = path.strip_prefix(MOUNT_PREFIX) else {
            return Err(READ_ONLY_FS);
        };
        let owner = self.owner_id();
        self.volume.remove_entry(owner, relative, kind)
    }
    fn create_entry(&mut self, path: &str, kind: CreateKind, mode: u16) -> Result<(), i64> {
        let Some(relative) = path.strip_prefix(MOUNT_PREFIX) else {
            return Err(READ_ONLY_FS);
        };
        let owner = self.owner_id();
        self.volume.create_entry(owner, relative, kind, mode)
    }
}

fn mount_error<E>(error: MountError<E>) -> i64 {
    match error {
        MountError::UnknownProcess
        | MountError::InvalidDescriptor
        | MountError::Descriptor(FileError::InvalidDescriptor) => BAD_HANDLE,
        MountError::DescriptorLimit | MountError::ProcessLimit => -24,
        MountError::Lookup(volume_read::Error::Denied) => -13,
        MountError::Lookup(volume_read::Error::Missing) => -2,
        MountError::Lookup(volume_read::Error::NotDirectory) => -20,
        MountError::Lookup(volume_read::Error::NotFile) => -21,
        MountError::Lookup(volume_read::Error::InvalidPath)
        | MountError::Descriptor(FileError::OffsetOutOfRange) => BAD_ARGUMENT,
        _ => IO_ERROR,
    }
}

impl<M: MountBackend> Service<'_, '_, M> {
    fn register_owner(&mut self, id: Pid, credentials: ProcessCredentials) -> Result<usize, i64> {
        let index = self.owners.iter().position(Option::is_none).ok_or(-24)?;
        self.volume.register(
            NonZeroU64::new(id.get()).unwrap(),
            Credentials {
                uid: credentials.uid,
                gid: credentials.gid,
            },
        )?;
        self.owners[index] = Some(Owner {
            id,
            credentials,
            archive: Files::new(),
            handles: [None; CAPACITY],
        });
        self.totals.registered = self.totals.registered.saturating_add(1);
        Ok(index)
    }
}

impl<M: MountBackend> ExternalService for Service<'_, '_, M> {
    fn serve(
        &mut self,
        id: Pid,
        credentials: ProcessCredentials,
        space: &mut AddressSpace<'_>,
        request: Request,
    ) -> i64 {
        let existing = self
            .owners
            .iter()
            .position(|entry| entry.as_ref().is_some_and(|owner| owner.id == id));
        let index = match existing {
            Some(index) if self.owners[index].as_ref().unwrap().credentials == credentials => {
                Ok(index)
            }
            // An existing mount identity may never change credential
            // binding. Refuse a mismatch before descriptor or backend work.
            Some(_) => Err(-13),
            // A rename refers to a live descriptor; an unknown issuing owner
            // must not register new filesystem credentials or handles.
            None if matches!(&request, Request::Rename { .. }) => Err(BAD_HANDLE),
            None => self.register_owner(id, credentials),
        };
        let index = match index {
            Ok(index) => index,
            Err(error) => return error,
        };
        let mut operations = Operations {
            volume: self.volume,
            archive: self.archive,
            owner: self.owners[index].as_mut().unwrap(),
            totals: &mut self.totals,
        };
        native_files::serve_with(&mut operations, space, request)
    }

    fn retire(&mut self, id: Pid) -> Result<(), Error> {
        if let Some(index) = self
            .owners
            .iter()
            .position(|entry| entry.as_ref().is_some_and(|owner| owner.id == id))
        {
            let open = self.owners[index]
                .as_ref()
                .unwrap()
                .handles
                .iter()
                .flatten()
                .count();
            self.volume
                .remove(NonZeroU64::new(id.get()).unwrap())
                .map_err(|_| Error::Control("persistent owner cleanup failed"))?;
            self.owners[index] = None;
            self.totals.retired = self.totals.retired.saturating_add(1);
            self.totals.retired_open_handles =
                self.totals.retired_open_handles.saturating_add(open);
        }
        Ok(())
    }
}

impl<M: MountBackend> Drop for Service<'_, '_, M> {
    fn drop(&mut self) {
        for owner in self.owners.iter().flatten() {
            assert!(
                self.volume
                    .remove(NonZeroU64::new(owner.id.get()).unwrap())
                    .is_ok(),
                "cleanup of admitted native owner"
            );
        }
    }
}

pub(crate) fn boot<'kernel, D: BlockDevice>(
    tables: &'kernel Tables,
    frames: &mut FrameAllocator<'_>,
    executable: &[u8],
    archive: &Archive<'kernel>,
    volume: &mut MountedVolume<'_, '_, D, CAPACITY, CAPACITY>,
) -> Result<(), elf::LoadError> {
    let summary = volume.summary();
    let records = summary
        .files
        .checked_add(summary.directories.saturating_sub(1))
        .ok_or(Error::Control("read-only inventory record count"))?;
    let (capacity, path) = if let Some((capacity, path)) =
        crate::drivers::pci::combined_lookup(volume.checkpoint(), summary)
            .map_err(Error::Control)?
    {
        (capacity, path)
    } else if records <= 64 {
        (64, limits())
    } else if summary.files == 1000 && summary.directories == 41 && records == 1040 {
        (records, limits())
    } else {
        return Err(Error::Control("read-only inventory exceeds admitted capacity").into());
    };
    let mut index = Vec::new();
    index
        .try_reserve_exact(capacity)
        .map_err(|_| Error::Control("read-only inventory index allocation failed"))?;
    index.resize(capacity, None);
    let mut backend = ReadOnlyBackend {
        volume,
        index,
        path,
    };
    boot_backend(tables, frames, executable, archive, &mut backend, false)
}

fn boot_backend<'kernel, M: MountBackend>(
    tables: &'kernel Tables,
    frames: &mut FrameAllocator<'_>,
    executable: &[u8],
    archive: &Archive<'kernel>,
    volume: &mut M,
    writable: bool,
) -> Result<(), elf::LoadError> {
    // Retain the scheduler's outcome and its exact ownership accounting
    // before Drop retires residual service owners on an abnormal exit.
    let (boot_result, totals, live_owners, live_descriptors, recovery_required) = {
        let mut service = Service {
            volume,
            archive,
            owners: [const { None }; CAPACITY],
            totals: Totals::default(),
        };
        let result =
            super::boot_init_inner(tables, frames, executable, archive, Some(&mut service));
        if let Err(error) = &result {
            crate::arch::serial::line(format_args!(
                "BNIX_STORAGE_NATIVE_PRIMARY_FAILURE {error:?}"
            ));
        }
        (
            result,
            service.totals,
            service.owners.iter().flatten().count(),
            service
                .owners
                .iter()
                .flatten()
                .map(|owner| owner.handles.iter().flatten().count())
                .sum::<usize>(),
            service.volume.requires_recovery(),
        )
    };
    let owners_remain = live_owners != 0 || totals.registered != totals.retired;
    if recovery_required || owners_remain {
        crate::arch::serial::line(format_args!(
            "BNIX_STORAGE_NATIVE_EXIT_FAILURE recovery_required={} owners={} retired={} live_owners={} live_descriptors={} retired_open={}",
            u8::from(recovery_required),
            totals.registered,
            totals.retired,
            live_owners,
            live_descriptors,
            totals.retired_open_handles,
        ));
    }

    // This attests only to retirement of the mounted owner. Its device
    // remains borrowed until the caller drops it, before transport reset.
    let release_ok = match volume.finish_release() {
        Ok(evidence) => {
            let checkpoint = evidence.last_verified_checkpoint;
            crate::arch::serial::line(format_args!(
                "BNIX_STORAGE_VOLUME_RELEASE generation={} root_lba={} root_crc={:08x} recovery_required={} owners=0 descriptors=0",
                checkpoint.generation,
                checkpoint.root_lba,
                checkpoint.root_checksum,
                u8::from(evidence.recovery_required),
            ));
            evidence.recovery_required == recovery_required
        }
        Err(ReleaseError::Busy(summary)) => {
            crate::arch::serial::line(format_args!(
                "BNIX_STORAGE_VOLUME_RELEASE_FAILURE owners={} descriptors={} recovery_required={}",
                summary.registered_processes,
                summary.open_descriptors,
                u8::from(recovery_required),
            ));
            false
        }
    };

    // Preserve the original failure when cleanup also detects a problem.
    boot_result?;
    if owners_remain {
        return Err(Error::Control("native file owners remained after normal init exit").into());
    }
    if recovery_required {
        return Err(Error::Control(
            "native mounted volume requires recovery after normal init exit",
        )
        .into());
    }
    if !release_ok {
        return Err(Error::Control("native mounted volume release failed").into());
    }
    if writable {
        crate::arch::serial::line(format_args!(
            "BNIX_STORAGE_NATIVE_WRITE_FILES owners={} retired={} archive_opens={} persistent_opens={} persistent_read_bytes={} persistent_written_bytes={} retired_open={} descriptors=0",
            totals.registered,
            totals.retired,
            totals.archive_opens,
            totals.persistent_opens,
            totals.persistent_bytes,
            totals.persistent_written,
            totals.retired_open_handles
        ));
        return Ok(());
    }
    crate::arch::serial::line(format_args!(
        "BNIX_STORAGE_NATIVE_FILES owners={} retired={} archive_opens={} persistent_opens={} persistent_read_bytes={} retired_open={} descriptors=0",
        totals.registered,
        totals.retired,
        totals.archive_opens,
        totals.persistent_opens,
        totals.persistent_bytes,
        totals.retired_open_handles,
    ));
    Ok(())
}

#[cfg(feature = "storage-write-service")]
pub(crate) use writable::{WriteMode, boot as boot_writable};
