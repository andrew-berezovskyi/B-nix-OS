//! Scheduler adapter for an exclusively admitted writable partition.

use alloc::vec::Vec;
use bnix_initramfs::Archive;
use bnix_rootfs::{
    commit::WritableBlockDevice,
    file::{Access, Credentials},
    file_write, inode_index, inventory,
    mounted::ReadScratch,
    namespace_edit,
    space::Extent,
    volume_read::{self, PathScratch},
    writable_mount::{Error as MountError, LookupScratch, WritableMount, WriteOptions},
};
use bnix_vfs::Seek;
use core::num::{NonZeroU32, NonZeroU64};

use super::{
    BAD_ARGUMENT, BAD_HANDLE, CAPACITY, CreateKind, Error, FrameAllocator, IO_ERROR, MOUNT_PREFIX,
    MountBackend, OpenAccess, RemoveKind, SECTOR, Tables, boot_backend, elf, limits,
};

const EMPTY: Extent = Extent { start: 0, end: 0 };
const PAYLOAD_LIMIT: usize = 128 * SECTOR;
const CROSS_DEVICE: i64 = -18;

struct NamespaceBuffers {
    nodes: [inventory::Node; 2],
    jobs: [inventory::DirectoryJob; 1],
    current_claims: [Extent; 12],
    previous_claims: [Extent; 12],
    root: [u8; SECTOR],
    leaf: [u8; SECTOR],
    index: [u8; SECTOR],
    new_leaf: [u8; SECTOR],
    new_index: [u8; SECTOR],
    transfer: [u8; SECTOR],
}

impl NamespaceBuffers {
    fn new() -> Self {
        Self {
            nodes: [inventory::Node::default(); 2],
            jobs: [inventory::DirectoryJob::default(); 1],
            current_claims: [EMPTY; 12],
            previous_claims: [EMPTY; 12],
            root: [0; SECTOR],
            leaf: [0; SECTOR],
            index: [0; SECTOR],
            new_leaf: [0; SECTOR],
            new_index: [0; SECTOR],
            transfer: [0; SECTOR],
        }
    }
    fn scratch(&mut self) -> namespace_edit::Scratch<'_> {
        namespace_edit::Scratch {
            nodes: &mut self.nodes,
            jobs: &mut self.jobs,
            current_claims: &mut self.current_claims,
            previous_claims: &mut self.previous_claims,
            root: &mut self.root,
            leaf: &mut self.leaf,
            index: &mut self.index,
            new_leaf: &mut self.new_leaf,
            new_index: &mut self.new_index,
            transfer: &mut self.transfer,
        }
    }
}

struct LookupBuffers {
    root: [u8; SECTOR],
    sector: [u8; SECTOR],
    inode: [u8; SECTOR],
    extents: [Extent; 8],
    index: [Option<inode_index::Entry>; 64],
}

impl LookupBuffers {
    fn new() -> Self {
        Self {
            root: [0; SECTOR],
            sector: [0; SECTOR],
            inode: [0; SECTOR],
            extents: [EMPTY; 8],
            index: [None; 64],
        }
    }
    fn scratch(&mut self) -> LookupScratch<'_> {
        LookupScratch {
            root: &mut self.root,
            path: PathScratch {
                extents: &mut self.extents,
                index: &mut self.index,
                sector: &mut self.sector,
                inode: &mut self.inode,
            },
            limits: limits(),
        }
    }
}

struct Backend<'device, D: WritableBlockDevice> {
    volume: WritableMount<'device, D, CAPACITY, CAPACITY>,
    lookup: LookupBuffers,
    payload: Vec<u8>,
}

impl<D: WritableBlockDevice> MountBackend for Backend<'_, D> {
    fn register(&mut self, id: NonZeroU64, credentials: Credentials) -> Result<(), i64> {
        self.volume.register(id, credentials).map_err(mount_error)
    }
    fn remove(&mut self, id: NonZeroU64) -> Result<(), i64> {
        self.volume.remove(id).map_err(mount_error)
    }
    fn open(&mut self, id: NonZeroU64, path: &str, access: OpenAccess) -> Result<usize, i64> {
        let access = match access {
            OpenAccess::ReadOnly => Access::ReadOnly,
            OpenAccess::WriteOnly => Access::WriteOnly,
            OpenAccess::ReadWrite => Access::ReadWrite,
        };
        self.volume
            .open(id, path, access, self.lookup.scratch())
            .map_err(mount_error)
    }
    fn read(&mut self, id: NonZeroU64, descriptor: usize, output: &mut [u8]) -> Result<usize, i64> {
        self.volume
            .read(
                id,
                descriptor,
                output,
                self.lookup.scratch(),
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
            .seek(id, descriptor, position, self.lookup.scratch())
            .map_err(mount_error)
    }
    fn close(&mut self, id: NonZeroU64, descriptor: usize) -> Result<(), i64> {
        self.volume.close(id, descriptor).map_err(mount_error)
    }
    fn write(&mut self, id: NonZeroU64, descriptor: usize, input: &[u8]) -> Result<usize, i64> {
        self.volume
            .write(
                id,
                descriptor,
                input,
                file_write::Scratch {
                    nodes: &mut [inventory::Node::default(); 2],
                    jobs: &mut [],
                    current_claims: &mut [EMPTY; 12],
                    previous_claims: &mut [EMPTY; 12],
                    root: &mut [0; SECTOR],
                    leaf: &mut [0; SECTOR],
                    index: &mut [0; SECTOR],
                    inode: &mut [0; SECTOR],
                    new_index: &mut [0; SECTOR],
                    transfer: &mut [0; SECTOR],
                    stage: &mut [0; SECTOR * 2],
                    payload: &mut self.payload,
                },
                WriteOptions {
                    pinned: &[],
                    inventory_budget: 4,
                    transfer: NonZeroU32::MIN,
                },
            )
            .map_err(mount_error)
    }
    fn rename(&mut self, id: NonZeroU64, descriptor: usize, destination: &str) -> Result<(), i64> {
        // The scheduler has already captured one canonical absolute path and
        // validated the issuing owner's persistent descriptor. RootFS exposes
        // only its shallow directory, and never renames into the boot archive.
        let name = destination_name(destination)?;
        let mut buffers = NamespaceBuffers::new();
        self.volume
            .rename_open(id, descriptor, name, &[], buffers.scratch(), 8)
            .map(|_| ())
            .map_err(mount_error)
    }
    fn remove_entry(&mut self, id: NonZeroU64, path: &str, kind: RemoveKind) -> Result<(), i64> {
        let removal = match kind {
            RemoveKind::Unlink => namespace_edit::Removal::Unlink,
            RemoveKind::Rmdir => namespace_edit::Removal::Rmdir,
        };
        let mut buffers = NamespaceBuffers::new();
        self.volume
            .remove_name(id, path, removal, &[], buffers.scratch(), 8)
            .map(|_| ())
            .map_err(mount_error)
    }

    fn create_entry(
        &mut self,
        id: NonZeroU64,
        path: &str,
        kind: CreateKind,
        mode: u16,
    ) -> Result<(), i64> {
        let creation = match kind {
            CreateKind::File => namespace_edit::Creation::File { mode },
            CreateKind::Directory => namespace_edit::Creation::Directory { mode },
        };
        let mut buffers = NamespaceBuffers::new();
        self.volume
            .create_name(id, path, creation, &[], buffers.scratch(), 8)
            .map(|_| ())
            .map_err(mount_error)
    }

    fn requires_recovery(&self) -> bool {
        self.volume.requires_recovery()
    }
}

fn destination_name(destination: &str) -> Result<&str, i64> {
    if destination == MOUNT_PREFIX.trim_end_matches('/') {
        return Err(BAD_ARGUMENT);
    }
    let name = destination.strip_prefix(MOUNT_PREFIX).ok_or(CROSS_DEVICE)?;
    if name.is_empty() || name.contains('/') {
        return Err(BAD_ARGUMENT);
    }
    Ok(name)
}

fn mount_error<E>(error: MountError<E>) -> i64 {
    match error {
        MountError::UnknownProcess | MountError::InvalidDescriptor | MountError::Access => {
            BAD_HANDLE
        }
        MountError::DescriptorLimit | MountError::ProcessLimit => -24,
        MountError::Lookup(volume_read::Error::Denied)
        | MountError::Write(file_write::Error::Denied)
        | MountError::Namespace(namespace_edit::Error::Denied) => -13,
        MountError::Lookup(volume_read::Error::Missing)
        | MountError::Write(file_write::Error::Missing)
        | MountError::Namespace(namespace_edit::Error::Missing) => -2,
        MountError::Lookup(volume_read::Error::NotDirectory)
        | MountError::Namespace(namespace_edit::Error::NotDirectory) => -20,
        MountError::Lookup(volume_read::Error::NotFile)
        | MountError::Write(file_write::Error::NotFile)
        | MountError::Namespace(namespace_edit::Error::NotFile) => -21,
        MountError::InvalidPath
        | MountError::Offset
        | MountError::Write(file_write::Error::OffsetOverflow)
        | MountError::Namespace(namespace_edit::Error::BadName) => BAD_ARGUMENT,
        MountError::Write(file_write::Error::Full)
        | MountError::Namespace(namespace_edit::Error::Full) => -28,
        MountError::Namespace(namespace_edit::Error::Exists) => -17,
        MountError::Namespace(namespace_edit::Error::InodeInUse(_)) => -17,
        MountError::Namespace(namespace_edit::Error::IdentityExhausted) => -75,
        MountError::Namespace(namespace_edit::Error::Busy) => -16,
        MountError::Namespace(namespace_edit::Error::NotEmpty) => -39,
        MountError::Write(file_write::Error::TooLarge) => -27,
        MountError::Stale
        | MountError::Write(file_write::Error::Stale)
        | MountError::Namespace(namespace_edit::Error::Stale) => -116,
        _ => IO_ERROR,
    }
}

pub(crate) fn boot<'kernel, D: WritableBlockDevice>(
    tables: &'kernel Tables,
    frames: &mut FrameAllocator<'_>,
    executable: &[u8],
    archive: &Archive<'kernel>,
    device: &mut D,
    volume_id: [u8; 16],
) -> Result<(), elf::LoadError> {
    let mut backend = prepare_backend(device, volume_id)?;
    boot_backend(tables, frames, executable, archive, &mut backend[0], true)
}

// Construct the large fixed descriptor table outside the native scheduling
// call stack, using a fallible heap allocation. The BSP's guarded stack is
// limited to 64 KiB and child ELF loading has its own substantial frame.
#[inline(never)]
fn prepare_backend<'device, D: WritableBlockDevice>(
    device: &'device mut D,
    volume_id: [u8; 16],
) -> Result<Vec<Backend<'device, D>>, elf::LoadError> {
    let volume = WritableMount::mount(
        device,
        volume_id,
        &mut [0; SECTOR],
        inventory::Scratch {
            nodes: &mut [inventory::Node::default(); 2],
            jobs: &mut [inventory::DirectoryJob::default(); 1],
            claims: &mut [EMPTY; 12],
            root: &mut [0; SECTOR],
            leaf: &mut [0; SECTOR],
            inode: &mut [0; SECTOR],
        },
        8,
    )
    .map_err(|_| Error::Control("writable RootFS mount validation failed"))?;
    let mut payload = Vec::new();
    payload
        .try_reserve_exact(PAYLOAD_LIMIT)
        .map_err(|_| Error::Control("writable RootFS scratch allocation failed"))?;
    payload.resize(PAYLOAD_LIMIT, 0);
    let mut backend = Vec::new();
    backend
        .try_reserve_exact(1)
        .map_err(|_| Error::Control("writable RootFS owner allocation failed"))?;
    backend.push(Backend {
        volume,
        lookup: LookupBuffers::new(),
        payload,
    });
    Ok(backend)
}
