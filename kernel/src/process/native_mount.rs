//! A scoped read-only RootFS mount for the ordinary boot supervisor.
//!
//! The opt-in platform owner supplies the validated volume for the entire
//! process run. Native file descriptors retain the existing eight-slot ABI
//! across both the immutable boot archive and the separately mounted volume.

use bnix_gpt::block::BlockDevice;
use bnix_initramfs::Archive;
use bnix_lifecycle::{INIT, Pid};
use bnix_rootfs::{
    file::Credentials,
    inode_index,
    mounted::{Error as MountError, MountedVolume, ReadScratch},
    space::Extent,
    volume_read::{self, Limits, PathScratch},
};
use bnix_vfs::{Error as FileError, Seek};
use core::num::{NonZeroU32, NonZeroU64};

use super::{
    AddressSpace, BAD_ARGUMENT, BAD_HANDLE, Error, FrameAllocator, IO_ERROR, Tables, elf,
    native_files::{self, ArchiveFiles, ExternalService, FileOperations, Files, Request},
};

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
    archive: Files<'archive>,
    handles: [Option<Handle>; CAPACITY],
}

#[derive(Default)]
struct Totals {
    registered: usize,
    retired: usize,
    retired_open_handles: usize,
    archive_opens: usize,
    persistent_opens: usize,
    persistent_bytes: usize,
}

struct Service<'a, 'device, 'root, 'archive, D: BlockDevice> {
    volume: &'a mut MountedVolume<'device, 'root, D, CAPACITY, CAPACITY>,
    archive: &'a Archive<'archive>,
    owners: [Option<Owner<'archive>>; CAPACITY],
    index: [Option<inode_index::Entry>; 64],
    totals: Totals,
}

struct Operations<'a, 'device, 'root, 'archive, D: BlockDevice> {
    volume: &'a mut MountedVolume<'device, 'root, D, CAPACITY, CAPACITY>,
    archive: &'a Archive<'archive>,
    owner: &'a mut Owner<'archive>,
    index: &'a mut [Option<inode_index::Entry>],
    totals: &'a mut Totals,
}

impl<'archive, D: BlockDevice> Operations<'_, '_, '_, 'archive, D> {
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

impl<D: BlockDevice> FileOperations for Operations<'_, '_, '_, '_, D> {
    fn open(&mut self, path: &str) -> Result<usize, i64> {
        let slot = self
            .owner
            .handles
            .iter()
            .position(Option::is_none)
            .ok_or(-24)?;
        let handle = if let Some(relative) = path.strip_prefix(MOUNT_PREFIX) {
            let owner = self.owner_id();
            let descriptor = self
                .volume
                .open(
                    owner,
                    relative,
                    PathScratch {
                        extents: &mut [Extent { start: 0, end: 0 }; 8],
                        index: self.index,
                        sector: &mut [0; SECTOR],
                        inode: &mut [0; SECTOR],
                    },
                    Limits {
                        directory_blocks: NonZeroU32::new(4).unwrap(),
                        index_blocks: NonZeroU32::new(38).unwrap(),
                        data_transfer: NonZeroU32::MIN,
                    },
                )
                .map_err(mount_error)?;
            self.totals.persistent_opens = self.totals.persistent_opens.saturating_add(1);
            Handle::Persistent(descriptor)
        } else {
            let descriptor = self.archive().open(path)?;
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
                let count = self
                    .volume
                    .read(
                        owner,
                        descriptor,
                        output,
                        ReadScratch {
                            inode: &mut [0; SECTOR],
                            sector: &mut [0; SECTOR],
                            limit: NonZeroU32::MIN,
                        },
                    )
                    .map_err(mount_error)?;
                self.totals.persistent_bytes = self.totals.persistent_bytes.saturating_add(count);
                Ok(count)
            }
        }
    }

    fn seek(&mut self, slot: usize, position: Seek) -> Result<u64, i64> {
        let owner = self.owner_id();
        match self.handle(slot)? {
            Handle::Archive(descriptor) => self.archive().seek(descriptor, position),
            Handle::Persistent(descriptor) => self
                .volume
                .seek(owner, descriptor, position)
                .map_err(mount_error),
        }
    }

    fn close(&mut self, slot: usize) -> Result<(), i64> {
        let owner = self.owner_id();
        match self.handle(slot)? {
            Handle::Archive(descriptor) => self.archive().close(descriptor)?,
            Handle::Persistent(descriptor) => {
                self.volume.close(owner, descriptor).map_err(mount_error)?
            }
        }
        self.owner.handles[slot] = None;
        Ok(())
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

impl<D: BlockDevice> Service<'_, '_, '_, '_, D> {
    fn ensure_owner(&mut self, id: Pid) -> Result<usize, i64> {
        if let Some(index) = self
            .owners
            .iter()
            .position(|entry| entry.as_ref().is_some_and(|owner| owner.id == id))
        {
            return Ok(index);
        }
        let index = self.owners.iter().position(Option::is_none).ok_or(-24)?;
        // This explicit Q35 storage profile only admits the fixed boot init
        // and its allowlisted shell children. It has no login or set-ID API.
        let credentials = if id == INIT {
            Credentials {
                uid: 1000,
                gid: 1000,
            }
        } else {
            Credentials {
                uid: 1001,
                gid: 2002,
            }
        };
        self.volume
            .register(NonZeroU64::new(id.get()).unwrap(), credentials)
            .map_err(mount_error)?;
        self.owners[index] = Some(Owner {
            id,
            archive: Files::new(),
            handles: [None; CAPACITY],
        });
        self.totals.registered = self.totals.registered.saturating_add(1);
        Ok(index)
    }
}

impl<D: BlockDevice> ExternalService for Service<'_, '_, '_, '_, D> {
    fn serve(&mut self, id: Pid, space: &mut AddressSpace<'_>, request: Request) -> i64 {
        let index = match self.ensure_owner(id) {
            Ok(index) => index,
            Err(error) => return error,
        };
        let mut operations = Operations {
            volume: self.volume,
            archive: self.archive,
            owner: self.owners[index].as_mut().unwrap(),
            index: &mut self.index,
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

impl<D: BlockDevice> Drop for Service<'_, '_, '_, '_, D> {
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
    let mut service = Service {
        volume,
        archive,
        owners: [const { None }; CAPACITY],
        index: [None; 64],
        totals: Totals::default(),
    };
    super::boot_init_inner(tables, frames, executable, archive, Some(&mut service))?;
    if service.owners.iter().any(Option::is_some)
        || service.totals.registered != service.totals.retired
    {
        return Err(Error::Control("native file owners remained after normal init exit").into());
    }
    let totals = &service.totals;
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
