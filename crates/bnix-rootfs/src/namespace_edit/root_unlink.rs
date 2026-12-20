//! Bounded root regular-file unlink with one leaf and one index relocation.

use super::*;
use crate::{publication_guard::Snapshot, volume::PageReplacement};

pub(super) struct Target<'a> {
    pub(super) name: &'a str,
    pub(super) expected_inode: Option<NonZeroU64>,
}

/// The caller already validated the complete current checkpoint and permission
/// to mutate the root. Retain both existing inventories and all caller pins;
/// no old metadata or data block is modified or made immediately reusable.
pub(super) fn unlink<D: WritableBlockDevice>(
    device: &mut D,
    snapshot: Snapshot,
    target: Target<'_>,
    pinned: &[Extent],
    scratch: Scratch<'_>,
    inventory_budget: u32,
    guard: impl FnOnce(NonZeroU64) -> Result<(), Error<D::Error>>,
) -> Result<Outcome, Error<D::Error>> {
    let geometry = device.geometry();
    let root =
        Root::parse(geometry, snapshot.current.root_lba, scratch.root).map_err(Error::Root)?;
    let owner = root.directory.inode;
    let mut remaining = inventory_budget;
    let (leaf_page, inode) = select_leaf(device, &root, &target, scratch.leaf, &mut remaining)?;
    guard(inode)?;
    if snapshot.current.generation.get() == u64::MAX {
        return Err(Error::Publish(commit::Error::GenerationExhausted));
    }
    let index_page = select_index(device, &root, inode, scratch.index, &mut remaining)?;

    let mut scan = |selected, peer, claims| {
        inventory::scan(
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
            inventory_budget,
        )
        .map(|summary| summary.extent_count)
        .map_err(Error::Inventory)
    };
    let current_count = scan(snapshot.current, snapshot.previous, scratch.current_claims)?;
    let previous_count = scan(snapshot.previous, snapshot.current, scratch.previous_claims)?;
    let allocated = space::find_free(
        geometry,
        NonZeroU64::new(3).unwrap(),
        &scratch.current_claims[..current_count],
        &scratch.previous_claims[..previous_count],
        pinned,
    )
    .map_err(|error| match error {
        space::Error::NoSpace => Error::Full,
        _ => Error::Space(error),
    })?;
    let leaf = PageReplacement {
        old_page: leaf_page,
        new_page: allocated.start,
    };
    let index = PageReplacement {
        old_page: index_page,
        new_page: allocated.start + 1,
    };
    let root_lba = allocated.end - 1;

    read(device, leaf.old_page, scratch.leaf)?;
    let directory = Directory::parse(scratch.leaf).map_err(Error::Directory)?;
    if directory.owner() != owner
        || directory
            .lookup(target.name)
            .map(|entry| (entry.inode, entry.kind))
            != Some((inode, Kind::File))
    {
        return Err(Error::Stale);
    }
    // Empty pages remain present at the same logical positions. Their v1
    // zero-record encodings avoid an unnecessary tree compaction policy.
    directory::encode_entries(
        owner,
        directory
            .entries()
            .filter(|entry| entry.name != target.name),
        scratch.new_leaf,
    )
    .map_err(Error::Directory)?;
    read(device, index.old_page, scratch.index)?;
    let old_index = Index::parse(geometry, index.old_page, scratch.index).map_err(Error::Index)?;
    if old_index.lookup(inode).is_none() {
        return Err(Error::Stale);
    }
    inode_index::encode_entries(
        geometry,
        index.new_page,
        old_index.entries().filter(|entry| entry.inode != inode),
        scratch.new_index,
    )
    .map_err(Error::Index)?;

    read(device, snapshot.current.root_lba, scratch.transfer)?;
    if root_checksum(scratch.transfer) != snapshot.current.root_checksum {
        return Err(Error::RootChecksum);
    }
    let old_root =
        Root::parse(geometry, snapshot.current.root_lba, scratch.transfer).map_err(Error::Root)?;
    old_root
        .encode_replaced_namespace_pages(geometry, root_lba, leaf, index, scratch.root)
        .map_err(Error::Root)?;

    let observed = recover(device, scratch.transfer).map_err(Error::Recovery)?;
    if device.geometry() != geometry {
        return Err(Error::Geometry);
    }
    if observed.slot != snapshot.slot
        || observed.checkpoint != snapshot.current
        || observed.other.map_err(|_| Error::AlternateUnverified)? != snapshot.previous
    {
        return Err(Error::Stale);
    }
    stage(device, geometry, leaf.new_page, scratch.new_leaf)?;
    stage(device, geometry, index.new_page, scratch.new_index)?;
    commit::publish(device, root_lba, scratch.root, scratch.transfer)
        .map(Outcome::Committed)
        .map_err(Error::Publish)
}

fn select_leaf<D: BlockDevice>(
    device: &mut D,
    root: &Root<'_>,
    target: &Target<'_>,
    scratch: &mut [u8],
    remaining: &mut u32,
) -> Result<(u64, NonZeroU64), Error<D::Error>> {
    let mut previous_name = [0; 255];
    let mut previous_len = 0;
    let mut found = None;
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
        for entry in leaf.entries() {
            let name = entry.name.as_bytes();
            if name <= &previous_name[..previous_len] {
                return Err(Error::Inventory(inventory::Error::NameOrder));
            }
            previous_name[..name.len()].copy_from_slice(name);
            previous_len = name.len();
            if entry.name == target.name {
                found = Some((page, entry.inode, entry.kind));
            }
        }
    }
    let (page, inode, kind) = found.ok_or(Error::Missing)?;
    if target
        .expected_inode
        .is_some_and(|expected| expected != inode)
    {
        return Err(Error::Stale);
    }
    if kind != Kind::File {
        return Err(Error::NotFile);
    }
    Ok((page, inode))
}

fn select_index<D: BlockDevice>(
    device: &mut D,
    root: &Root<'_>,
    inode: NonZeroU64,
    scratch: &mut [u8],
    remaining: &mut u32,
) -> Result<u64, Error<D::Error>> {
    let geometry = device.geometry();
    let mut previous = None;
    let mut found = None;
    for page in root
        .index_extents()
        .flat_map(|extent| extent.start..extent.end)
    {
        *remaining = remaining
            .checked_sub(1)
            .ok_or(Error::Inventory(inventory::Error::Budget))?;
        read(device, page, scratch)?;
        let index = Index::parse(geometry, page, scratch).map_err(Error::Index)?;
        for entry in index.entries() {
            if Some(entry.inode) <= previous || entry.inode == root.directory.inode {
                return Err(Error::Inventory(inventory::Error::IndexOrder));
            }
            previous = Some(entry.inode);
            if entry.inode == inode {
                found = Some(page);
            }
        }
    }
    found.ok_or(Error::Layout)
}
