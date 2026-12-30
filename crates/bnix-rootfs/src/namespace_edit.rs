//! Copy-on-write root namespace edits with bounded metadata relocation.

use bnix_gpt::{Geometry, block::BlockDevice};
use core::num::NonZeroU64;

use crate::{
    Checkpoint, RecoveryError,
    commit::{self, Committed, WritableBlockDevice},
    directory::{self, Directory, Entry, Kind},
    file::Credentials,
    inode,
    inode_index::{self, Index},
    inventory::{self, DirectoryJob, Node},
    recover, root_checksum,
    space::{self, Extent},
    volume::{self, Root, RootDirectory, child},
};

pub(crate) mod nested;
mod root_file;
mod root_rename;

#[derive(Clone, Copy)]
pub enum Change<'a> {
    Rename(&'a str),
    Unlink,
    Create { mode: u16 },
    Mkdir { mode: u16 },
    Rmdir,
}

pub struct Request<'a> {
    pub volume: [u8; 16],
    pub generation: NonZeroU64,
    pub credentials: Credentials,
    pub name: &'a str,
    /// Existing identity for rename/unlink/rmdir, globally fresh caller-owned identity for create/mkdir.
    /// Creation independently rejects identities reachable in either checkpoint.
    pub inode: NonZeroU64,
    pub change: Change<'a>,
}

/// A path-owned removal selects its target identity from the authorized
/// namespace. No caller-supplied inode or file-data access is required.
#[derive(Clone, Copy)]
pub enum Removal {
    Unlink,
    Rmdir,
}

/// Creation with a fresh identity selected by the trusted writable owner.
#[derive(Clone, Copy)]
pub enum Creation {
    File { mode: u16 },
    Directory { mode: u16 },
}

#[derive(Clone, Copy)]
pub(crate) enum GuardedTarget<'a> {
    Exact {
        inode: NonZeroU64,
        change: Change<'a>,
    },
    Remove(Removal),
    Create(Creation),
}

impl<'a> GuardedTarget<'a> {
    pub(crate) fn change(self) -> Change<'a> {
        match self {
            Self::Exact { change, .. } => change,
            Self::Remove(Removal::Unlink) => Change::Unlink,
            Self::Remove(Removal::Rmdir) => Change::Rmdir,
            Self::Create(Creation::File { mode }) => Change::Create { mode },
            Self::Create(Creation::Directory { mode }) => Change::Mkdir { mode },
        }
    }

    fn expected_inode(self) -> Option<NonZeroU64> {
        match self {
            Self::Exact { inode, .. } => Some(inode),
            Self::Remove(_) | Self::Create(_) => None,
        }
    }
}

pub(crate) struct GuardedRequest<'a> {
    pub volume: [u8; 16],
    pub generation: NonZeroU64,
    pub credentials: Credentials,
    pub name: &'a str,
    pub target: GuardedTarget<'a>,
}

impl<'a> From<Request<'a>> for GuardedRequest<'a> {
    fn from(request: Request<'a>) -> Self {
        Self {
            volume: request.volume,
            generation: request.generation,
            credentials: request.credentials,
            name: request.name,
            target: GuardedTarget::Exact {
                inode: request.inode,
                change: request.change,
            },
        }
    }
}

pub struct Scratch<'a> {
    pub nodes: &'a mut [Node],
    pub jobs: &'a mut [DirectoryJob],
    pub current_claims: &'a mut [Extent],
    pub previous_claims: &'a mut [Extent],
    pub root: &'a mut [u8],
    pub leaf: &'a mut [u8],
    pub index: &'a mut [u8],
    pub new_leaf: &'a mut [u8],
    pub new_index: &'a mut [u8],
    pub transfer: &'a mut [u8],
}

#[derive(Debug, Eq, PartialEq)]
pub enum Error<E> {
    BadName,
    Missing,
    Stale,
    AlternateUnverified,
    Denied,
    Exists,
    /// The serialized mount still owns a live dependent descriptor.
    Busy,
    InodeInUse(NonZeroU64),
    /// The next monotonic generation cannot be represented in the native
    /// creation identity range.
    IdentityExhausted,
    NotFile,
    NotDirectory,
    NotEmpty,
    Layout,
    Geometry,
    Scratch,
    RootChecksum,
    Full,
    Recovery(RecoveryError<E>),
    Root(volume::Error),
    Child(volume::Error),
    Directory(directory::Error),
    Index(inode_index::Error),
    Inode(inode::Error),
    Inventory(inventory::Error<E>),
    Space(space::Error),
    Read {
        lba: u64,
        error: E,
    },
    ShortRead {
        lba: u64,
        actual: usize,
    },
    UncertainWrite {
        lba: u64,
        error: E,
    },
    UncertainShortWrite {
        lba: u64,
        actual: usize,
    },
    Publish(commit::Error<E>),
}

#[derive(Debug, Eq, PartialEq)]
pub enum Outcome {
    Committed(Committed),
    Unchanged,
}

/// Modify the root namespace. The caller owns
/// exclusive device access and supplies sorted ranges pinned by open snapshots.
/// Both existing trees must pass the bounded inventory before any write. The
/// same call reserves, stages and publishes a new root. Creation inserts an
/// empty regular file or child directory with caller identity and ordinary rwx
/// bits. Rmdir authorizes the parent and removes only an empty child; its
/// old extents stay reserved. Reopen and recover after uncertain errors.
pub fn apply<D: WritableBlockDevice>(
    device: &mut D,
    request: Request<'_>,
    pinned: &[Extent],
    scratch: Scratch<'_>,
    inventory_budget: u32,
) -> Result<Outcome, Error<D::Error>> {
    apply_guarded(
        device,
        request.into(),
        pinned,
        scratch,
        inventory_budget,
        None,
        |_| Ok(()),
    )
}

/// The writable mount supplies the complete admitted checkpoint and a live
/// descriptor check. The guard executes only after parent permission and
/// exact target validation, before staging or generation advancement.
pub(crate) fn apply_guarded<D: WritableBlockDevice>(
    device: &mut D,
    request: GuardedRequest<'_>,
    pinned: &[Extent],
    scratch: Scratch<'_>,
    inventory_budget: u32,
    expected_checkpoint: Option<Checkpoint>,
    guard: impl FnOnce(NonZeroU64) -> Result<(), Error<D::Error>>,
) -> Result<Outcome, Error<D::Error>> {
    let change = request.target.change();
    let expected_inode = request.target.expected_inode();
    directory::validate_name(request.name).map_err(|_| Error::BadName)?;
    match change {
        Change::Rename(name) => directory::validate_name(name).map_err(|_| Error::BadName)?,
        Change::Create { mode } => inode::validate_mode(mode).map_err(Error::Inode)?,
        Change::Mkdir { mode } => volume::validate_mode(mode).map_err(Error::Child)?,
        Change::Unlink | Change::Rmdir => {}
    }
    let geometry = device.geometry();
    let bytes = geometry.block_bytes() as usize;
    let root_sector = sector(scratch.root, bytes)?;
    let leaf_sector = sector(scratch.leaf, bytes)?;
    let index_sector = sector(scratch.index, bytes)?;
    let new_leaf = sector(scratch.new_leaf, bytes)?;
    let new_index = sector(scratch.new_index, bytes)?;
    let transfer = sector(scratch.transfer, bytes)?;

    let recovered = recover(device, root_sector).map_err(Error::Recovery)?;
    let checkpoint = recovered.checkpoint;
    if checkpoint.volume != request.volume
        || checkpoint.generation != request.generation
        || expected_checkpoint.is_some_and(|expected| checkpoint != expected)
    {
        return Err(Error::Stale);
    }
    let previous = recovered.other.map_err(|_| Error::AlternateUnverified)?;
    read(device, checkpoint.root_lba, root_sector)?;
    if root_checksum(root_sector) != checkpoint.root_checksum {
        return Err(Error::RootChecksum);
    }
    let root = Root::parse(geometry, checkpoint.root_lba, root_sector).map_err(Error::Root)?;
    let directory = root.directory;
    if !directory.modifiable(request.credentials) {
        return Err(Error::Denied);
    }
    let leaf = single_block(root.directory_extents());
    let index = single_block(root.index_extents());
    if let Change::Rename(destination) = change
        && (leaf.is_none() || index.is_none())
    {
        return root_rename::rename(
            device,
            crate::publication_guard::Snapshot {
                slot: recovered.slot,
                current: checkpoint,
                previous,
            },
            root_rename::Rename {
                source: request.name,
                destination,
                expected_inode,
            },
            pinned,
            Scratch {
                nodes: scratch.nodes,
                jobs: scratch.jobs,
                current_claims: scratch.current_claims,
                previous_claims: scratch.previous_claims,
                root: root_sector,
                leaf: leaf_sector,
                index: index_sector,
                new_leaf,
                new_index,
                transfer,
            },
            inventory_budget,
            guard,
        );
    }
    if matches!(change, Change::Unlink | Change::Create { .. })
        && (leaf.is_none() || index.is_none())
    {
        return root_file::apply(
            device,
            crate::publication_guard::Snapshot {
                slot: recovered.slot,
                current: checkpoint,
                previous,
            },
            request,
            pinned,
            Scratch {
                nodes: scratch.nodes,
                jobs: scratch.jobs,
                current_claims: scratch.current_claims,
                previous_claims: scratch.previous_claims,
                root: root_sector,
                leaf: leaf_sector,
                index: index_sector,
                new_leaf,
                new_index,
                transfer,
            },
            inventory_budget,
            guard,
        );
    }
    let leaf = leaf.ok_or(Error::Layout)?;
    let index = index.ok_or(Error::Layout)?;

    read(device, leaf, leaf_sector)?;
    let entries = Directory::parse(leaf_sector).map_err(Error::Directory)?;
    if entries.owner() != directory.inode {
        return Err(Error::Layout);
    }
    let creating = matches!(change, Change::Create { .. } | Change::Mkdir { .. });
    let directory_operation = matches!(change, Change::Mkdir { .. } | Change::Rmdir);
    let target = entries.lookup(request.name);
    let inode = if creating {
        if target.is_some() {
            return Err(Error::Exists);
        }
        // Caller-supplied exact IDs remain supported for trusted imports. A
        // native creation derives its candidate only after root authority and
        // destination absence from the next committed generation.
        let inode = match expected_inode {
            Some(inode) => inode,
            None => creation_inode(checkpoint.generation).ok_or(Error::IdentityExhausted)?,
        };
        if inode == directory.inode || entries.entries().any(|entry| entry.inode == inode) {
            return Err(Error::InodeInUse(inode));
        }
        inode
    } else {
        let target = target.ok_or(Error::Missing)?;
        if expected_inode.is_some_and(|inode| target.inode != inode) {
            return Err(Error::Stale);
        }
        let expected = if directory_operation {
            Kind::Directory
        } else {
            Kind::File
        };
        if target.kind != expected {
            return Err(if directory_operation {
                Error::NotDirectory
            } else {
                Error::NotFile
            });
        }
        match change {
            Change::Rename(name) if name == target.name => return Ok(Outcome::Unchanged),
            Change::Rename(name) if entries.lookup(name).is_some() => return Err(Error::Exists),
            _ => {}
        }
        target.inode
    };
    guard(inode)?;
    if checkpoint.generation.get() == u64::MAX {
        return Err(Error::Publish(commit::Error::GenerationExhausted));
    }

    let inserted_name = match change {
        Change::Rename(name) => Some(name),
        Change::Create { .. } | Change::Mkdir { .. } => Some(request.name),
        Change::Unlink | Change::Rmdir => None,
    };
    let remaining = entries.entries().filter(|entry| entry.name != request.name);
    if let Some(name) = inserted_name {
        let earlier = remaining.clone().take_while(|entry| entry.name < name);
        let later = remaining.skip_while(|entry| entry.name < name);
        let entry = Entry {
            name,
            inode,
            kind: if directory_operation {
                Kind::Directory
            } else {
                Kind::File
            },
        };
        directory::encode_entries(
            directory.inode,
            earlier.chain(core::iter::once(entry)).chain(later),
            new_leaf,
        )
    } else {
        directory::encode_entries(directory.inode, remaining, new_leaf)
    }
    .map_err(Error::Directory)?;
    let mut scan = |root, peer, claims| {
        inventory::scan_requiring_unused(
            device,
            root,
            Some(peer),
            inventory::Scratch {
                nodes: scratch.nodes,
                jobs: scratch.jobs,
                claims,
                root: root_sector,
                leaf: leaf_sector,
                inode: index_sector,
            },
            inventory_budget,
            creating.then_some(inode),
        )
        .map_err(|error| match error {
            inventory::Error::InodeInUse(id) => Error::InodeInUse(id),
            _ => Error::Inventory(error),
        })
    };
    let active = scan(checkpoint, previous, scratch.current_claims)?;
    let retained = scan(previous, checkpoint, scratch.previous_claims)?;
    if matches!(change, Change::Rmdir) {
        require_empty_child(
            device,
            geometry,
            directory.inode,
            inode,
            index,
            [index_sector, transfer, leaf_sector],
            inventory_budget,
        )?;
    }
    let block_count = match change {
        Change::Rename(_) => 2,
        Change::Unlink | Change::Rmdir => 3,
        Change::Create { .. } | Change::Mkdir { .. } => 4,
    };
    let blocks = NonZeroU64::new(block_count).unwrap();
    let allocated = space::find_free(
        geometry,
        blocks,
        &scratch.current_claims[..active.extent_count],
        &scratch.previous_claims[..retained.extent_count],
        pinned,
    )
    .map_err(|error| match error {
        space::Error::NoSpace => Error::Full,
        _ => Error::Space(error),
    })?;
    let rewrites_index = !matches!(change, Change::Rename(_));
    let new_index_lba = if rewrites_index {
        allocated.start + 1
    } else {
        index
    };
    let new_root_lba = allocated.end - 1;
    if rewrites_index {
        read(device, index, index_sector)?;
        let old = Index::parse(geometry, index, index_sector).map_err(Error::Index)?;
        if let Change::Create { mode } | Change::Mkdir { mode } = change {
            let new_inode_lba = allocated.start + 2;
            let earlier = old.entries().take_while(|entry| entry.inode < inode);
            let later = old.entries().skip_while(|entry| entry.inode < inode);
            let entry = inode_index::Entry {
                inode,
                metadata_lba: new_inode_lba,
            };
            inode_index::encode_entries(
                geometry,
                new_index_lba,
                earlier.chain(core::iter::once(entry)).chain(later),
                new_index,
            )
            .map_err(Error::Index)?;
            if directory_operation {
                child::encode(
                    geometry,
                    new_inode_lba,
                    child::Metadata {
                        directory: RootDirectory {
                            inode,
                            uid: request.credentials.uid,
                            gid: request.credentials.gid,
                            mode,
                        },
                        parent: directory.inode,
                    },
                    &[],
                    index_sector,
                )
                .map_err(Error::Child)?;
            } else {
                inode::encode(
                    geometry,
                    new_inode_lba,
                    inode::Metadata {
                        inode,
                        len_bytes: 0,
                        uid: request.credentials.uid,
                        gid: request.credentials.gid,
                        mode,
                    },
                    &[],
                    index_sector,
                )
                .map_err(Error::Inode)?;
            }
        } else {
            inode_index::encode_entries(
                geometry,
                new_index_lba,
                old.entries().filter(|entry| entry.inode != inode),
                new_index,
            )
            .map_err(Error::Index)?;
        }
    }
    volume::encode(
        geometry,
        new_root_lba,
        directory,
        &[one_block(allocated.start)],
        &[one_block(new_index_lba)],
        root_sector,
    )
    .map_err(Error::Root)?;

    if creating || matches!(change, Change::Rename(_)) {
        // The unindexed root needs neither a node nor a job. A rename
        // keeps the child counts but can separate two mirrored roots.
        let nodes = active.files + active.directories - 1 + usize::from(creating);
        let jobs = active.directories - 1 + usize::from(directory_operation);
        let claims = active.extent_count
            + usize::from(creating)
            + usize::from(checkpoint.root_lba == previous.root_lba);
        if nodes > scratch.nodes.len()
            || jobs > scratch.jobs.len()
            || claims > scratch.current_claims.len()
        {
            return Err(Error::Inventory(inventory::Error::Budget));
        }
    }
    if creating {
        stage(device, geometry, allocated.start + 2, index_sector)?;
    }
    stage(device, geometry, allocated.start, new_leaf)?;
    if rewrites_index {
        stage(device, geometry, new_index_lba, new_index)?;
    }
    commit::publish_from(
        device,
        geometry,
        crate::publication_guard::Snapshot {
            slot: recovered.slot,
            current: checkpoint,
            previous,
        },
        new_root_lba,
        root_sector,
        transfer,
    )
    .map(Outcome::Committed)
    .map_err(Error::Publish)
}

/// Native creation IDs are injective over representable next generations.
/// Imported arbitrary IDs are still legal v1 records. Both inventories and
/// the mount's live handle owner reject any collision without trying another
/// identity. No persisted allocator field or wire format change is needed.
fn creation_inode(generation: NonZeroU64) -> Option<NonZeroU64> {
    const NATIVE_BASE: u64 = 1 << 63;
    generation
        .get()
        .checked_add(1)
        .and_then(|next| NATIVE_BASE.checked_add(next))
        .and_then(NonZeroU64::new)
}

/// Return the number of leaf claims already verified during the emptiness scan.
fn require_empty_child<D: BlockDevice>(
    device: &mut D,
    geometry: Geometry,
    parent: NonZeroU64,
    target: NonZeroU64,
    index: u64,
    sectors: [&mut [u8]; 3],
    inventory_budget: u32,
) -> Result<usize, Error<D::Error>> {
    let [index_sector, child_sector, leaf_sector] = sectors;
    read(device, index, index_sector)?;
    let index = Index::parse(geometry, index, index_sector).map_err(Error::Index)?;
    let location = index.lookup(target).ok_or(Error::Layout)?;
    read(device, location, child_sector)?;
    let child = child::Child::parse(geometry, location, child_sector).map_err(Error::Child)?;
    if child.metadata.directory.inode != target || child.metadata.parent != parent {
        return Err(Error::Layout);
    }
    let mut remaining = inventory_budget;
    for extent in child.leaf_extents() {
        let count = u32::try_from(extent.end - extent.start)
            .map_err(|_| Error::Inventory(inventory::Error::Budget))?;
        remaining = remaining
            .checked_sub(count)
            .ok_or(Error::Inventory(inventory::Error::Budget))?;
        for lba in extent.start..extent.end {
            read(device, lba, leaf_sector)?;
            let leaf = Directory::parse(leaf_sector).map_err(Error::Directory)?;
            if leaf.owner() != target {
                return Err(Error::Layout);
            }
            if leaf.entries().next().is_some() {
                return Err(Error::NotEmpty);
            }
        }
    }
    Ok(child.leaf_extents().len())
}
fn single_block(mut extents: impl ExactSizeIterator<Item = Extent>) -> Option<u64> {
    if extents.len() == 1 {
        let extent = extents.next()?;
        return (extent.end - extent.start == 1).then_some(extent.start);
    }
    None
}

fn one_block(start: u64) -> Extent {
    Extent {
        start,
        end: start + 1,
    }
}

fn sector<E>(scratch: &mut [u8], bytes: usize) -> Result<&mut [u8], Error<E>> {
    scratch.get_mut(..bytes).ok_or(Error::Scratch)
}

fn read<D: BlockDevice>(
    device: &mut D,
    lba: u64,
    sector: &mut [u8],
) -> Result<(), Error<D::Error>> {
    let actual = device
        .read_blocks(lba..lba + 1, sector)
        .map_err(|error| Error::Read { lba, error })?;
    if actual != sector.len() {
        return Err(Error::ShortRead { lba, actual });
    }
    Ok(())
}

fn stage<D: WritableBlockDevice>(
    device: &mut D,
    geometry: Geometry,
    lba: u64,
    sector: &[u8],
) -> Result<(), Error<D::Error>> {
    if device.geometry() != geometry {
        return Err(Error::Geometry);
    }
    let actual = device
        .write_block(lba, sector)
        .map_err(|error| Error::UncertainWrite { lba, error })?;
    if actual != sector.len() {
        return Err(Error::UncertainShortWrite { lba, actual });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
