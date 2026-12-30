//! Serialized native ownership of a RootFS volume with bounded file and shallow namespace writes.
//!
//! Open handles retain file identity and credentials, not a borrowed device
//! or a stale root. Each access resolves the current durable generation.
//! This owner refuses further I/O after terminal device access errors or an
//! uncertain publication; closing
//! handles remains possible so the device can be recovered and remounted.

use bnix_gpt::{Geometry, block::BlockDevice};
use bnix_vfs::Seek;
use core::{
    convert::Infallible,
    num::{NonZeroU32, NonZeroU64},
};

use crate::{
    Checkpoint,
    commit::WritableBlockDevice,
    directory,
    file::{Access, Credentials},
    file_write::{self, Outcome},
    inventory,
    mounted::{
        Lifecycle, MountError, MountedVolume, OwnershipSummary, ReadScratch, ReleaseError,
        ReleaseEvidence,
    },
    namespace_edit::{self, Change, Creation, GuardedRequest, GuardedTarget, Removal},
    publication_guard::Snapshot,
    space::Extent,
    volume_read::{self, Limits, PathScratch, Reader},
};

const MAX_NAME: usize = 128;

#[derive(Debug, Eq, PartialEq)]
pub enum Error<E> {
    Released,
    Mount(MountError<E>),
    Lookup(volume_read::Error<E>),
    Write(file_write::Error<E>),
    StreamWrite(file_write::StreamError<E, Infallible>),
    Namespace(namespace_edit::Error<E>),
    RecoveryRequired,
    Stale,
    InvalidPath,
    Access,
    DuplicateProcess,
    ProcessLimit,
    UnknownProcess,
    DescriptorLimit,
    InvalidDescriptor,
    Offset,
}

#[derive(Clone, Copy)]
struct Handle {
    name: [u8; MAX_NAME],
    name_len: u8,
    inode: NonZeroU64,
    access: Access,
    cursor: u64,
}

impl Handle {
    fn name(&self) -> &str {
        core::str::from_utf8(&self.name[..usize::from(self.name_len)]).expect("validated filename")
    }
}

/// The kernel already owns this complete immutable syscall input. A source
/// sees only its own checked range, never any preserved filesystem bytes.
struct SliceSource<'a>(&'a [u8]);

impl file_write::Source for SliceSource<'_> {
    type Error = Infallible;

    fn read_at(&mut self, offset: u64, output: &mut [u8]) -> Result<usize, Self::Error> {
        let source = usize::try_from(offset).ok().and_then(|start| {
            start
                .checked_add(output.len())
                .and_then(|end| self.0.get(start..end))
        });
        let Some(source) = source else {
            return Ok(0);
        };
        output.copy_from_slice(source);
        Ok(output.len())
    }
}

struct Process<const FILES: usize> {
    id: NonZeroU64,
    credentials: Credentials,
    handles: [Option<Handle>; FILES],
}

pub struct LookupScratch<'a> {
    pub root: &'a mut [u8],
    pub path: PathScratch<'a>,
    pub limits: Limits,
}

/// Fixed admission sectors for a device-owned inventory workspace. The
/// reopened root stays separate from the inventory scan's temporary sectors.
pub struct MountSectors<'a> {
    pub root: &'a mut [u8],
    pub inventory_root: &'a mut [u8],
    pub inventory_leaf: &'a mut [u8],
    pub inventory_inode: &'a mut [u8],
}

/// The trusted caller supplies an existing target identity or a fresh inode
/// for creation. Credentials and checkpoint authority come from this mount.
pub struct NamespaceRequest<'a> {
    pub name: &'a str,
    pub inode: NonZeroU64,
    pub change: Change<'a>,
}

/// Create an empty regular file or directory under a canonical child parent.
/// The new file ID and its ownership come solely from the mounted owner.
pub struct NestedCreation<'a> {
    pub parent: &'a str,
    pub name: &'a str,
    pub mode: u16,
}

/// Unlink a regular file or remove an empty directory in a canonical child. The target
/// inode is resolved from the authorized namespace and never caller-supplied.
pub struct NestedRemoval<'a> {
    pub parent: &'a str,
    pub name: &'a str,
}

/// Rename the regular-file identity already held by this descriptor. The
/// destination is a basename within the same canonical parent directory.
pub struct NestedRename<'a> {
    pub descriptor: usize,
    pub name: &'a str,
}

/// Rename within a particular authorized canonical parent. The owner checks
/// the stored source descriptor's parent against this scope before I/O.
pub struct NestedRenameWithin<'a> {
    pub descriptor: usize,
    pub parent: &'a str,
    pub name: &'a str,
}

/// Both parent paths are canonical, relative to this volume. The source
/// scope must agree with the descriptor and the new name is a single component.
pub struct NestedMove<'a> {
    pub descriptor: usize,
    pub source_parent: &'a str,
    pub destination_parent: &'a str,
    pub name: &'a str,
}

struct NestedMountEdit<'a> {
    parent: &'a str,
    name: &'a str,
    change: namespace_edit::nested::NestedChange<'a>,
}

enum StreamPath<'a> {
    Shallow,
    Canonical(LookupScratch<'a>),
    FixedRange(LookupScratch<'a>),
}

pub struct WriteOptions<'a> {
    pub pinned: &'a [Extent],
    pub inventory_budget: u32,
    pub transfer: NonZeroU32,
}

struct StreamAuthorization {
    index: usize,
    credentials: Credentials,
    handle: Handle,
    after: u64,
    authorized: Option<volume_read::OpenFile>,
    expected_length: Option<u64>,
}

impl StreamAuthorization {
    fn target(&self, checkpoint: Checkpoint) -> file_write::WriteTarget<'_> {
        file_write::WriteTarget {
            request: file_write::StreamRequest {
                volume: checkpoint.volume,
                generation: checkpoint.generation,
                credentials: self.credentials,
                name: self.handle.name(),
                inode: self.handle.inode,
                offset: self.handle.cursor,
                length: self.after - self.handle.cursor,
            },
            authorized: self.authorized.as_ref(),
        }
    }
}

/// The caller provides one exclusive writable partition and owns the complete
/// reservation list for any externally pinned snapshots. This owner exposes
/// bounded file reads, writes, cursor operations and shallow namespace
/// edits. Rename rebinds live handles only after durable publication. Removal
/// requires that dependent handles have been closed or their owners retired.
pub struct WritableMount<'device, D, const PROCESSES: usize, const FILES: usize> {
    device: &'device mut D,
    geometry: Geometry,
    checkpoint: Checkpoint,
    lifecycle: Lifecycle,
    processes: [Option<Process<FILES>>; PROCESSES],
}

impl<'device, D: WritableBlockDevice, const PROCESSES: usize, const FILES: usize>
    WritableMount<'device, D, PROCESSES, FILES>
{
    /// Reuse the read-only mount validation to verify both checkpoint records,
    /// scan the selected full inventory and confirm its exact reopened identity.
    pub fn mount(
        device: &'device mut D,
        volume: [u8; 16],
        root: &mut [u8],
        scratch: inventory::Scratch<'_>,
        budget: u32,
    ) -> Result<Self, Error<D::Error>> {
        let geometry = device.geometry();
        let checkpoint = {
            let verified = MountedVolume::<_, 1, 1>::mount(device, volume, root, scratch, budget)
                .map_err(Error::Mount)?;
            verified.checkpoint()
        };
        Ok(Self::from_verified(device, geometry, checkpoint))
    }

    /// Bind admission to the same physical checkpoint pair already scanned
    /// under the caller's exclusive, fixed-geometry device ownership.
    pub fn mount_snapshot(
        device: &'device mut D,
        volume: [u8; 16],
        expected: Snapshot,
        root: &mut [u8],
        scratch: inventory::Scratch<'_>,
        budget: u32,
    ) -> Result<Self, Error<D::Error>> {
        let geometry = device.geometry();
        let checkpoint = MountedVolume::<_, 1, 1>::mount_snapshot(
            device, volume, expected, root, scratch, budget,
        )
        .map_err(Error::Mount)?
        .checkpoint();
        if device.geometry() != geometry {
            return Err(Error::Mount(MountError::SnapshotChanged));
        }
        Ok(Self::from_verified(device, geometry, checkpoint))
    }

    /// Perform the same read-only admission using the exclusive device's
    /// preallocated inventory arrays. No writable owner exists until the
    /// workspace is restored and the verified device geometry still matches.
    pub fn mount_with_workspace(
        device: &'device mut D,
        volume: [u8; 16],
        sectors: MountSectors<'_>,
        budget: u32,
    ) -> Result<Self, Error<D::Error>>
    where
        D: file_write::PlannerWorkspace,
    {
        Self::open_workspace(device, volume, None, sectors, budget)
    }

    /// Require the pre-scanned checkpoint pair inside the existing planner
    /// loan. Return every bank before granting or rejecting the owner.
    pub fn mount_workspace_snapshot(
        device: &'device mut D,
        volume: [u8; 16],
        expected: Snapshot,
        sectors: MountSectors<'_>,
        budget: u32,
    ) -> Result<Self, Error<D::Error>>
    where
        D: file_write::PlannerWorkspace,
    {
        Self::open_workspace(device, volume, Some(expected), sectors, budget)
    }

    fn open_workspace(
        device: &'device mut D,
        volume: [u8; 16],
        expected: Option<Snapshot>,
        sectors: MountSectors<'_>,
        budget: u32,
    ) -> Result<Self, Error<D::Error>>
    where
        D: file_write::PlannerWorkspace,
    {
        let geometry = device.geometry();
        let checkpoint = device
            .with_planner(|mut reader, planner| {
                if reader.geometry() != geometry {
                    return Err(MountError::SnapshotChanged);
                }
                let verified = MountedVolume::<_, 1, 1>::open_pair(
                    &mut reader,
                    volume,
                    expected,
                    sectors.root,
                    inventory::Scratch {
                        nodes: planner.nodes,
                        jobs: planner.jobs,
                        claims: planner.current_claims,
                        root: sectors.inventory_root,
                        leaf: sectors.inventory_leaf,
                        inode: sectors.inventory_inode,
                    },
                    budget,
                )?;
                Ok(verified.checkpoint())
            })
            .ok_or(Error::RecoveryRequired)?
            .map_err(Error::Mount)?;
        if device.geometry() != geometry {
            return Err(Error::Mount(MountError::SnapshotChanged));
        }
        Ok(Self::from_verified(device, geometry, checkpoint))
    }

    fn from_verified(device: &'device mut D, geometry: Geometry, checkpoint: Checkpoint) -> Self {
        Self {
            device,
            geometry,
            checkpoint,
            lifecycle: Lifecycle::Active,
            processes: [const { None }; PROCESSES],
        }
    }

    pub fn checkpoint(&self) -> Checkpoint {
        self.checkpoint
    }

    pub fn requires_recovery(&self) -> bool {
        self.lifecycle.requires_recovery()
    }

    pub fn ownership(&self) -> OwnershipSummary {
        OwnershipSummary {
            registered_processes: self.processes.iter().flatten().count(),
            open_descriptors: self
                .processes
                .iter()
                .flatten()
                .map(|process| process.handles.iter().flatten().count())
                .sum(),
        }
    }

    /// Finish only after all callers retire. Closing/removing remains valid
    /// while recovery is required. Finishing does no I/O, preserves the
    /// last verified checkpoint and recovery status, and is idempotent.
    /// The exclusive device borrow and transport reset remain separate.
    pub fn finish_release(&mut self) -> Result<ReleaseEvidence, ReleaseError> {
        let ownership = self.ownership();
        self.lifecycle.finish(self.checkpoint, ownership)
    }

    pub fn register(
        &mut self,
        id: NonZeroU64,
        credentials: Credentials,
    ) -> Result<(), Error<D::Error>> {
        self.check_healthy()?;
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
            handles: [None; FILES],
        });
        Ok(())
    }

    pub fn remove(&mut self, id: NonZeroU64) -> Result<(), Error<D::Error>> {
        let index = self.process_index(id)?;
        self.processes[index] = None;
        Ok(())
    }

    pub fn open(
        &mut self,
        id: NonZeroU64,
        name: &str,
        access: Access,
        scratch: LookupScratch<'_>,
    ) -> Result<usize, Error<D::Error>> {
        self.check_healthy()?;
        directory::validate_name(name).map_err(|_| Error::InvalidPath)?;
        if name.len() > MAX_NAME {
            return Err(Error::InvalidPath);
        }
        self.open_validated(id, name, access, scratch)
    }

    /// Open a canonical relative path, using the same cumulative traversal
    /// budgets and per-directory search checks as the read-only volume.
    /// The full path must fit the owner's existing 128-byte handle storage.
    /// Namespace edits remain shallow. Use write_streaming_path for a nested
    /// regular file, with fresh path authorization at every publication.
    pub fn open_path(
        &mut self,
        id: NonZeroU64,
        path: &str,
        access: Access,
        scratch: LookupScratch<'_>,
    ) -> Result<usize, Error<D::Error>> {
        self.check_healthy()?;
        if path.len() > MAX_NAME || volume_read::validate_path(path).is_none() {
            return Err(Error::InvalidPath);
        }
        self.open_validated(id, path, access, scratch)
    }

    fn open_validated(
        &mut self,
        id: NonZeroU64,
        name: &str,
        access: Access,
        scratch: LookupScratch<'_>,
    ) -> Result<usize, Error<D::Error>> {
        let index = self.process_index(id)?;
        let process = self.processes[index].as_ref().unwrap();
        let slot = process
            .handles
            .iter()
            .position(Option::is_none)
            .ok_or(Error::DescriptorLimit)?;
        let credentials = process.credentials;
        let mut reader = self.reader(scratch.root)?;
        let file = reader
            .open_path_access(name, credentials, access, scratch.path, scratch.limits)
            .map_err(|error| self.lookup_failure(error))?;
        let mut stored_name = [0; MAX_NAME];
        stored_name[..name.len()].copy_from_slice(name.as_bytes());
        self.processes[index].as_mut().unwrap().handles[slot] = Some(Handle {
            name: stored_name,
            name_len: name.len() as u8,
            inode: file.inode_id(),
            access,
            cursor: 0,
        });
        Ok(slot)
    }

    pub fn read(
        &mut self,
        id: NonZeroU64,
        descriptor: usize,
        output: &mut [u8],
        scratch: LookupScratch<'_>,
        read: ReadScratch<'_>,
    ) -> Result<usize, Error<D::Error>> {
        self.check_healthy()?;
        let (index, credentials, handle) = self.handle(id, descriptor)?;
        if !handle.access.permits_read() {
            return Err(Error::Access);
        }
        let mut reader = self.reader(scratch.root)?;
        let opened = reader.open_path_access(
            handle.name(),
            credentials,
            handle.access,
            scratch.path,
            scratch.limits,
        );
        let file = match opened {
            Ok(file) => file,
            Err(error) => return Err(self.lookup_failure(error)),
        };
        if file.inode_id() != handle.inode {
            return Err(Error::Stale);
        }
        let count = reader
            .read_open(
                &file,
                handle.cursor,
                output,
                read.inode,
                read.sector,
                read.limit,
            )
            .map_err(|error| self.lookup_failure(error))?;
        let after = handle
            .cursor
            .checked_add(count as u64)
            .ok_or(Error::Offset)?;
        self.set_cursor(index, descriptor, after);
        Ok(count)
    }

    pub fn write(
        &mut self,
        id: NonZeroU64,
        descriptor: usize,
        bytes: &[u8],
        scratch: file_write::Scratch<'_>,
        options: WriteOptions<'_>,
    ) -> Result<usize, Error<D::Error>> {
        let (index, credentials, handle, after) =
            self.write_target(id, descriptor, bytes.len(), &mut *scratch.root)?;
        let result = file_write::write_at(
            self.device,
            file_write::Request {
                volume: self.checkpoint.volume,
                generation: self.checkpoint.generation,
                credentials,
                name: handle.name(),
                inode: handle.inode,
                offset: handle.cursor,
                bytes,
            },
            options.pinned,
            scratch,
            options.inventory_budget,
            options.transfer,
        );
        match result {
            Ok(outcome) => self.complete_write(index, descriptor, bytes.len(), after, outcome),
            Err(error) => self.write_failure(error),
        }
    }

    /// Stream one immutable, kernel-owned input range through private sector
    /// scratch rather than reconstructing the entire file at once. The same
    /// descriptor access, complete checkpoint and cursor rules apply. The
    /// owner must recover after any uncertain staging or publication result.
    pub fn write_streaming(
        &mut self,
        id: NonZeroU64,
        descriptor: usize,
        bytes: &[u8],
        scratch: file_write::StreamScratch<'_>,
        options: WriteOptions<'_>,
    ) -> Result<usize, Error<D::Error>> {
        self.stream_write(id, descriptor, bytes, scratch, options, StreamPath::Shallow)
    }

    /// Stream a write to an existing file resolved through its stored
    /// canonical path. The same exclusive checkpoint owner is retained
    /// through path authorization, index replacement, and both FLUSHes.
    /// Replaces one global index page, preserving the logical order of all
    /// other pages, existing child descriptors and every directory leaf.
    pub fn write_streaming_path(
        &mut self,
        id: NonZeroU64,
        descriptor: usize,
        bytes: &[u8],
        lookup: LookupScratch<'_>,
        scratch: file_write::StreamScratch<'_>,
        options: WriteOptions<'_>,
    ) -> Result<usize, Error<D::Error>> {
        self.stream_write(
            id,
            descriptor,
            bytes,
            scratch,
            options,
            StreamPath::Canonical(lookup),
        )
    }

    /// Publish a fixed-length write to the file identified by this registered
    /// caller's stored canonical descriptor path. The immutable input is
    /// supplied by the trusted caller, and only touched logical sectors are
    /// replaced. Nonempty writes cannot extend the file; unchanged data
    /// remains immutable in the retained trees. A successful publication
    /// advances only the issuing descriptor's cursor.
    pub fn write_streaming_range_path(
        &mut self,
        id: NonZeroU64,
        descriptor: usize,
        bytes: &[u8],
        lookup: LookupScratch<'_>,
        scratch: file_write::StreamScratch<'_>,
        options: WriteOptions<'_>,
    ) -> Result<usize, Error<D::Error>> {
        self.stream_write(
            id,
            descriptor,
            bytes,
            scratch,
            options,
            StreamPath::FixedRange(lookup),
        )
    }

    /// The same fixed-length canonical descriptor write, lending inventory
    /// storage from its exclusive device for preflight only. A missing loan
    /// indicates an owner invariant failure before any staging begins.
    pub fn write_streaming_range_path_with_workspace(
        &mut self,
        id: NonZeroU64,
        descriptor: usize,
        bytes: &[u8],
        lookup: LookupScratch<'_>,
        sectors: file_write::StreamSectors<'_>,
        options: WriteOptions<'_>,
    ) -> Result<usize, Error<D::Error>>
    where
        D: file_write::PlannerWorkspace,
    {
        let authorization = self.authorize_stream(
            id,
            descriptor,
            bytes.len(),
            &mut *sectors.root,
            StreamPath::FixedRange(lookup),
        )?;
        let mut source = SliceSource(bytes);
        let Some(result) = file_write::write_at_streaming_range_with_workspace(
            self.device,
            authorization.target(self.checkpoint),
            &mut source,
            options.pinned,
            sectors,
            options.inventory_budget,
            options.transfer,
        ) else {
            self.lifecycle = Lifecycle::RecoveryRequired;
            return Err(Error::RecoveryRequired);
        };
        self.complete_stream(authorization, descriptor, bytes.len(), result)
    }

    fn stream_write(
        &mut self,
        id: NonZeroU64,
        descriptor: usize,
        bytes: &[u8],
        scratch: file_write::StreamScratch<'_>,
        options: WriteOptions<'_>,
        path: StreamPath<'_>,
    ) -> Result<usize, Error<D::Error>> {
        let fixed_range = matches!(&path, StreamPath::FixedRange(_));
        let authorization =
            self.authorize_stream(id, descriptor, bytes.len(), &mut *scratch.root, path)?;
        let mut source = SliceSource(bytes);
        let publish = if fixed_range {
            file_write::write_at_streaming_range_target
        } else {
            file_write::write_at_streaming_target
        };
        let result = publish(
            self.device,
            authorization.target(self.checkpoint),
            &mut source,
            options.pinned,
            scratch,
            options.inventory_budget,
            options.transfer,
        );
        self.complete_stream(authorization, descriptor, bytes.len(), result)
    }

    fn authorize_stream(
        &mut self,
        id: NonZeroU64,
        descriptor: usize,
        count: usize,
        root: &mut [u8],
        path: StreamPath<'_>,
    ) -> Result<StreamAuthorization, Error<D::Error>> {
        let (index, credentials, handle, after) = self.write_target(id, descriptor, count, root)?;
        let fixed_range = matches!(&path, StreamPath::FixedRange(_));
        let lookup = match path {
            StreamPath::Shallow => None,
            StreamPath::Canonical(lookup) | StreamPath::FixedRange(lookup) => Some(lookup),
        };
        let authorized = if let Some(lookup) = lookup {
            let mut reader = self.reader(lookup.root)?;
            let file = reader
                .open_path_access(
                    handle.name(),
                    credentials,
                    Access::WriteOnly,
                    lookup.path,
                    lookup.limits,
                )
                .map_err(|error| self.lookup_failure(error))?;
            if file.inode_id() != handle.inode {
                self.lifecycle = Lifecycle::RecoveryRequired;
                return Err(Error::Stale);
            }
            Some(file)
        } else {
            None
        };
        let expected_length = if fixed_range {
            Some(authorized.as_ref().ok_or(Error::Stale)?.len_bytes())
        } else {
            None
        };
        Ok(StreamAuthorization {
            index,
            credentials,
            handle,
            after,
            authorized,
            expected_length,
        })
    }

    fn complete_stream(
        &mut self,
        authorization: StreamAuthorization,
        descriptor: usize,
        count: usize,
        result: Result<Outcome, file_write::StreamError<D::Error, Infallible>>,
    ) -> Result<usize, Error<D::Error>> {
        match result {
            Ok(outcome) => {
                let length = match &outcome {
                    Outcome::Unchanged { length } | Outcome::Committed { length, .. } => *length,
                };
                if authorization
                    .expected_length
                    .is_some_and(|expected| length != expected)
                {
                    self.lifecycle = Lifecycle::RecoveryRequired;
                    return Err(Error::RecoveryRequired);
                }
                self.complete_write(
                    authorization.index,
                    descriptor,
                    count,
                    authorization.after,
                    outcome,
                )
            }
            Err(file_write::StreamError::File(error)) => {
                // These preflight errors may indicate an exhausted or stale
                // transport even though no new sector has been submitted.
                if matches!(error, file_write::Error::Layout) {
                    self.lifecycle = Lifecycle::RecoveryRequired;
                }
                self.write_failure(error)
            }
            Err(error) => {
                // A source or old-data read failure can follow earlier staged
                // writes. Preserve the exact stream evidence and fail closed.
                self.lifecycle = Lifecycle::RecoveryRequired;
                Err(Error::StreamWrite(error))
            }
        }
    }

    fn write_target(
        &mut self,
        id: NonZeroU64,
        descriptor: usize,
        count: usize,
        root: &mut [u8],
    ) -> Result<(usize, Credentials, Handle, u64), Error<D::Error>> {
        self.check_healthy()?;
        let (index, credentials, handle) = self.handle(id, descriptor)?;
        if !handle.access.permits_write() {
            return Err(Error::Access);
        }
        let after = handle
            .cursor
            .checked_add(u64::try_from(count).map_err(|_| Error::Offset)?)
            .ok_or(Error::Offset)?;
        if root.len() < self.geometry.block_bytes() as usize {
            return Err(Error::Write(file_write::Error::Scratch));
        }
        // The range publishers check volume and generation. Bind those to
        // the complete admitted checkpoint before any mutation.
        {
            let _verified = self.reader(root)?;
        }
        Ok((index, credentials, handle, after))
    }

    fn complete_write(
        &mut self,
        index: usize,
        descriptor: usize,
        requested: usize,
        after: u64,
        outcome: Outcome,
    ) -> Result<usize, Error<D::Error>> {
        match outcome {
            Outcome::Unchanged { .. } if requested == 0 => Ok(0),
            Outcome::Committed {
                commit,
                bytes: count,
                ..
            } if count == requested
                && commit.checkpoint.volume == self.checkpoint.volume
                && self.checkpoint.generation.get().checked_add(1)
                    == Some(commit.checkpoint.generation.get()) =>
            {
                self.checkpoint = commit.checkpoint;
                self.set_cursor(index, descriptor, after);
                Ok(count)
            }
            _ => {
                self.lifecycle = Lifecycle::RecoveryRequired;
                Err(Error::RecoveryRequired)
            }
        }
    }

    fn write_failure(
        &mut self,
        error: file_write::Error<D::Error>,
    ) -> Result<usize, Error<D::Error>> {
        if matches!(
            error,
            file_write::Error::Stale
                | file_write::Error::Read { .. }
                | file_write::Error::ShortRead { .. }
                | file_write::Error::OldPayload(
                    crate::file::Error::Device(_)
                        | crate::file::Error::TransferLength { .. }
                        | crate::file::Error::GeometryChanged
                )
                | file_write::Error::Geometry
                | file_write::Error::Recovery(_)
                | file_write::Error::AlternateUnverified
                | file_write::Error::RootChecksum
                | file_write::Error::Inventory(_)
                | file_write::Error::Stage(_)
                | file_write::Error::UncertainStagedIdentity
                | file_write::Error::UncertainGeometry
                | file_write::Error::UncertainIndexWrite { .. }
                | file_write::Error::UncertainIndexTransfer { .. }
                | file_write::Error::Publish(_)
        ) {
            self.lifecycle = Lifecycle::RecoveryRequired;
        }
        Err(Error::Write(error))
    }
    /// Rename the file identity already held by this registered descriptor.
    /// The descriptor's data access remains unchanged. Parent-directory
    /// mutation permission, not the regular file's write bit, authorizes rename.
    pub fn rename_open(
        &mut self,
        id: NonZeroU64,
        descriptor: usize,
        new_name: &str,
        pinned: &[Extent],
        scratch: namespace_edit::Scratch<'_>,
        inventory_budget: u32,
    ) -> Result<namespace_edit::Outcome, Error<D::Error>> {
        self.check_healthy()?;
        let (_, _, handle) = self.handle(id, descriptor)?;
        self.edit_namespace(
            id,
            NamespaceRequest {
                name: handle.name(),
                inode: handle.inode,
                change: Change::Rename(new_name),
            },
            pinned,
            scratch,
            inventory_budget,
        )
    }

    /// Create an empty regular file or child directory using the trusted
    /// next-generation identity policy. The registered process supplies
    /// credentials through this mount, and any imported/live ID collision
    /// is a refusal before mutation. The resulting entry may be reopened by
    /// name after durable publication.
    pub fn create_name(
        &mut self,
        id: NonZeroU64,
        name: &str,
        creation: Creation,
        pinned: &[Extent],
        scratch: namespace_edit::Scratch<'_>,
        inventory_budget: u32,
    ) -> Result<namespace_edit::Outcome, Error<D::Error>> {
        self.mutate_namespace(
            id,
            name,
            GuardedTarget::Create(creation),
            pinned,
            scratch,
            inventory_budget,
        )
    }

    /// Create an empty regular file in an existing child directory. Search
    /// and write permission come from the canonical parent path and the
    /// registered process. The parent must be empty or have one leaf block.
    /// Ancestor directory leaves remain unchanged; the parent descriptor is
    /// relocated under the stable inode ID in the one-page global index.
    pub fn create_file_in(
        &mut self,
        id: NonZeroU64,
        request: NestedCreation<'_>,
        pinned: &[Extent],
        lookup: LookupScratch<'_>,
        scratch: namespace_edit::Scratch<'_>,
        inventory_budget: u32,
    ) -> Result<namespace_edit::Outcome, Error<D::Error>> {
        self.edit_child_in(
            id,
            NestedMountEdit {
                parent: request.parent,
                name: request.name,
                change: namespace_edit::nested::NestedChange::Create { mode: request.mode },
            },
            pinned,
            lookup,
            scratch,
            inventory_budget,
        )
    }

    /// Create a new empty directory below an existing canonical child parent.
    /// The new zero-leaf child descriptor binds its trusted inode, credentials
    /// and stable parent identity through the same COW publication.
    pub fn create_dir_in(
        &mut self,
        id: NonZeroU64,
        request: NestedCreation<'_>,
        pinned: &[Extent],
        lookup: LookupScratch<'_>,
        scratch: namespace_edit::Scratch<'_>,
        inventory_budget: u32,
    ) -> Result<namespace_edit::Outcome, Error<D::Error>> {
        self.edit_child_in(
            id,
            NestedMountEdit {
                parent: request.parent,
                name: request.name,
                change: namespace_edit::nested::NestedChange::Mkdir { mode: request.mode },
            },
            pinned,
            lookup,
            scratch,
            inventory_budget,
        )
    }

    /// Unlink a regular file under an existing child parent. Parent search
    /// and write permission authorize removal without data access. Every
    /// dependent live descriptor must be retired before publication.
    pub fn remove_file_in(
        &mut self,
        id: NonZeroU64,
        request: NestedRemoval<'_>,
        pinned: &[Extent],
        lookup: LookupScratch<'_>,
        scratch: namespace_edit::Scratch<'_>,
        inventory_budget: u32,
    ) -> Result<namespace_edit::Outcome, Error<D::Error>> {
        self.edit_child_in(
            id,
            NestedMountEdit {
                parent: request.parent,
                name: request.name,
                change: namespace_edit::nested::NestedChange::Unlink,
            },
            pinned,
            lookup,
            scratch,
            inventory_budget,
        )
    }

    /// Remove an existing empty child directory from its canonical parent.
    /// A live descriptor inside the child or nonempty contents refuse before
    /// mutation. The stable parent identity and both retained trees persist.
    pub fn remove_dir_in(
        &mut self,
        id: NonZeroU64,
        request: NestedRemoval<'_>,
        pinned: &[Extent],
        lookup: LookupScratch<'_>,
        scratch: namespace_edit::Scratch<'_>,
        inventory_budget: u32,
    ) -> Result<namespace_edit::Outcome, Error<D::Error>> {
        self.edit_child_in(
            id,
            NestedMountEdit {
                parent: request.parent,
                name: request.name,
                change: namespace_edit::nested::NestedChange::Rmdir,
            },
            pinned,
            lookup,
            scratch,
            inventory_budget,
        )
    }

    /// Rename an existing nested regular file within its current parent.
    /// The source is the stored descriptor identity, not a caller pathname.
    /// The registered parent search/write authority decides the operation;
    /// a read-only file descriptor is sufficient and retains its access.
    pub fn rename_file_in(
        &mut self,
        id: NonZeroU64,
        request: NestedRename<'_>,
        pinned: &[Extent],
        lookup: LookupScratch<'_>,
        scratch: namespace_edit::Scratch<'_>,
        inventory_budget: u32,
    ) -> Result<namespace_edit::Outcome, Error<D::Error>> {
        self.check_healthy()?;
        let (_, _, handle) = self.handle(id, request.descriptor)?;
        let (parent, name) = handle.name().rsplit_once('/').ok_or(Error::InvalidPath)?;
        self.edit_child_in(
            id,
            NestedMountEdit {
                parent,
                name,
                change: namespace_edit::nested::NestedChange::Rename {
                    inode: handle.inode,
                    destination: request.name,
                },
            },
            pinned,
            lookup,
            scratch,
            inventory_budget,
        )
    }

    /// Bind a descriptor-based same-parent rename to an explicit path scope.
    /// Checking the stored parent cannot access the device or change a handle.
    /// The same exclusive owner then executes the existing exact rename.
    pub fn rename_file_within(
        &mut self,
        id: NonZeroU64,
        request: NestedRenameWithin<'_>,
        pinned: &[Extent],
        lookup: LookupScratch<'_>,
        scratch: namespace_edit::Scratch<'_>,
        inventory_budget: u32,
    ) -> Result<namespace_edit::Outcome, Error<D::Error>> {
        self.check_healthy()?;
        let (_, _, handle) = self.handle(id, request.descriptor)?;
        let (parent, _) = handle.name().rsplit_once('/').ok_or(Error::InvalidPath)?;
        if parent != request.parent {
            return Err(Error::InvalidPath);
        }
        self.rename_file_in(
            id,
            NestedRename {
                descriptor: request.descriptor,
                name: request.name,
            },
            pinned,
            lookup,
            scratch,
            inventory_budget,
        )
    }

    /// Relocate one regular file between distinct nested sibling directories.
    /// Each lookup uses the given per-path limits. Both parents must grant
    /// search and modification. Each parent must be empty or have one leaf.
    /// If their index records occupy distinct pages, both pages are replaced
    /// in the same generation. The descriptor selects the source without
    /// granting directory access. Existing names are never replaced.
    /// The caller retains exclusive volume access and supplies sorted pins.
    pub fn move_file_between(
        &mut self,
        id: NonZeroU64,
        request: NestedMove<'_>,
        pinned: &[Extent],
        lookup: LookupScratch<'_>,
        scratch: namespace_edit::Scratch<'_>,
        inventory_budget: u32,
    ) -> Result<namespace_edit::Outcome, Error<D::Error>> {
        use namespace_edit::nested::sibling;

        self.check_healthy()?;
        let (_, credentials, source) = self.handle(id, request.descriptor)?;
        let (parent, old_name) = source.name().rsplit_once('/').ok_or(Error::InvalidPath)?;
        let target = request.destination_parent;
        if parent != request.source_parent
            || parent == target
            || parent.rsplit_once('/').map(|(base, _)| base)
                != target.rsplit_once('/').map(|(base, _)| base)
            || volume_read::validate_path(target)
                .is_none_or(|depth| depth >= volume_read::MAX_PATH_DEPTH)
            || directory::validate_name(request.name).is_err()
            || target.len() + 1 + request.name.len() > MAX_NAME
        {
            return Err(Error::InvalidPath);
        }
        // Build the exact in-memory destination once. Rebinding after the
        // second durable barrier cannot allocate, parse, or fail.
        let mut replacement = [0; MAX_NAME];
        let split = target.len();
        let length = split + 1 + request.name.len();
        replacement[..split].copy_from_slice(target.as_bytes());
        replacement[split] = b'/';
        replacement[split + 1..length].copy_from_slice(request.name.as_bytes());
        let full_name = &replacement[..length];

        let (source_grant, destination_grant) = {
            let mut reader = self.reader(lookup.root)?;
            let mut grant = |path| {
                reader.open_parent_for_edit(
                    path,
                    credentials,
                    PathScratch {
                        extents: lookup.path.extents,
                        index: lookup.path.index,
                        sector: lookup.path.sector,
                        inode: lookup.path.inode,
                    },
                    Limits {
                        directory_blocks: lookup.limits.directory_blocks,
                        index_blocks: lookup.limits.index_blocks,
                        data_transfer: lookup.limits.data_transfer,
                    },
                )
            };
            grant(parent).and_then(|left| grant(target).map(|right| (left, right)))
        }
        .map_err(|error| self.lookup_failure(error))?;
        let processes = &self.processes;
        let guard = || {
            for handle in processes
                .iter()
                .flatten()
                .flat_map(|process| process.handles.iter().flatten())
            {
                if (handle.inode == source.inode) != (handle.name() == source.name())
                    || handle.name().as_bytes() == full_name
                {
                    return Err(namespace_edit::Error::Stale);
                }
            }
            Ok(())
        };
        // Both grants are owned. The now idle lookup buffers can hold
        // the destination leaf and a second replacement index page.
        let result = sibling::relocate(
            self.device,
            sibling::Request {
                checkpoint: self.checkpoint,
                credentials,
                source: &source_grant,
                destination: &destination_grant,
                inode: source.inode,
                old_name,
                new_name: request.name,
            },
            pinned,
            scratch,
            [lookup.path.sector, lookup.path.inode],
            inventory_budget,
            guard,
        );
        match result {
            Ok(namespace_edit::Outcome::Committed(commit))
                if commit.checkpoint.volume == self.checkpoint.volume
                    && self.checkpoint.generation.get().checked_add(1)
                        == Some(commit.checkpoint.generation.get()) =>
            {
                for handle in self
                    .processes
                    .iter_mut()
                    .flatten()
                    .flat_map(|process| process.handles.iter_mut().flatten())
                    .filter(|handle| handle.inode == source.inode)
                {
                    handle.name = replacement;
                    handle.name_len = length as u8;
                }
                self.checkpoint = commit.checkpoint;
                Ok(namespace_edit::Outcome::Committed(commit))
            }
            Ok(_) => {
                self.lifecycle = Lifecycle::RecoveryRequired;
                Err(Error::RecoveryRequired)
            }
            Err(error) => self.namespace_failure(error),
        }
    }

    fn edit_child_in(
        &mut self,
        id: NonZeroU64,
        request: NestedMountEdit<'_>,
        pinned: &[Extent],
        lookup: LookupScratch<'_>,
        scratch: namespace_edit::Scratch<'_>,
        inventory_budget: u32,
    ) -> Result<namespace_edit::Outcome, Error<D::Error>> {
        self.check_healthy()?;
        let depth = volume_read::validate_path(request.parent).ok_or(Error::InvalidPath)?;
        let destination = match request.change {
            namespace_edit::nested::NestedChange::Rename { destination, .. } => Some(destination),
            _ => None,
        };
        let valid_name = |name: &str| {
            directory::validate_name(name).is_ok()
                && request
                    .parent
                    .len()
                    .checked_add(1)
                    .and_then(|length| length.checked_add(name.len()))
                    .is_some_and(|length| length <= MAX_NAME)
        };
        if depth >= volume_read::MAX_PATH_DEPTH
            || !valid_name(request.name)
            || destination.is_some_and(|name| !valid_name(name))
        {
            return Err(Error::InvalidPath);
        }
        match request.change {
            namespace_edit::nested::NestedChange::Create { mode } => {
                crate::inode::validate_mode(mode)
                    .map_err(|error| Error::Namespace(namespace_edit::Error::Inode(error)))?
            }
            namespace_edit::nested::NestedChange::Mkdir { mode } => {
                crate::volume::validate_mode(mode)
                    .map_err(|error| Error::Namespace(namespace_edit::Error::Child(error)))?
            }
            _ => {}
        }
        let process = self.process_index(id)?;
        let credentials = self.processes[process].as_ref().unwrap().credentials;
        let parent = {
            let mut reader = self.reader(lookup.root)?;
            reader
                .open_parent_for_edit(request.parent, credentials, lookup.path, lookup.limits)
                .map_err(|error| self.lookup_failure(error))?
        };
        let processes = &self.processes;
        let guard = |inode| {
            for handle in processes
                .iter()
                .flatten()
                .flat_map(|process| process.handles.iter().flatten())
            {
                let same_inode = handle.inode == inode;
                let tail = handle
                    .name()
                    .strip_prefix(request.parent)
                    .and_then(|suffix| suffix.strip_prefix('/'));
                let same_path = tail == Some(request.name);
                let descendant = tail
                    .and_then(|tail| tail.strip_prefix(request.name))
                    .and_then(|tail| tail.strip_prefix('/'))
                    .is_some();
                if matches!(
                    request.change,
                    namespace_edit::nested::NestedChange::Create { .. }
                        | namespace_edit::nested::NestedChange::Mkdir { .. }
                ) {
                    if same_inode {
                        return Err(namespace_edit::Error::InodeInUse(inode));
                    }
                    if same_path
                        || descendant
                            && matches!(
                                request.change,
                                namespace_edit::nested::NestedChange::Mkdir { .. }
                            )
                    {
                        return Err(namespace_edit::Error::Stale);
                    }
                } else {
                    if same_inode != same_path
                        || destination
                            .is_some_and(|name| name != request.name && tail == Some(name))
                    {
                        return Err(namespace_edit::Error::Stale);
                    }
                    if same_inode
                        && matches!(
                            request.change,
                            namespace_edit::nested::NestedChange::Unlink
                                | namespace_edit::nested::NestedChange::Rmdir
                        )
                        || descendant
                            && matches!(request.change, namespace_edit::nested::NestedChange::Rmdir)
                    {
                        return Err(namespace_edit::Error::Busy);
                    }
                }
            }
            Ok(())
        };
        let result = namespace_edit::nested::edit_child(
            self.device,
            namespace_edit::nested::NestedEdit {
                checkpoint: self.checkpoint,
                credentials,
                parent: &parent,
                name: request.name,
                change: request.change,
            },
            pinned,
            scratch,
            inventory_budget,
            guard,
        );
        match result {
            Ok(namespace_edit::Outcome::Unchanged) if destination == Some(request.name) => {
                Ok(namespace_edit::Outcome::Unchanged)
            }
            Ok(namespace_edit::Outcome::Committed(commit))
                if commit.checkpoint.volume == self.checkpoint.volume
                    && self.checkpoint.generation.get().checked_add(1)
                        == Some(commit.checkpoint.generation.get()) =>
            {
                if let namespace_edit::nested::NestedChange::Rename { inode, destination } =
                    request.change
                {
                    // The guard verified every matching source path and the
                    // destination fits the fixed handle. No update can fail.
                    for handle in self
                        .processes
                        .iter_mut()
                        .flatten()
                        .flat_map(|process| process.handles.iter_mut().flatten())
                        .filter(|handle| handle.inode == inode)
                    {
                        let parent_len = request.parent.len();
                        let length = parent_len + 1 + destination.len();
                        handle.name.fill(0);
                        handle.name[..parent_len].copy_from_slice(request.parent.as_bytes());
                        handle.name[parent_len] = b'/';
                        handle.name[parent_len + 1..length].copy_from_slice(destination.as_bytes());
                        handle.name_len = length as u8;
                    }
                }
                self.checkpoint = commit.checkpoint;
                Ok(namespace_edit::Outcome::Committed(commit))
            }
            Ok(_) => {
                self.lifecycle = Lifecycle::RecoveryRequired;
                Err(Error::RecoveryRequired)
            }
            Err(error) => self.namespace_failure(error),
        }
    }

    /// Remove a shallow regular file or an empty directory by name. The
    /// authorized current namespace resolves the target inode internally.
    /// Opening or reading the file is not necessary. A live dependent handle
    /// prevents removal until it is closed or its owner is retired.
    pub fn remove_name(
        &mut self,
        id: NonZeroU64,
        name: &str,
        removal: Removal,
        pinned: &[Extent],
        scratch: namespace_edit::Scratch<'_>,
        inventory_budget: u32,
    ) -> Result<namespace_edit::Outcome, Error<D::Error>> {
        self.mutate_namespace(
            id,
            name,
            GuardedTarget::Remove(removal),
            pinned,
            scratch,
            inventory_budget,
        )
    }

    /// Apply one authorized shallow namespace change through the existing
    /// two-barrier publisher. Root directory permission and target identity
    /// must succeed before the mount inspects other processes' live handles.
    /// The caller owns the ID allocation policy and any external extent pins.
    pub fn edit_namespace(
        &mut self,
        id: NonZeroU64,
        request: NamespaceRequest<'_>,
        pinned: &[Extent],
        scratch: namespace_edit::Scratch<'_>,
        inventory_budget: u32,
    ) -> Result<namespace_edit::Outcome, Error<D::Error>> {
        self.mutate_namespace(
            id,
            request.name,
            GuardedTarget::Exact {
                inode: request.inode,
                change: request.change,
            },
            pinned,
            scratch,
            inventory_budget,
        )
    }

    fn mutate_namespace(
        &mut self,
        id: NonZeroU64,
        name: &str,
        target: GuardedTarget<'_>,
        pinned: &[Extent],
        scratch: namespace_edit::Scratch<'_>,
        inventory_budget: u32,
    ) -> Result<namespace_edit::Outcome, Error<D::Error>> {
        self.check_healthy()?;
        let change = target.change();
        let process = self.process_index(id)?;
        let credentials = self.processes[process].as_ref().unwrap().credentials;
        let destination = match change {
            Change::Rename(name) => Some(name),
            _ => None,
        };
        if directory::validate_name(name).is_err()
            || name.len() > MAX_NAME
            || destination.is_some_and(|name| {
                directory::validate_name(name).is_err() || name.len() > MAX_NAME
            })
        {
            return Err(Error::InvalidPath);
        }
        let processes = &self.processes;
        let guard = |inode| {
            let creating = matches!(change, Change::Create { .. } | Change::Mkdir { .. });
            let removing = matches!(change, Change::Unlink | Change::Rmdir);
            for handle in processes
                .iter()
                .flatten()
                .flat_map(|process| process.handles.iter().flatten())
            {
                if creating && handle.inode == inode {
                    return Err(namespace_edit::Error::InodeInUse(inode));
                }
                let same_inode = handle.inode == inode;
                let same_name = handle.name() == name;
                if same_inode != same_name
                    || destination.is_some_and(|destination| {
                        destination != name && handle.name() == destination
                    })
                {
                    return Err(namespace_edit::Error::Stale);
                }
                if removing && same_inode {
                    return Err(namespace_edit::Error::Busy);
                }
            }
            Ok(())
        };
        let result = namespace_edit::apply_guarded(
            self.device,
            GuardedRequest {
                volume: self.checkpoint.volume,
                generation: self.checkpoint.generation,
                credentials,
                name,
                target,
            },
            pinned,
            scratch,
            inventory_budget,
            Some(self.checkpoint),
            guard,
        );
        match result {
            Ok(namespace_edit::Outcome::Unchanged) if destination == Some(name) => {
                Ok(namespace_edit::Outcome::Unchanged)
            }
            Ok(namespace_edit::Outcome::Committed(commit))
                if commit.checkpoint.volume == self.checkpoint.volume
                    && self.checkpoint.generation.get().checked_add(1)
                        == Some(commit.checkpoint.generation.get()) =>
            {
                // All dependent handles and the destination length were
                // validated before staging. The in-memory rebind is infallible.
                if let (Some(name), GuardedTarget::Exact { inode, .. }) = (destination, target) {
                    for handle in self
                        .processes
                        .iter_mut()
                        .flatten()
                        .flat_map(|process| process.handles.iter_mut().flatten())
                        .filter(|handle| handle.inode == inode)
                    {
                        handle.name.fill(0);
                        handle.name[..name.len()].copy_from_slice(name.as_bytes());
                        handle.name_len = name.len() as u8;
                    }
                }
                self.checkpoint = commit.checkpoint;
                Ok(namespace_edit::Outcome::Committed(commit))
            }
            Ok(_) => {
                self.lifecycle = Lifecycle::RecoveryRequired;
                Err(Error::RecoveryRequired)
            }
            Err(error) => self.namespace_failure(error),
        }
    }

    fn namespace_failure(
        &mut self,
        error: namespace_edit::Error<D::Error>,
    ) -> Result<namespace_edit::Outcome, Error<D::Error>> {
        // Routine refusal is retryable. A stale or inconclusive snapshot,
        // transport failure or uncertain mutation requires reopening.
        if matches!(
            error,
            namespace_edit::Error::Stale
                | namespace_edit::Error::Layout
                | namespace_edit::Error::Geometry
                | namespace_edit::Error::Recovery(_)
                | namespace_edit::Error::AlternateUnverified
                | namespace_edit::Error::RootChecksum
                | namespace_edit::Error::Inventory(_)
                | namespace_edit::Error::Read { .. }
                | namespace_edit::Error::ShortRead { .. }
                | namespace_edit::Error::UncertainWrite { .. }
                | namespace_edit::Error::UncertainShortWrite { .. }
                | namespace_edit::Error::Publish(_)
        ) {
            self.lifecycle = Lifecycle::RecoveryRequired;
        }
        Err(Error::Namespace(error))
    }

    pub fn seek(
        &mut self,
        id: NonZeroU64,
        descriptor: usize,
        position: Seek,
        scratch: LookupScratch<'_>,
    ) -> Result<u64, Error<D::Error>> {
        self.check_healthy()?;
        let (index, credentials, handle) = self.handle(id, descriptor)?;
        let after = match position {
            Seek::Absolute(offset) => Some(offset),
            Seek::Current(delta) => handle.cursor.checked_add_signed(delta),
            Seek::End(delta) => {
                let mut reader = self.reader(scratch.root)?;
                let file = reader
                    .open_path_access(
                        handle.name(),
                        credentials,
                        handle.access,
                        scratch.path,
                        scratch.limits,
                    )
                    .map_err(|error| self.lookup_failure(error))?;
                if file.inode_id() != handle.inode {
                    return Err(Error::Stale);
                }
                file.len_bytes().checked_add_signed(delta)
            }
        }
        .ok_or(Error::Offset)?;
        self.set_cursor(index, descriptor, after);
        Ok(after)
    }

    pub fn close(&mut self, id: NonZeroU64, descriptor: usize) -> Result<(), Error<D::Error>> {
        let (index, _, _) = self.handle(id, descriptor)?;
        self.processes[index].as_mut().unwrap().handles[descriptor] = None;
        Ok(())
    }

    /// Metadata and data lookup failures can occur after the full checkpoint
    /// preflight succeeded. Preserve the exact failure and stop this owner's
    /// I/O until recovery; ordinary path, authorization and scratch errors
    /// remain retryable.
    fn lookup_failure(&mut self, error: volume_read::Error<D::Error>) -> Error<D::Error> {
        if matches!(
            error,
            volume_read::Error::Read { .. }
                | volume_read::Error::TransferLength { .. }
                | volume_read::Error::GeometryChanged
                | volume_read::Error::Directory(
                    crate::directory_read::Error::Read { .. }
                        | crate::directory_read::Error::TransferLength { .. }
                        | crate::directory_read::Error::GeometryChanged
                )
                | volume_read::Error::File(
                    crate::file::Error::Device(_)
                        | crate::file::Error::TransferLength { .. }
                        | crate::file::Error::GeometryChanged
                )
        ) {
            self.lifecycle = Lifecycle::RecoveryRequired;
        }
        Error::Lookup(error)
    }

    fn check_healthy(&mut self) -> Result<(), Error<D::Error>> {
        self.check_not_released()?;
        if self.lifecycle.requires_recovery() || self.device.geometry() != self.geometry {
            self.lifecycle = Lifecycle::RecoveryRequired;
            return Err(Error::RecoveryRequired);
        }
        Ok(())
    }

    fn reader<'owner, 'root>(
        &'owner mut self,
        root: &'root mut [u8],
    ) -> Result<Reader<'owner, 'root, D>, Error<D::Error>> {
        let reader = match Reader::open(self.device, self.checkpoint.volume, root) {
            Ok(reader) => reader,
            Err(error) => {
                self.lifecycle = Lifecycle::RecoveryRequired;
                return Err(Error::Lookup(error));
            }
        };
        if reader.checkpoint() != self.checkpoint {
            self.lifecycle = Lifecycle::RecoveryRequired;
            return Err(Error::Stale);
        }
        Ok(reader)
    }

    fn check_not_released(&self) -> Result<(), Error<D::Error>> {
        if self.lifecycle.is_released() {
            Err(Error::Released)
        } else {
            Ok(())
        }
    }

    fn process_index(&self, id: NonZeroU64) -> Result<usize, Error<D::Error>> {
        self.check_not_released()?;
        self.processes
            .iter()
            .position(|entry| entry.as_ref().is_some_and(|process| process.id == id))
            .ok_or(Error::UnknownProcess)
    }

    fn handle(
        &self,
        id: NonZeroU64,
        descriptor: usize,
    ) -> Result<(usize, Credentials, Handle), Error<D::Error>> {
        let index = self.process_index(id)?;
        let process = self.processes[index].as_ref().unwrap();
        let handle = process
            .handles
            .get(descriptor)
            .copied()
            .flatten()
            .ok_or(Error::InvalidDescriptor)?;
        Ok((index, process.credentials, handle))
    }

    fn set_cursor(&mut self, index: usize, descriptor: usize, offset: u64) {
        self.processes[index].as_mut().unwrap().handles[descriptor]
            .as_mut()
            .unwrap()
            .cursor = offset;
    }
}

#[cfg(test)]
mod tests;
