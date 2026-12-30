//! Scheduler adapter for an exclusively admitted writable partition.

use alloc::vec::Vec;
use bnix_initramfs::Archive;
use bnix_rootfs::{
    file::{Access, Credentials},
    file_write::{self, PlannerWorkspace},
    inode_index, inventory,
    mounted::{ReadScratch, ReleaseError, ReleaseEvidence},
    namespace_edit,
    publication_guard::Snapshot,
    volume_read,
    writable_mount::{
        Error as MountError, NestedCreation, NestedRemoval, NestedRenameWithin, WritableMount,
        WriteOptions,
    },
};
use bnix_vfs::Seek;
use core::num::{NonZeroU32, NonZeroU64};

use crate::drivers::pci::FixedRangePolicy;

use super::{
    BAD_ARGUMENT, BAD_HANDLE, CAPACITY, CreateKind, Error, FrameAllocator, IO_ERROR, MOUNT_PREFIX,
    MountBackend, OpenAccess, RemoveKind, SECTOR, Tables, boot_backend, elf, limits,
};

const PAYLOAD_LIMIT: usize = 128 * SECTOR;
const CROSS_DEVICE: i64 = -18;
const UNSUPPORTED: i64 = -95;
const FIXED_RANGE_REPORT: &str = "docs/notes/report";
const FIXED_RANGE_OFFSET: u64 = 75;
const FIXED_RANGE_PATCH: &[u8] = b"RANGE";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriteMode {
    Scoped,
    Native,
    Nested,
    NestedCreate,
    NestedGeneral,
    NestedDirectory,
    NestedFixedRange(FixedRangePolicy),
}

// The selected policy is a zero-sized proof of admission, carried by the
// existing discriminator. It adds no owner field or new allocation.
const _: () = assert!(core::mem::size_of::<WriteMode>() == 1);

impl WriteMode {
    fn fixed_range(self) -> Option<FixedRangePolicy> {
        match self {
            Self::NestedFixedRange(policy) => Some(policy),
            _ => None,
        }
    }

    fn path(self) -> volume_read::Limits {
        self.fixed_range()
            .map_or_else(limits, FixedRangePolicy::path)
    }

    fn inventory_budget(self) -> u32 {
        self.fixed_range()
            .map_or(8, FixedRangePolicy::inventory_budget)
    }
}

mod owner;

use owner::{FilesystemBuffers, LookupBuffers};

type Backend<'a, D, I> = owner::Backend<'a, D, I, WriteMode>;

impl owner::LoanPolicy for WriteMode {
    fn loan(
        self,
        _device: &impl PlannerWorkspace,
        _identity: ([u8; 16], Snapshot),
    ) -> Result<owner::Loan, &'static str> {
        let policy = self
            .fixed_range()
            .ok_or("writable RootFS workspace profile mismatch")?;
        Ok(owner::Loan {
            lookup: policy.lookup(),
            budget: policy.inventory_budget(),
        })
    }
}

impl FilesystemBuffers {
    fn namespace(&mut self) -> namespace_edit::Scratch<'_> {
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
    fn inventory(&mut self) -> inventory::Scratch<'_> {
        inventory::Scratch {
            nodes: &mut self.nodes,
            jobs: &mut self.jobs,
            claims: &mut self.current_claims,
            root: &mut self.root,
            leaf: &mut self.leaf,
            inode: &mut self.inode,
        }
    }
    fn buffered<'a>(&'a mut self, payload: &'a mut [u8]) -> file_write::Scratch<'a> {
        file_write::Scratch {
            nodes: &mut self.nodes,
            jobs: &mut self.jobs,
            current_claims: &mut self.current_claims,
            previous_claims: &mut self.previous_claims,
            root: &mut self.root,
            leaf: &mut self.leaf,
            index: &mut self.index,
            inode: &mut self.inode,
            new_index: &mut self.new_index,
            transfer: &mut self.transfer,
            stage: &mut self.stage,
            payload,
        }
    }
    fn streaming(&mut self) -> file_write::StreamScratch<'_> {
        file_write::StreamScratch {
            nodes: &mut self.nodes,
            jobs: &mut self.jobs,
            current_claims: &mut self.current_claims,
            previous_claims: &mut self.previous_claims,
            root: &mut self.root,
            leaf: &mut self.leaf,
            index: &mut self.index,
            inode: &mut self.inode,
            new_index: &mut self.new_index,
            transfer: &mut self.transfer,
            stage: &mut self.stage,
        }
    }
}

impl<D: PlannerWorkspace, I: AsMut<[Option<inode_index::Entry>]>> MountBackend
    for Backend<'_, D, I>
{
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
        let access = match access {
            OpenAccess::ReadOnly => Access::ReadOnly,
            OpenAccess::WriteOnly => Access::WriteOnly,
            OpenAccess::ReadWrite => Access::ReadWrite,
        };
        if self.mode == WriteMode::NestedDirectory && !matches!(access, Access::ReadOnly) {
            return Err(UNSUPPORTED);
        }
        if self.mode.fixed_range().is_some()
            && !matches!(access, Access::ReadOnly)
            && path != FIXED_RANGE_REPORT
        {
            return Err(UNSUPPORTED);
        }
        if self.mode == WriteMode::NestedGeneral && !matches!(access, Access::ReadOnly) {
            nested_general_child(path)?;
        }
        let result = if matches!(
            self.mode,
            WriteMode::Nested
                | WriteMode::NestedCreate
                | WriteMode::NestedGeneral
                | WriteMode::NestedDirectory
                | WriteMode::NestedFixedRange(_)
        ) {
            self.volume
                .open_path(id, path, access, self.lookup.scratch(self.mode.path()))
        } else {
            self.volume
                .open(id, path, access, self.lookup.scratch(self.mode.path()))
        };
        result.map_err(mount_error)
    }
    fn read(&mut self, id: NonZeroU64, descriptor: usize, output: &mut [u8]) -> Result<usize, i64> {
        self.volume
            .read(
                id,
                descriptor,
                output,
                self.lookup.scratch(self.mode.path()),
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
            .seek(
                id,
                descriptor,
                position,
                self.lookup.scratch(self.mode.path()),
            )
            .map_err(mount_error)
    }
    fn close(&mut self, id: NonZeroU64, descriptor: usize) -> Result<(), i64> {
        self.volume.close(id, descriptor).map_err(mount_error)
    }
    fn write(&mut self, id: NonZeroU64, descriptor: usize, input: &[u8]) -> Result<usize, i64> {
        let options = WriteOptions {
            pinned: &[],
            inventory_budget: self.mode.inventory_budget(),
            transfer: NonZeroU32::MIN,
        };
        let result = match self.mode {
            WriteMode::Nested | WriteMode::NestedGeneral => self.volume.write_streaming_path(
                id,
                descriptor,
                input,
                self.lookup.scratch(self.mode.path()),
                self.buffers.streaming(),
                options,
            ),
            WriteMode::NestedFixedRange(_) => {
                // The only writable open in this profile is the exact report.
                // Reading the owner-bound current cursor with delta zero does
                // not touch the device or advance it. The range writer then
                // independently validates descriptor access, canonical path,
                // full admitted checkpoint and inode before staging any bytes.
                if self.volume.checkpoint().generation.get() != 12
                    || input != FIXED_RANGE_PATCH
                    || self
                        .volume
                        .seek(
                            id,
                            descriptor,
                            Seek::Current(0),
                            self.lookup.scratch(self.mode.path()),
                        )
                        .map_err(mount_error)?
                        != FIXED_RANGE_OFFSET
                {
                    return Err(UNSUPPORTED);
                }
                self.volume.write_streaming_range_path_with_workspace(
                    id,
                    descriptor,
                    input,
                    self.lookup.scratch(self.mode.path()),
                    self.buffers.stream_sectors(),
                    options,
                )
            }
            WriteMode::Native => self.volume.write_streaming(
                id,
                descriptor,
                input,
                self.buffers.streaming(),
                options,
            ),
            WriteMode::Scoped => self.volume.write(
                id,
                descriptor,
                input,
                self.buffers.buffered(&mut self.payload),
                options,
            ),
            WriteMode::NestedCreate | WriteMode::NestedDirectory => return Err(UNSUPPORTED),
        };
        result.map_err(mount_error)
    }
    fn rename(&mut self, id: NonZeroU64, descriptor: usize, destination: &str) -> Result<(), i64> {
        if self.mode == WriteMode::NestedGeneral {
            let path = destination.strip_prefix(MOUNT_PREFIX).ok_or(CROSS_DEVICE)?;
            let (parent, name) = nested_general_child(path)?;
            return self
                .volume
                .rename_file_within(
                    id,
                    NestedRenameWithin {
                        descriptor,
                        parent,
                        name,
                    },
                    &[],
                    self.lookup.scratch(self.mode.path()),
                    self.buffers.namespace(),
                    8,
                )
                .map(|_| ())
                .map_err(|error| match error {
                    MountError::InvalidPath => UNSUPPORTED,
                    other => mount_error(other),
                });
        }
        if matches!(
            self.mode,
            WriteMode::Nested
                | WriteMode::NestedCreate
                | WriteMode::NestedGeneral
                | WriteMode::NestedDirectory
                | WriteMode::NestedFixedRange(_)
        ) {
            return Err(UNSUPPORTED);
        }
        // The scheduler has already captured one canonical absolute path and
        // validated the issuing owner's persistent descriptor. RootFS exposes
        // only its shallow directory, and never renames into the boot archive.
        let name = destination_name(destination)?;
        self.volume
            .rename_open(id, descriptor, name, &[], self.buffers.namespace(), 8)
            .map(|_| ())
            .map_err(mount_error)
    }
    fn remove_entry(&mut self, id: NonZeroU64, path: &str, kind: RemoveKind) -> Result<(), i64> {
        if self.mode == WriteMode::NestedDirectory {
            if path != "docs/notes/folder"
                || !matches!(kind, RemoveKind::Rmdir)
                || self.volume.checkpoint().generation.get() != 13
            {
                return Err(UNSUPPORTED);
            }
            return self
                .volume
                .remove_dir_in(
                    id,
                    NestedRemoval {
                        parent: "docs/notes",
                        name: "folder",
                    },
                    &[],
                    self.lookup.scratch(self.mode.path()),
                    self.buffers.namespace(),
                    8,
                )
                .map(|_| ())
                .map_err(mount_error);
        }
        if self.mode == WriteMode::NestedGeneral {
            if !matches!(kind, RemoveKind::Unlink) {
                return Err(UNSUPPORTED);
            }
            let (parent, name) = nested_general_child(path)?;
            return self
                .volume
                .remove_file_in(
                    id,
                    NestedRemoval { parent, name },
                    &[],
                    self.lookup.scratch(self.mode.path()),
                    self.buffers.namespace(),
                    8,
                )
                .map(|_| ())
                .map_err(mount_error);
        }
        if matches!(
            self.mode,
            WriteMode::Nested
                | WriteMode::NestedCreate
                | WriteMode::NestedGeneral
                | WriteMode::NestedDirectory
                | WriteMode::NestedFixedRange(_)
        ) {
            return Err(UNSUPPORTED);
        }
        let removal = match kind {
            RemoveKind::Unlink => namespace_edit::Removal::Unlink,
            RemoveKind::Rmdir => namespace_edit::Removal::Rmdir,
        };
        self.volume
            .remove_name(id, path, removal, &[], self.buffers.namespace(), 8)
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
        match self.mode {
            WriteMode::NestedDirectory => {
                if path != "docs/notes/folder"
                    || !matches!(kind, CreateKind::Directory)
                    || mode != 0o750
                    || self.volume.checkpoint().generation.get() != 12
                {
                    return Err(UNSUPPORTED);
                }
                return self
                    .volume
                    .create_dir_in(
                        id,
                        NestedCreation {
                            parent: "docs/notes",
                            name: "folder",
                            mode,
                        },
                        &[],
                        self.lookup.scratch(self.mode.path()),
                        self.buffers.namespace(),
                        8,
                    )
                    .map(|_| ())
                    .map_err(mount_error);
            }
            WriteMode::Nested | WriteMode::NestedFixedRange(_) => return Err(UNSUPPORTED),
            WriteMode::NestedCreate | WriteMode::NestedGeneral => {
                if !matches!(kind, CreateKind::File) {
                    return Err(UNSUPPORTED);
                }
                let (parent, name) = if self.mode == WriteMode::NestedGeneral {
                    nested_general_child(path)?
                } else {
                    path.rsplit_once('/').ok_or(BAD_ARGUMENT)?
                };
                return self
                    .volume
                    .create_file_in(
                        id,
                        NestedCreation { parent, name, mode },
                        &[],
                        self.lookup.scratch(self.mode.path()),
                        self.buffers.namespace(),
                        8,
                    )
                    .map(|_| ())
                    .map_err(mount_error);
            }
            _ => {}
        }
        let creation = match kind {
            CreateKind::File => namespace_edit::Creation::File { mode },
            CreateKind::Directory => namespace_edit::Creation::Directory { mode },
        };
        self.volume
            .create_name(id, path, creation, &[], self.buffers.namespace(), 8)
            .map(|_| ())
            .map_err(mount_error)
    }

    fn requires_recovery(&self) -> bool {
        self.volume.requires_recovery()
    }
}

/// The dynamic nested fixture admits mutations only to direct regular-file
/// children of its fixed notes directory. Reject out-of-scope operations
/// before obtaining backend write authority, even with authorized credentials.
fn nested_general_child(path: &str) -> Result<(&str, &str), i64> {
    let (parent, name) = path.rsplit_once('/').ok_or(UNSUPPORTED)?;
    if parent != "docs/notes" || name.is_empty() {
        return Err(UNSUPPORTED);
    }
    Ok((parent, name))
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
        MountError::StreamWrite(file_write::StreamError::File(error)) => {
            mount_error(MountError::Write(error))
        }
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

pub(crate) fn boot<'kernel, D: PlannerWorkspace>(
    tables: &'kernel Tables,
    frames: &mut FrameAllocator<'_>,
    executable: &[u8],
    archive: &Archive<'kernel>,
    device: &mut D,
    identity: ([u8; 16], Snapshot),
    mode: WriteMode,
) -> Result<(), elf::LoadError> {
    if mode.fixed_range().is_some() {
        let mut backend = owner::prepare_loaned(device, identity, mode).map_err(Error::Control)?;
        boot_backend(tables, frames, executable, archive, &mut backend[0], true)
    } else {
        // Preserve the inline legacy index and its existing allocation policy.
        let mut backend = prepare_inline(device, identity, mode)?;
        boot_backend(tables, frames, executable, archive, &mut backend[0], true)
    }
}

type InlineOwner<'device, D> = Backend<'device, D, [Option<inode_index::Entry>; 64]>;

// Construct the large fixed descriptor table outside the native scheduling
// call stack, using a fallible heap allocation. The BSP's guarded stack is
// limited to 64 KiB and child ELF loading has its own substantial frame.
#[inline(never)]
fn prepare_inline<D: PlannerWorkspace>(
    device: &mut D,
    identity: ([u8; 16], Snapshot),
    mode: WriteMode,
) -> Result<Vec<InlineOwner<'_, D>>, elf::LoadError> {
    if mode.fixed_range().is_some() {
        return Err(Error::Control("writable RootFS workspace profile mismatch").into());
    }
    let native = mode != WriteMode::Scoped;
    let mut buffers = FilesystemBuffers::new(native, false).map_err(Error::Control)?;
    let payload = if native {
        Vec::new()
    } else {
        owner::filled_buffer(PAYLOAD_LIMIT, 0).map_err(Error::Control)?
    };
    let mut backend = Vec::new();
    backend
        .try_reserve_exact(1)
        .map_err(|_| Error::Control("writable RootFS owner allocation failed"))?;
    let (volume_id, pair) = identity;
    let volume = WritableMount::mount_snapshot(
        device,
        volume_id,
        pair,
        &mut [0; SECTOR],
        buffers.inventory(),
        8,
    )
    .map_err(|_| Error::Control("writable RootFS mount validation failed"))?;
    backend.push(Backend {
        volume,
        lookup: LookupBuffers::new([None; 64]),
        buffers,
        payload,
        mode,
    });
    Ok(backend)
}
