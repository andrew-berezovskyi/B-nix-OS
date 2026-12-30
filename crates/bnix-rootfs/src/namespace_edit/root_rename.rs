//! Bounded root file rename preserving all immutable index records.

use super::*;
use crate::{publication_guard::Snapshot, volume::PageReplacement};

pub(super) struct Rename<'a> {
    pub(super) source: &'a str,
    pub(super) destination: &'a str,
    pub(super) expected_inode: Option<NonZeroU64>,
}

struct Selected {
    inode: NonZeroU64,
    source_page: u64,
    destination_page: u64,
}

/// Caller verified the complete checkpoint identity and root permission.
/// The existing retained-tree scans, allocator and checkpoint publisher
/// remain the only sources of write authority and durability.
pub(super) fn rename<D: WritableBlockDevice>(
    device: &mut D,
    snapshot: Snapshot,
    request: Rename<'_>,
    pinned: &[Extent],
    scratch: Scratch<'_>,
    inventory_budget: u32,
    guard: impl FnOnce(NonZeroU64) -> Result<(), Error<D::Error>>,
) -> Result<Outcome, Error<D::Error>> {
    let geometry = device.geometry();
    let root =
        Root::parse(geometry, snapshot.current.root_lba, scratch.root).map_err(Error::Root)?;
    let owner = root.directory.inode;
    let selected = select(device, &root, &request, scratch.leaf, inventory_budget)?;
    if request.source == request.destination {
        return Ok(Outcome::Unchanged);
    }
    guard(selected.inode)?;
    if snapshot.current.generation.get() == u64::MAX {
        return Err(Error::Publish(commit::Error::GenerationExhausted));
    }
    let cross_leaf = selected.source_page != selected.destination_page;
    read(device, selected.source_page, scratch.leaf)?;
    let source = Directory::parse(scratch.leaf).map_err(Error::Directory)?;
    if source.owner() != owner
        || source
            .lookup(request.source)
            .map(|entry| (entry.inode, entry.kind))
            != Some((selected.inode, Kind::File))
    {
        return Err(Error::Stale);
    }
    let inserted = Entry {
        name: request.destination,
        inode: selected.inode,
        kind: Kind::File,
    };
    let remaining = source
        .entries()
        .filter(|entry| entry.name != request.source);
    if cross_leaf {
        // An empty source leaf is a valid v1 directory leaf. Keeping its
        // logical position avoids needing a general compaction policy.
        directory::encode_entries(owner, remaining, scratch.new_leaf).map_err(Error::Directory)?;
        read(device, selected.destination_page, scratch.index)?;
        let destination = Directory::parse(scratch.index).map_err(Error::Directory)?;
        if destination.owner() != owner || destination.lookup(request.destination).is_some() {
            return Err(Error::Stale);
        }
        insert(owner, destination.entries(), inserted, scratch.new_index)
            .map_err(Error::Directory)?;
    } else {
        insert(owner, remaining, inserted, scratch.new_leaf).map_err(Error::Directory)?;
    }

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
        .map_err(Error::Inventory)
    };
    let current = scan(snapshot.current, snapshot.previous, scratch.current_claims)?;
    let previous = scan(snapshot.previous, snapshot.current, scratch.previous_claims)?;
    let allocated = space::find_free(
        geometry,
        NonZeroU64::new(2 + u64::from(cross_leaf)).unwrap(),
        &scratch.current_claims[..current.extent_count],
        &scratch.previous_claims[..previous.extent_count],
        pinned,
    )
    .map_err(|error| match error {
        space::Error::NoSpace => Error::Full,
        _ => Error::Space(error),
    })?;
    let source = PageReplacement {
        old_page: selected.source_page,
        new_page: allocated.start,
    };
    let destination = cross_leaf.then_some(PageReplacement {
        old_page: selected.destination_page,
        new_page: allocated.start + 1,
    });
    let root_lba = allocated.end - 1;
    read(device, snapshot.current.root_lba, scratch.transfer)?;
    if root_checksum(scratch.transfer) != snapshot.current.root_checksum {
        return Err(Error::RootChecksum);
    }
    let old_root =
        Root::parse(geometry, snapshot.current.root_lba, scratch.transfer).map_err(Error::Root)?;
    old_root
        .encode_replaced_directory_pages(geometry, root_lba, source, destination, scratch.root)
        .map_err(Error::Root)?;

    // The index, inode and payload are retained. Count the actual relocated
    // directory runs before either COW leaf can reach the device.
    let next = Root::parse(geometry, root_lba, scratch.root).map_err(Error::Root)?;
    let required = current
        .projected_claims(
            snapshot.current,
            snapshot.previous,
            old_root.directory_extents().len(),
            next.directory_extents().len(),
        )
        .ok_or(Error::Stale)?;
    if required > scratch.current_claims.len() {
        return Err(Error::Inventory(inventory::Error::Budget));
    }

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
    stage(device, geometry, source.new_page, scratch.new_leaf)?;
    if let Some(destination) = destination {
        stage(device, geometry, destination.new_page, scratch.new_index)?;
    }
    commit::publish_from(
        device,
        geometry,
        snapshot,
        root_lba,
        scratch.root,
        scratch.transfer,
    )
    .map(Outcome::Committed)
    .map_err(Error::Publish)
}

fn insert<'a>(
    owner: NonZeroU64,
    entries: impl Iterator<Item = Entry<'a>> + Clone,
    inserted: Entry<'a>,
    sector: &mut [u8],
) -> Result<(), directory::Error> {
    let earlier = entries
        .clone()
        .take_while(|entry| entry.name < inserted.name);
    let later = entries.skip_while(|entry| entry.name < inserted.name);
    directory::encode_entries(
        owner,
        earlier.chain(core::iter::once(inserted)).chain(later),
        sector,
    )
}

fn select<D: BlockDevice>(
    device: &mut D,
    root: &Root<'_>,
    request: &Rename<'_>,
    scratch: &mut [u8],
    budget: u32,
) -> Result<Selected, Error<D::Error>> {
    let mut remaining = budget;
    let mut previous_name = [0; 255];
    let mut previous_len = 0;
    let mut source = None;
    let mut destination = None;
    let mut last = None;
    let mut collision = false;
    for page in root
        .directory_extents()
        .flat_map(|extent| extent.start..extent.end)
    {
        remaining = remaining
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
            if entry.name == request.source {
                source = Some((page, entry.inode, entry.kind));
            }
            if entry.name == request.destination && request.destination != request.source {
                collision = true;
            }
            if entry.name > request.destination && destination.is_none() {
                destination = Some(page);
            }
            last = Some(page);
        }
    }
    let (source_page, inode, kind) = source.ok_or(Error::Missing)?;
    if request
        .expected_inode
        .is_some_and(|expected| expected != inode)
    {
        return Err(Error::Stale);
    }
    if kind != Kind::File {
        return Err(Error::NotFile);
    }
    if collision {
        return Err(Error::Exists);
    }
    let destination_page = destination.or(last).ok_or(Error::Layout)?;
    Ok(Selected {
        inode,
        source_page,
        destination_page,
    })
}
