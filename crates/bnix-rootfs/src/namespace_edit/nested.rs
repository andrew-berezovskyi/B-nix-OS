use super::*;
use crate::volume_read::ParentGrant;

pub(crate) struct NestedCreate<'a> {
    pub checkpoint: Checkpoint,
    pub credentials: Credentials,
    pub parent: &'a ParentGrant,
    pub name: &'a str,
    pub mode: u16,
}

/// Create an empty file in the already-authorized existing child directory.
/// A one-page index permits relocating that child's descriptor without
/// changing any ancestor directory leaf: references use stable inode IDs.
/// All five new metadata blocks are reserved outside both complete trees.
pub(crate) fn create_file<D: WritableBlockDevice>(
    device: &mut D,
    request: NestedCreate<'_>,
    pinned: &[Extent],
    scratch: Scratch<'_>,
    inventory_budget: u32,
    guard: impl FnOnce(NonZeroU64) -> Result<(), Error<D::Error>>,
) -> Result<Outcome, Error<D::Error>> {
    directory::validate_name(request.name).map_err(|_| Error::BadName)?;
    inode::validate_mode(request.mode).map_err(Error::Inode)?;

    let geometry = device.geometry();
    let bytes = geometry.block_bytes() as usize;
    let root_sector = sector(scratch.root, bytes)?;
    let leaf_sector = sector(scratch.leaf, bytes)?;
    let index_sector = sector(scratch.index, bytes)?;
    let new_leaf = sector(scratch.new_leaf, bytes)?;
    let new_index = sector(scratch.new_index, bytes)?;
    let transfer = sector(scratch.transfer, bytes)?;

    let state = recover(device, root_sector).map_err(Error::Recovery)?;
    let checkpoint = state.checkpoint;
    if checkpoint != request.checkpoint
        || !request
            .parent
            .matches_snapshot(checkpoint, geometry, request.credentials)
    {
        return Err(Error::Stale);
    }
    let previous = state.other.map_err(|_| Error::AlternateUnverified)?;
    read(device, checkpoint.root_lba, root_sector)?;
    if root_checksum(root_sector) != checkpoint.root_checksum {
        return Err(Error::RootChecksum);
    }
    let root = Root::parse(geometry, checkpoint.root_lba, root_sector).map_err(Error::Root)?;
    let root_directory = root.directory;
    let root_leaf = single_block(root.directory_extents()).ok_or(Error::Layout)?;
    let index_lba = single_block(root.index_extents()).ok_or(Error::Layout)?;

    let parent = request.parent.metadata();
    read(device, index_lba, index_sector)?;
    let index = Index::parse(geometry, index_lba, index_sector).map_err(Error::Index)?;
    if index.lookup(parent.directory.inode) != Some(request.parent.lba()) {
        return Err(Error::Stale);
    }
    verify_parent(device, geometry, request.parent, transfer)?;

    // The resolver supplied search+write authority on the parent and
    // validated its one-leaf shape. Only now read the target directory leaf.
    let old_leaf = if let Some(lba) = request.parent.leaf() {
        read(device, lba, leaf_sector)?;
        let leaf = Directory::parse(leaf_sector).map_err(Error::Directory)?;
        if leaf.owner() != parent.directory.inode {
            return Err(Error::Layout);
        }
        if leaf.lookup(request.name).is_some() {
            return Err(Error::Exists);
        }
        Some(leaf)
    } else {
        None
    };
    let inode = creation_inode(checkpoint.generation).ok_or(Error::IdentityExhausted)?;
    guard(inode)?;
    let entry = Entry {
        inode,
        kind: Kind::File,
        name: request.name,
    };
    if let Some(leaf) = old_leaf {
        let earlier = leaf.entries().take_while(|old| old.name < entry.name);
        let later = leaf.entries().skip_while(|old| old.name < entry.name);
        directory::encode_entries(
            parent.directory.inode,
            earlier.chain(core::iter::once(entry)).chain(later),
            new_leaf,
        )
        .map_err(Error::Directory)?;
    } else {
        directory::encode(parent.directory.inode, &[entry], new_leaf).map_err(Error::Directory)?;
    }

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
            Some(inode),
        )
        .map(|summary| summary.extent_count)
        .map_err(|error| match error {
            inventory::Error::InodeInUse(identity) => Error::InodeInUse(identity),
            _ => Error::Inventory(error),
        })
    };
    let current_count = scan(checkpoint, previous, scratch.current_claims)?;
    let previous_count = scan(previous, checkpoint, scratch.previous_claims)?;
    let allocated = space::find_free(
        geometry,
        NonZeroU64::new(5).unwrap(),
        &scratch.current_claims[..current_count],
        &scratch.previous_claims[..previous_count],
        pinned,
    )
    .map_err(|error| match error {
        space::Error::NoSpace => Error::Full,
        _ => Error::Space(error),
    })?;
    let leaf_lba = allocated.start;
    let parent_lba = allocated.start + 1;
    let inode_lba = allocated.start + 2;
    let new_index_lba = allocated.start + 3;
    let root_lba = allocated.end - 1;

    read(device, index_lba, index_sector)?;
    let index = Index::parse(geometry, index_lba, index_sector).map_err(Error::Index)?;
    if index.lookup(parent.directory.inode) != Some(request.parent.lba())
        || index.lookup(inode).is_some()
    {
        return Err(Error::Stale);
    }
    let relocated = index.entries().map(|record| {
        if record.inode == parent.directory.inode {
            inode_index::Entry {
                metadata_lba: parent_lba,
                ..record
            }
        } else {
            record
        }
    });
    let earlier = relocated.clone().take_while(|record| record.inode < inode);
    let later = relocated.skip_while(|record| record.inode < inode);
    inode_index::encode_entries(
        geometry,
        new_index_lba,
        earlier
            .chain(core::iter::once(inode_index::Entry {
                inode,
                metadata_lba: inode_lba,
            }))
            .chain(later),
        new_index,
    )
    .map_err(Error::Index)?;
    verify_parent(device, geometry, request.parent, transfer)?;
    inode::encode(
        geometry,
        inode_lba,
        inode::Metadata {
            inode,
            len_bytes: 0,
            uid: request.credentials.uid,
            gid: request.credentials.gid,
            mode: request.mode,
        },
        &[],
        index_sector,
    )
    .map_err(Error::Inode)?;
    child::encode(
        geometry,
        parent_lba,
        parent,
        &[one_block(leaf_lba)],
        leaf_sector,
    )
    .map_err(Error::Child)?;
    volume::encode(
        geometry,
        root_lba,
        root_directory,
        &[one_block(root_leaf)],
        &[one_block(new_index_lba)],
        root_sector,
    )
    .map_err(Error::Root)?;

    // Before staging anything, require the same recoverable checkpoint pair.
    // The caller retains exclusive ownership through the two-barrier commit.
    let observed = recover(device, transfer).map_err(Error::Recovery)?;
    if device.geometry() != geometry {
        return Err(Error::Geometry);
    }
    if observed.slot != state.slot
        || observed.checkpoint != checkpoint
        || observed.other.map_err(|_| Error::AlternateUnverified)? != previous
    {
        return Err(Error::Stale);
    }

    stage(device, geometry, inode_lba, index_sector)?;
    stage(device, geometry, leaf_lba, new_leaf)?;
    stage(device, geometry, parent_lba, leaf_sector)?;
    stage(device, geometry, new_index_lba, new_index)?;
    commit::publish(device, root_lba, root_sector, transfer)
        .map(Outcome::Committed)
        .map_err(Error::Publish)
}

fn verify_parent<D: BlockDevice>(
    device: &mut D,
    geometry: Geometry,
    grant: &ParentGrant,
    transfer: &mut [u8],
) -> Result<(), Error<D::Error>> {
    read(device, grant.lba(), transfer)?;
    let descriptor = child::Child::parse(geometry, grant.lba(), transfer).map_err(Error::Child)?;
    if !grant.matches_child(&descriptor) {
        return Err(Error::Stale);
    }
    Ok(())
}
