//! Bounded root file creation and unlink with selected metadata relocation.

use super::*;
use crate::{
    publication_guard::Snapshot,
    volume::{NamespaceGrowth, PageReplacement},
};

#[derive(Clone, Copy)]
enum Operation {
    Unlink,
    Create { mode: u16, credentials: Credentials },
}

impl Operation {
    fn creating(self) -> bool {
        matches!(self, Self::Create { .. })
    }
}

#[derive(Clone, Copy)]
struct LeafSelection {
    page: u64,
    existing: Option<(NonZeroU64, Kind)>,
    grow: bool,
}

#[derive(Clone, Copy)]
pub(super) struct IndexSelection {
    pub(super) page: u64,
    pub(super) full: bool,
}

/// The caller already validated the complete current checkpoint and permission
/// to mutate the root. Retain both existing inventories and all caller pins;
/// no old metadata or data block is modified or made immediately reusable.
pub(super) fn apply<D: WritableBlockDevice>(
    device: &mut D,
    snapshot: Snapshot,
    request: GuardedRequest<'_>,
    pinned: &[Extent],
    scratch: Scratch<'_>,
    inventory_budget: u32,
    guard: impl FnOnce(NonZeroU64) -> Result<(), Error<D::Error>>,
) -> Result<Outcome, Error<D::Error>> {
    let operation = match request.target.change() {
        Change::Unlink => Operation::Unlink,
        Change::Create { mode } => Operation::Create {
            mode,
            credentials: request.credentials,
        },
        _ => return Err(Error::Layout),
    };
    let creating = operation.creating();
    let geometry = device.geometry();
    let root =
        Root::parse(geometry, snapshot.current.root_lba, scratch.root).map_err(Error::Root)?;
    let owner = root.directory.inode;
    let mut remaining = inventory_budget;
    let selection = select_leaf(
        device,
        &root,
        request.name,
        creating,
        scratch.leaf,
        &mut remaining,
    )?;
    let expected = request.target.expected_inode();
    let inode = if let Some((inode, kind)) = selection.existing {
        if expected.is_some_and(|value| value != inode) {
            return Err(Error::Stale);
        }
        if kind != Kind::File {
            return Err(Error::NotFile);
        }
        inode
    } else {
        // Creation is reached only after the complete root name search has
        // established absence. The native generation-derived ID policy and
        // the trusted explicit import policy are unchanged.
        let inode = match expected {
            Some(inode) => inode,
            None => creation_inode(snapshot.current.generation).ok_or(Error::IdentityExhausted)?,
        };
        if inode == owner {
            return Err(Error::InodeInUse(inode));
        }
        inode
    };
    guard(inode)?;
    if snapshot.current.generation.get() == u64::MAX {
        return Err(Error::Publish(commit::Error::GenerationExhausted));
    }
    let index_selection = select_index(
        device,
        &root,
        inode,
        creating,
        scratch.index,
        &mut remaining,
    )?;

    let growth = match (selection.grow, creating && index_selection.full) {
        (false, false) => NamespaceGrowth::None,
        (true, false) => NamespaceGrowth::Directory,
        (false, true) => NamespaceGrowth::Index,
        // There is only one additional encoded-sector buffer. A second
        // independent page expansion requires a separate bounded design.
        (true, true) => return Err(Error::Directory(directory::Error::Full)),
    };
    let directory_pages = growth.directory_pages();
    let index_pages = growth.index_pages();
    // Growth adds exactly one metadata page to the selected tree. Reserve
    // that page in the caller's traversal budget before any writes.
    let selected_budget = inventory_budget
        .checked_sub(u32::from(growth != NamespaceGrowth::None))
        .ok_or(Error::Inventory(inventory::Error::Budget))?;
    let mut scan = |selected, peer, claims, budget| {
        inventory::scan_requiring_unused(
            device,
            selected,
            Some(peer),
            inventory::Scratch {
                nodes: scratch.nodes,
                jobs: scratch.jobs,
                claims,
                root: scratch.root,
                leaf: scratch.leaf,
                inode: scratch.index,
            },
            budget,
            creating.then_some(inode),
        )
        .map_err(|error| match error {
            inventory::Error::InodeInUse(id) => Error::InodeInUse(id),
            other => Error::Inventory(other),
        })
    };
    let current = scan(
        snapshot.current,
        snapshot.previous,
        scratch.current_claims,
        selected_budget,
    )?;
    let previous = scan(
        snapshot.previous,
        snapshot.current,
        scratch.previous_claims,
        inventory_budget,
    )?;
    let allocated = space::find_free(
        geometry,
        NonZeroU64::new(1 + directory_pages + index_pages + u64::from(creating)).unwrap(),
        &scratch.current_claims[..current.extent_count],
        &scratch.previous_claims[..previous.extent_count],
        pinned,
    )
    .map_err(|error| match error {
        space::Error::NoSpace => Error::Full,
        _ => Error::Space(error),
    })?;
    let leaf = PageReplacement {
        old_page: selection.page,
        new_page: allocated.start,
    };
    let index = PageReplacement {
        old_page: index_selection.page,
        new_page: allocated.start + directory_pages,
    };
    let root_lba = allocated.end - 1;
    let inode_lba = allocated.start + directory_pages + index_pages;

    read(device, leaf.old_page, scratch.leaf)?;
    let directory = Directory::parse(scratch.leaf).map_err(Error::Directory)?;
    if directory.owner() != owner {
        return Err(Error::Stale);
    }
    if creating {
        if directory.lookup(request.name).is_some()
            || directory.needs_page_for(request.name, scratch.leaf.len())
                != (growth == NamespaceGrowth::Directory)
        {
            return Err(Error::Stale);
        }
        let entry = Entry {
            name: request.name,
            inode,
            kind: Kind::File,
        };
        let earlier = directory
            .entries()
            .take_while(|value| value.name < request.name);
        let later = directory
            .entries()
            .skip_while(|value| value.name < request.name);
        let entries = earlier.chain(core::iter::once(entry)).chain(later);
        if growth == NamespaceGrowth::Directory {
            let boundary = directory::split_entries(owner, entries.clone(), scratch.new_leaf.len())
                .map_err(Error::Directory)?;
            directory::encode_entries(owner, entries.clone().take(boundary), scratch.new_leaf)
                .and_then(|()| {
                    directory::encode_entries(owner, entries.skip(boundary), scratch.transfer)
                })
        } else {
            directory::encode_entries(owner, entries, scratch.new_leaf)
        }
    } else {
        if directory
            .lookup(request.name)
            .map(|entry| (entry.inode, entry.kind))
            != Some((inode, Kind::File))
        {
            return Err(Error::Stale);
        }
        // Empty pages remain at the same logical position after deletion.
        directory::encode_entries(
            owner,
            directory
                .entries()
                .filter(|entry| entry.name != request.name),
            scratch.new_leaf,
        )
    }
    .map_err(Error::Directory)?;
    read(device, index.old_page, scratch.index)?;
    let old_index = Index::parse(geometry, index.old_page, scratch.index).map_err(Error::Index)?;
    let existing = old_index.lookup(inode);
    if creating {
        if existing.is_some() || old_index.is_full(geometry) != (growth == NamespaceGrowth::Index) {
            return Err(Error::Stale);
        }
        let entry = inode_index::Entry {
            inode,
            metadata_lba: inode_lba,
        };
        let earlier = old_index.entries().take_while(|value| value.inode < inode);
        let later = old_index.entries().skip_while(|value| value.inode < inode);
        let entries = earlier.chain(core::iter::once(entry)).chain(later);
        if growth == NamespaceGrowth::Index {
            // Fixed-width records allow a deterministic balanced split. At
            // 512 bytes the original 29 records plus one become 15+15.
            let midpoint = old_index.entries().len().div_ceil(2);
            inode_index::encode_entries(
                geometry,
                index.new_page,
                entries.clone().take(midpoint),
                scratch.new_index,
            )
            .and_then(|()| {
                inode_index::encode_entries(
                    geometry,
                    index.new_page + 1,
                    entries.skip(midpoint),
                    scratch.transfer,
                )
            })
        } else {
            inode_index::encode_entries(geometry, index.new_page, entries, scratch.new_index)
        }
    } else {
        if existing.is_none() {
            return Err(Error::Stale);
        }
        inode_index::encode_entries(
            geometry,
            index.new_page,
            old_index.entries().filter(|entry| entry.inode != inode),
            scratch.new_index,
        )
    }
    .map_err(Error::Index)?;
    if let Operation::Create { mode, credentials } = operation {
        inode::encode(
            geometry,
            inode_lba,
            inode::Metadata {
                inode,
                len_bytes: 0,
                uid: credentials.uid,
                gid: credentials.gid,
                mode,
            },
            &[],
            scratch.index,
        )
        .map_err(Error::Inode)?;
    }

    read(device, snapshot.current.root_lba, scratch.leaf)?;
    if root_checksum(scratch.leaf) != snapshot.current.root_checksum {
        return Err(Error::RootChecksum);
    }
    let old_root =
        Root::parse(geometry, snapshot.current.root_lba, scratch.leaf).map_err(Error::Root)?;
    old_root
        .encode_replaced_namespace_pages(geometry, root_lba, leaf, index, growth, scratch.root)
        .map_err(Error::Root)?;

    // Count the encoded runs, not just the extra blocks. Relocating a
    // page can split a contiguous run even when the page count is fixed.
    let next = Root::parse(geometry, root_lba, scratch.root).map_err(Error::Root)?;
    let runs = |root: &Root<'_>| root.directory_extents().len() + root.index_extents().len();
    let mirrored = snapshot.current.root_lba == snapshot.previous.root_lba;
    let unchanged = current
        .extent_count
        .checked_sub(runs(&old_root))
        .ok_or(Error::Stale)?;
    let claims = unchanged + runs(&next) + usize::from(mirrored);
    if let Some(lba) = existing {
        // Unlink releases one inode and its data extents. Only reread the
        // inode when those extents decide whether the new tree fits.
        let after_inode = claims.checked_sub(1).ok_or(Error::Stale)?;
        if after_inode > scratch.current_claims.len() {
            read(device, lba, scratch.transfer)?;
            let removed =
                inode::Inode::parse(geometry, lba, scratch.transfer).map_err(Error::Inode)?;
            if removed.metadata().inode != inode {
                return Err(Error::Stale);
            }
            if after_inode - scratch.current_claims.len() > removed.extents().len() {
                return Err(Error::Inventory(inventory::Error::Budget));
            }
        }
    } else {
        // The summary includes the root directory, which has no index node.
        // Its count exactly offsets the one new file node.
        if current.files + current.directories > scratch.nodes.len()
            || claims >= scratch.current_claims.len()
        {
            return Err(Error::Inventory(inventory::Error::Budget));
        }
    }

    let observed = recover(device, scratch.leaf).map_err(Error::Recovery)?;
    if device.geometry() != geometry {
        return Err(Error::Geometry);
    }
    if observed.slot != snapshot.slot
        || observed.checkpoint != snapshot.current
        || observed.other.map_err(|_| Error::AlternateUnverified)? != snapshot.previous
    {
        return Err(Error::Stale);
    }
    if creating {
        stage(device, geometry, inode_lba, scratch.index)?;
    }
    stage(device, geometry, leaf.new_page, scratch.new_leaf)?;
    if growth == NamespaceGrowth::Directory {
        stage(device, geometry, leaf.new_page + 1, scratch.transfer)?;
    }
    stage(device, geometry, index.new_page, scratch.new_index)?;
    if growth == NamespaceGrowth::Index {
        stage(device, geometry, index.new_page + 1, scratch.transfer)?;
    }
    commit::publish_from(
        device,
        geometry,
        snapshot,
        root_lba,
        scratch.root,
        scratch.leaf,
    )
    .map(Outcome::Committed)
    .map_err(Error::Publish)
}

/// Select the first logical directory page containing a greater name, or the
/// final page including a trailing empty page. Validate every page before any
/// result, so duplicate names and inconsistent global ordering fail closed.
fn select_leaf<D: BlockDevice>(
    device: &mut D,
    root: &Root<'_>,
    target: &str,
    creating: bool,
    scratch: &mut [u8],
    remaining: &mut u32,
) -> Result<LeafSelection, Error<D::Error>> {
    let mut previous_name = [0; 255];
    let mut previous_len = 0;
    let mut found = None;
    let mut insertion = None;
    let mut last_page = None;
    for page in root
        .directory_extents()
        .flat_map(|extent| extent.start..extent.end)
    {
        *remaining = remaining
            .checked_sub(1)
            .ok_or(Error::Inventory(inventory::Error::Budget))?;
        read(device, page, scratch)?;
        let leaf = Directory::parse(scratch).map_err(Error::Directory)?;
        if leaf.owner() != root.directory.inode {
            return Err(Error::Layout);
        }
        let selection = LeafSelection {
            page,
            existing: None,
            grow: creating && leaf.needs_page_for(target, scratch.len()),
        };
        last_page = Some(selection);
        for entry in leaf.entries() {
            let name = entry.name.as_bytes();
            if name <= &previous_name[..previous_len] {
                return Err(Error::Inventory(inventory::Error::NameOrder));
            }
            previous_name[..name.len()].copy_from_slice(name);
            previous_len = name.len();
            if entry.name == target {
                found = Some((page, entry.inode, entry.kind));
            }
            if entry.name > target && insertion.is_none() {
                insertion = Some(selection);
            }
        }
    }
    if creating {
        if found.is_some() {
            return Err(Error::Exists);
        }
        return insertion.or(last_page).ok_or(Error::Layout);
    }
    let (page, inode, kind) = found.ok_or(Error::Missing)?;
    Ok(LeafSelection {
        page,
        existing: Some((inode, kind)),
        grow: false,
    })
}

/// Use the equivalent logical ordering rule for the global inode index. The
/// complete inventory later verifies every metadata target and both trees.
pub(super) fn select_index<D: BlockDevice>(
    device: &mut D,
    root: &Root<'_>,
    inode: NonZeroU64,
    creating: bool,
    scratch: &mut [u8],
    remaining: &mut u32,
) -> Result<IndexSelection, Error<D::Error>> {
    let geometry = device.geometry();
    let mut previous = None;
    let mut found = None;
    let mut insertion = None;
    let mut last_page = None;
    for page in root
        .index_extents()
        .flat_map(|extent| extent.start..extent.end)
    {
        *remaining = remaining
            .checked_sub(1)
            .ok_or(Error::Inventory(inventory::Error::Budget))?;
        read(device, page, scratch)?;
        let index = Index::parse(geometry, page, scratch).map_err(Error::Index)?;
        let selection = IndexSelection {
            page,
            full: index.is_full(geometry),
        };
        last_page = Some(selection);
        for entry in index.entries() {
            if Some(entry.inode) <= previous || entry.inode == root.directory.inode {
                return Err(Error::Inventory(inventory::Error::IndexOrder));
            }
            previous = Some(entry.inode);
            if entry.inode == inode {
                found = Some(selection);
            }
            if entry.inode > inode && insertion.is_none() {
                insertion = Some(selection);
            }
        }
    }
    if creating {
        if found.is_some() {
            return Err(Error::InodeInUse(inode));
        }
        insertion.or(last_page).ok_or(Error::Layout)
    } else {
        found.ok_or(Error::Layout)
    }
}

#[cfg(test)]
mod scale_tests;
