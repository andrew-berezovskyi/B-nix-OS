use super::*;
use crate::volume_read::ParentGrant;

pub(crate) mod sibling;

#[derive(Clone, Copy)]
pub(crate) enum NestedChange<'a> {
    Create {
        mode: u16,
    },
    Unlink,
    Mkdir {
        mode: u16,
    },
    Rmdir,
    Rename {
        inode: NonZeroU64,
        destination: &'a str,
    },
}

pub(crate) struct NestedEdit<'a> {
    pub checkpoint: Checkpoint,
    pub credentials: Credentials,
    pub parent: &'a ParentGrant,
    pub name: &'a str,
    pub change: NestedChange<'a>,
}

/// Modify files or empty child directories in the authorized existing child.
/// For rename, relocating the child's descriptor requires replacing only
/// its index page, even if the source file's index record is on another
/// page. Ancestor directory leaves remain unchanged because references use
/// stable inode IDs. Insertion and removal require the selected global
/// index page to contain the parent record as well as the edited position.
/// Root directory leaves are unchanged regardless of their extent count.
/// Each replacement block is outside both complete trees.
pub(crate) fn edit_child<D: WritableBlockDevice>(
    device: &mut D,
    request: NestedEdit<'_>,
    pinned: &[Extent],
    scratch: Scratch<'_>,
    inventory_budget: u32,
    guard: impl FnOnce(NonZeroU64) -> Result<(), Error<D::Error>>,
) -> Result<Outcome, Error<D::Error>> {
    directory::validate_name(request.name).map_err(|_| Error::BadName)?;
    let creating = matches!(
        request.change,
        NestedChange::Create { .. } | NestedChange::Mkdir { .. }
    );
    let directory_operation = matches!(
        request.change,
        NestedChange::Mkdir { .. } | NestedChange::Rmdir
    );
    match request.change {
        NestedChange::Create { mode } => inode::validate_mode(mode).map_err(Error::Inode)?,
        NestedChange::Mkdir { mode } => volume::validate_mode(mode).map_err(Error::Child)?,
        NestedChange::Rename { destination, .. } => {
            directory::validate_name(destination).map_err(|_| Error::BadName)?
        }
        NestedChange::Unlink | NestedChange::Rmdir => {}
    }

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
    let root_leaf = single_block(root.directory_extents());
    let legacy_index = single_block(root.index_extents());
    let old_index_claims = root.index_extents().len();
    let rename_inode = match request.change {
        NestedChange::Rename { inode, .. } => Some(inode),
        _ => None,
    };
    let parent = request.parent.metadata();
    let (known_page, source_record) = if let Some(index_lba) = legacy_index {
        read(device, index_lba, index_sector)?;
        let index = Index::parse(geometry, index_lba, index_sector).map_err(Error::Index)?;
        if index.lookup(parent.directory.inode) != Some(request.parent.lba()) {
            return Err(Error::Stale);
        }
        (
            Some(index_lba),
            rename_inode.and_then(|inode| {
                index.lookup(inode).map(|metadata_lba| IndexRecordLocation {
                    page: index_lba,
                    metadata_lba,
                })
            }),
        )
    } else if let Some(source) = rename_inode {
        let (parent_page, source_record) = locate_rename_index(
            device,
            &root,
            request.parent,
            source,
            index_sector,
            inventory_budget,
        )?;
        (Some(parent_page), Some(source_record))
    } else {
        // The target key for removal comes from the authorized leaf below.
        (None, None)
    };
    verify_parent(device, geometry, request.parent, transfer)?;

    // The resolver supplied search+write authority on the parent and
    // validated its one-leaf shape. Only now read the target directory leaf.
    let old_leaf = if let Some(lba) = request.parent.leaf() {
        read(device, lba, leaf_sector)?;
        let leaf = Directory::parse(leaf_sector).map_err(Error::Directory)?;
        if leaf.owner() != parent.directory.inode {
            return Err(Error::Layout);
        }
        Some(leaf)
    } else {
        None
    };
    let (inode, keep_leaf) = match request.change {
        NestedChange::Create { .. } | NestedChange::Mkdir { .. } => {
            if old_leaf
                .as_ref()
                .is_some_and(|leaf| leaf.lookup(request.name).is_some())
            {
                return Err(Error::Exists);
            }
            let inode = creation_inode(checkpoint.generation).ok_or(Error::IdentityExhausted)?;
            guard(inode)?;
            let entry = Entry {
                inode,
                kind: if directory_operation {
                    Kind::Directory
                } else {
                    Kind::File
                },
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
                directory::encode(parent.directory.inode, &[entry], new_leaf)
                    .map_err(Error::Directory)?;
            }
            (inode, true)
        }
        NestedChange::Unlink | NestedChange::Rmdir => {
            let leaf = old_leaf.ok_or(Error::Missing)?;
            let target = leaf.lookup(request.name).ok_or(Error::Missing)?;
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
            guard(target.inode)?;
            if checkpoint.generation.get() == u64::MAX {
                return Err(Error::Publish(commit::Error::GenerationExhausted));
            }
            let remaining = leaf.entries().filter(|entry| entry.name != request.name);
            let keep_leaf = remaining.clone().next().is_some();
            if keep_leaf {
                directory::encode_entries(parent.directory.inode, remaining, new_leaf)
                    .map_err(Error::Directory)?;
            }
            (target.inode, keep_leaf)
        }
        NestedChange::Rename { inode, destination } => {
            let leaf = old_leaf.ok_or(Error::Stale)?;
            let target = leaf.lookup(request.name).ok_or(Error::Stale)?;
            if target.inode != inode || target.kind != Kind::File || source_record.is_none() {
                return Err(Error::Stale);
            }
            if destination != request.name && leaf.lookup(destination).is_some() {
                return Err(Error::Exists);
            }
            guard(inode)?;
            if destination == request.name {
                return Ok(Outcome::Unchanged);
            }
            if checkpoint.generation.get() == u64::MAX {
                return Err(Error::Publish(commit::Error::GenerationExhausted));
            }
            let remaining = leaf.entries().filter(|entry| entry.name != request.name);
            let earlier = remaining
                .clone()
                .take_while(|entry| entry.name < destination);
            let later = remaining.skip_while(|entry| entry.name < destination);
            let entry = Entry {
                name: destination,
                ..target
            };
            directory::encode_entries(
                parent.directory.inode,
                earlier.chain(core::iter::once(entry)).chain(later),
                new_leaf,
            )
            .map_err(Error::Directory)?;
            (inode, true)
        }
    };

    let index_lba = if let Some(page) = known_page {
        page
    } else {
        // The root and every child share one logically ordered inode index.
        // Use its canonical insertion/removal page, even for imported keys
        // above a generated identity or empty trailing pages. Changing a
        // second page or splitting a full one needs a different COW plan.
        let mut remaining = inventory_budget;
        let selected =
            root_file::select_index(device, &root, inode, creating, index_sector, &mut remaining)?;
        read(device, selected.page, index_sector)?;
        let index = Index::parse(geometry, selected.page, index_sector).map_err(Error::Index)?;
        let location = index.lookup(parent.directory.inode).ok_or(Error::Layout)?;
        if location != request.parent.lba() {
            return Err(Error::Stale);
        }
        if creating && selected.full {
            return Err(Error::Index(inode_index::Error::Full));
        }
        selected.page
    };

    // Only the selected tree gains a traversal page when this edit adds
    // the first leaf. The retained tree still gets its original budget.
    let first_leaf = creating && request.parent.leaf().is_none();
    let selected_budget = inventory_budget
        .checked_sub(u32::from(first_leaf))
        .ok_or(Error::Inventory(inventory::Error::Budget))?;
    let mut scan = |root, peer, claims, budget| {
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
            budget,
            creating.then_some(inode),
        )
        .map_err(|error| match error {
            inventory::Error::InodeInUse(identity) => Error::InodeInUse(identity),
            _ => Error::Inventory(error),
        })
    };
    let current = scan(
        checkpoint,
        previous,
        scratch.current_claims,
        selected_budget,
    )?;
    let previous_count = scan(
        previous,
        checkpoint,
        scratch.previous_claims,
        inventory_budget,
    )?
    .extent_count;
    let current_count = current.extent_count;
    let removed_child_claims = if matches!(request.change, NestedChange::Rmdir) {
        require_empty_child(
            device,
            geometry,
            parent.directory.inode,
            inode,
            index_lba,
            [index_sector, transfer, leaf_sector],
            inventory_budget,
        )?
    } else {
        0
    };
    let allocated = space::find_free(
        geometry,
        NonZeroU64::new(3 + u64::from(keep_leaf) + u64::from(creating)).unwrap(),
        &scratch.current_claims[..current_count],
        &scratch.previous_claims[..previous_count],
        pinned,
    )
    .map_err(|error| match error {
        space::Error::NoSpace => Error::Full,
        _ => Error::Space(error),
    })?;
    let leaf_lba = keep_leaf.then_some(allocated.start);
    let parent_lba = allocated.start + u64::from(keep_leaf);
    let inode_lba = parent_lba + 1;
    let new_index_lba = allocated.end - 2;
    let root_lba = allocated.end - 1;

    read(device, index_lba, index_sector)?;
    let index = Index::parse(geometry, index_lba, index_sector).map_err(Error::Index)?;
    if index.lookup(parent.directory.inode) != Some(request.parent.lba()) {
        return Err(Error::Stale);
    }
    let existing = index.lookup(inode);
    if let Some(source) = source_record {
        let observed_location = if source.page == index_lba {
            existing
        } else {
            read(device, source.page, transfer)?;
            Index::parse(geometry, source.page, transfer)
                .map_err(Error::Index)?
                .lookup(inode)
        };
        if observed_location != Some(source.metadata_lba) {
            return Err(Error::Stale);
        }
    } else if existing.is_none() != creating {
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
    match request.change {
        NestedChange::Create { mode } | NestedChange::Mkdir { mode } => {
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
            if directory_operation {
                child::encode(
                    geometry,
                    inode_lba,
                    child::Metadata {
                        directory: RootDirectory {
                            inode,
                            uid: request.credentials.uid,
                            gid: request.credentials.gid,
                            mode,
                        },
                        parent: parent.directory.inode,
                    },
                    &[],
                    index_sector,
                )
                .map_err(Error::Child)?;
            } else {
                inode::encode(
                    geometry,
                    inode_lba,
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
        }
        NestedChange::Unlink | NestedChange::Rmdir => {
            inode_index::encode_entries(
                geometry,
                new_index_lba,
                relocated.filter(|record| record.inode != inode),
                new_index,
            )
            .map_err(Error::Index)?;
        }
        NestedChange::Rename { .. } => {
            inode_index::encode_entries(geometry, new_index_lba, relocated, new_index)
                .map_err(Error::Index)?;
        }
    }
    verify_parent(device, geometry, request.parent, transfer)?;
    let leaves = leaf_lba.map(one_block);
    child::encode(geometry, parent_lba, parent, leaves.as_slice(), leaf_sector)
        .map_err(Error::Child)?;
    if let (Some(root_leaf), Some(_)) = (root_leaf, legacy_index) {
        volume::encode(
            geometry,
            root_lba,
            root_directory,
            &[one_block(root_leaf)],
            &[one_block(new_index_lba)],
            root_sector,
        )
        .map_err(Error::Root)?;
    } else {
        // Both inventory scans reused root_sector. Restore and verify the
        // selected descriptor before relocating the one changed index page.
        read(device, checkpoint.root_lba, transfer)?;
        if root_checksum(transfer) != checkpoint.root_checksum {
            return Err(Error::RootChecksum);
        }
        let old_root = Root::parse(geometry, checkpoint.root_lba, transfer).map_err(Error::Root)?;
        old_root
            .encode_replaced_index_page(geometry, root_lba, index_lba, new_index_lba, root_sector)
            .map_err(Error::Root)?;
    }

    // Reopening counts claims per encoded extent, not per block. A page
    // relocated inside an index run can leave two separate fragments.
    let next = Root::parse(geometry, root_lba, root_sector).map_err(Error::Root)?;
    let removing = matches!(request.change, NestedChange::Unlink | NestedChange::Rmdir);
    let released = usize::from(removing) + usize::from(!keep_leaf) + removed_child_claims;
    let unchanged = current_count
        .checked_sub(old_index_claims)
        .and_then(|claims| claims.checked_sub(released))
        .ok_or(Error::Layout)?;
    let required = unchanged
        + next.index_extents().len()
        + usize::from(checkpoint.root_lba == previous.root_lba)
        + usize::from(creating)
        + usize::from(first_leaf);
    // The root directory is counted but uses neither a node nor a job.
    if creating
        && (current.files + current.directories > scratch.nodes.len()
            || directory_operation && current.directories > scratch.jobs.len())
    {
        return Err(Error::Inventory(inventory::Error::Budget));
    }
    if required > scratch.current_claims.len() {
        // Only an unlinked file might free additional claims. Both old
        // inventories remain protected. The restored root was consumed by
        // its encoder, so transfer is free until the final pair check.
        if !matches!(request.change, NestedChange::Unlink) {
            return Err(Error::Inventory(inventory::Error::Budget));
        }
        let location = existing.ok_or(Error::Stale)?;
        read(device, location, transfer)?;
        let removed = inode::Inode::parse(geometry, location, transfer).map_err(Error::Inode)?;
        if removed.metadata().inode != inode {
            return Err(Error::Stale);
        }
        if required - scratch.current_claims.len() > removed.extents().len() {
            return Err(Error::Inventory(inventory::Error::Budget));
        }
    }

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

    if creating {
        stage(device, geometry, inode_lba, index_sector)?;
    }
    if let Some(lba) = leaf_lba {
        stage(device, geometry, lba, new_leaf)?;
    }
    stage(device, geometry, parent_lba, leaf_sector)?;
    stage(device, geometry, new_index_lba, new_index)?;
    commit::publish_from(
        device,
        geometry,
        crate::publication_guard::Snapshot {
            slot: state.slot,
            current: checkpoint,
            previous,
        },
        root_lba,
        root_sector,
        transfer,
    )
    .map(Outcome::Committed)
    .map_err(Error::Publish)
}

struct IndexRecordLocation {
    page: u64,
    metadata_lba: u64,
}

/// Locate a parent page and another record in logical index order. A
/// single-parent rename needs the file record; a sibling move needs the
/// second parent record.
/// Mutation still requires full independently validated inventories.
fn locate_rename_index<D: BlockDevice>(
    device: &mut D,
    root: &Root<'_>,
    parent: &ParentGrant,
    source: NonZeroU64,
    scratch: &mut [u8],
    budget: u32,
) -> Result<(u64, IndexRecordLocation), Error<D::Error>> {
    let geometry = device.geometry();
    let mut remaining = budget;
    let mut parent_page = None;
    let mut source_record = None;
    for page in root
        .index_extents()
        .flat_map(|extent| extent.start..extent.end)
    {
        remaining = remaining
            .checked_sub(1)
            .ok_or(Error::Inventory(inventory::Error::Budget))?;
        read(device, page, scratch)?;
        let index = Index::parse(geometry, page, scratch).map_err(Error::Index)?;
        if let Some(location) = index.lookup(parent.metadata().directory.inode)
            && (location != parent.lba() || parent_page.replace(page).is_some())
        {
            return Err(Error::Stale);
        }
        if let Some(location) = index.lookup(source)
            && source_record
                .replace(IndexRecordLocation {
                    page,
                    metadata_lba: location,
                })
                .is_some()
        {
            return Err(Error::Stale);
        }
    }
    Ok((
        parent_page.ok_or(Error::Stale)?,
        source_record.ok_or(Error::Stale)?,
    ))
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
