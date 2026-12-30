//! Preflight a no-replace regular-file move between two authorized siblings.

use super::*;

pub(crate) struct Request<'a> {
    pub checkpoint: Checkpoint,
    pub credentials: Credentials,
    pub source: &'a ParentGrant,
    pub destination: &'a ParentGrant,
    pub inode: NonZeroU64,
    pub old_name: &'a str,
    pub new_name: &'a str,
}

/// The optional source leaf and the following metadata sectors occupy the
/// contiguous run immediately before the new root. All are encoded before
/// the first stage. The old inode record and file extents are never relocated.
pub(crate) struct Plan<'a> {
    pub geometry: Geometry,
    pub slot: u8,
    pub checkpoint: Checkpoint,
    pub previous: Checkpoint,
    pub source_leaf: Option<&'a [u8]>,
    pub following: [&'a [u8]; 4],
    second_index: Option<&'a [u8]>,
    pub root_lba: u64,
    pub root: &'a [u8],
    pub transfer: &'a mut [u8],
}

fn load_leaf<'a, D: BlockDevice>(
    device: &mut D,
    parent: &ParentGrant,
    sector: &'a mut [u8],
) -> Result<Option<Directory<'a>>, Error<D::Error>> {
    let Some(lba) = parent.leaf() else {
        return Ok(None);
    };
    read(device, lba, sector)?;
    let leaf = Directory::parse(sector).map_err(Error::Directory)?;
    if leaf.owner() != parent.metadata().directory.inode {
        return Err(Error::Layout);
    }
    Ok(Some(leaf))
}

/// This boundary requires only reads. The selected and retained inventories
/// may overwrite the three original metadata sectors, never the new leaves.
pub(crate) fn prepare<'a, D: BlockDevice>(
    device: &mut D,
    request: Request<'_>,
    pinned: &[Extent],
    scratch: Scratch<'a>,
    extra: [&'a mut [u8]; 2],
    inventory_budget: u32,
) -> Result<Plan<'a>, Error<D::Error>> {
    let Request {
        checkpoint,
        credentials,
        source,
        destination,
        inode,
        old_name,
        new_name,
    } = request;
    directory::validate_name(old_name).map_err(|_| Error::BadName)?;
    directory::validate_name(new_name).map_err(|_| Error::BadName)?;
    let geometry = device.geometry();
    let bytes = geometry.block_bytes() as usize;
    let root_sector = sector(scratch.root, bytes)?;
    let leaf = sector(scratch.leaf, bytes)?;
    let index = sector(scratch.index, bytes)?;
    let new_source = sector(scratch.new_leaf, bytes)?;
    let [extra_leaf, extra_page] = extra;
    let new_destination = sector(extra_leaf, bytes)?;
    let new_index = sector(scratch.new_index, bytes)?;
    let transfer = sector(scratch.transfer, bytes)?;

    let state = recover(device, root_sector).map_err(Error::Recovery)?;
    if checkpoint != state.checkpoint
        || !source.matches_snapshot(checkpoint, geometry, credentials)
        || !destination.matches_snapshot(checkpoint, geometry, credentials)
    {
        return Err(Error::Stale);
    }
    let previous = state.other.map_err(|_| Error::AlternateUnverified)?;
    if checkpoint.generation.get() == u64::MAX {
        return Err(Error::Publish(commit::Error::GenerationExhausted));
    }
    let left = source.metadata();
    let right = destination.metadata();
    let from = left.directory.inode;
    let to = right.directory.inode;
    if from == to || left.parent != right.parent {
        return Err(Error::Layout);
    }
    verify_parent(device, geometry, source, transfer)?;
    verify_parent(device, geometry, destination, transfer)?;

    let old = load_leaf(device, source, leaf)?.ok_or(Error::Stale)?;
    let target = old.lookup(old_name).ok_or(Error::Stale)?;
    if target.inode != inode || target.kind != Kind::File {
        return Err(Error::Stale);
    }
    let keep_leaf = old.entries().nth(1).is_some();
    if keep_leaf {
        let remaining = old.entries().filter(|entry| entry.name != old_name);
        directory::encode_entries(from, remaining, new_source).map_err(Error::Directory)?;
    }
    let moved = Entry {
        name: new_name,
        ..target
    };
    if let Some(existing) = load_leaf(device, destination, leaf)? {
        if existing.lookup(new_name).is_some() {
            return Err(Error::Exists);
        }
        let earlier = existing.entries().take_while(|entry| entry.name < new_name);
        let later = existing.entries().skip_while(|entry| entry.name < new_name);
        directory::encode_entries(
            to,
            earlier.chain(core::iter::once(moved)).chain(later),
            new_destination,
        )
        .map_err(Error::Directory)?;
    } else {
        directory::encode(to, &[moved], new_destination).map_err(Error::Directory)?;
    }

    read(device, checkpoint.root_lba, root_sector)?;
    if root_checksum(root_sector) != checkpoint.root_checksum {
        return Err(Error::RootChecksum);
    }
    let root = Root::parse(geometry, checkpoint.root_lba, root_sector).map_err(Error::Root)?;
    // Resolve both parent records in one bounded traversal. The checked
    // source entry and the independent complete inventory bind the file to
    // its unchanged inode record, including when it is on a third page.
    let (page, other) = locate_rename_index(device, &root, source, to, index, inventory_budget)?;
    if other.metadata_lba != destination.lba() {
        return Err(Error::Stale);
    }
    let split = page != other.page;
    let mut second_index = if split {
        Some(sector(extra_page, bytes)?)
    } else {
        None
    };
    let old_runs = root.index_extents().len();
    let growth = usize::from(keep_leaf && destination.leaf().is_none());
    let selected_budget = inventory_budget
        .checked_sub(growth as u32)
        .ok_or(Error::Inventory(inventory::Error::Budget))?;
    let mut scan = |current, peer, claims, budget| {
        inventory::scan(
            device,
            current,
            Some(peer),
            inventory::Scratch {
                nodes: scratch.nodes,
                jobs: scratch.jobs,
                claims,
                root: root_sector,
                leaf,
                inode: index,
            },
            budget,
        )
        .map_err(Error::Inventory)
    };
    let current_count = scan(
        checkpoint,
        previous,
        scratch.current_claims,
        selected_budget,
    )?
    .extent_count;
    let previous_count = scan(
        previous,
        checkpoint,
        scratch.previous_claims,
        inventory_budget,
    )?
    .extent_count;
    let allocated = space::find_free(
        geometry,
        NonZeroU64::new(5 + u64::from(keep_leaf) + u64::from(split)).unwrap(),
        &scratch.current_claims[..current_count],
        &scratch.previous_claims[..previous_count],
        pinned,
    )
    .map_err(|error| match error {
        space::Error::NoSpace => Error::Full,
        _ => Error::Space(error),
    })?;
    let dest_leaf = allocated.start + u64::from(keep_leaf);
    let source_lba = dest_leaf + 1;
    let dest_lba = dest_leaf + 2;
    let index_lba = dest_leaf + 3;
    let root_lba = allocated.end - 1;

    verify_parent(device, geometry, source, transfer)?;
    verify_parent(device, geometry, destination, transfer)?;
    let mut relocate_page = |old_page, new_page, output: &mut [u8]| {
        read(device, old_page, index)?;
        let records = Index::parse(geometry, old_page, index).map_err(Error::Index)?;
        for (inode, location, selected) in [
            (from, source.lba(), page),
            (to, destination.lba(), other.page),
        ] {
            if records.lookup(inode) != (old_page == selected).then_some(location) {
                return Err(Error::Stale);
            }
        }
        let relocated = records.entries().map(|mut entry| {
            if entry.inode == from {
                entry.metadata_lba = source_lba;
            } else if entry.inode == to {
                entry.metadata_lba = dest_lba;
            }
            entry
        });
        inode_index::encode_entries(geometry, new_page, relocated, output).map_err(Error::Index)
    };
    relocate_page(page, index_lba, new_index)?;
    let second = if let Some(output) = second_index.as_deref_mut() {
        relocate_page(other.page, index_lba + 1, output)?;
        Some(volume::PageReplacement {
            old_page: other.page,
            new_page: index_lba + 1,
        })
    } else {
        None
    };
    let source_extent = keep_leaf.then_some(one_block(allocated.start));
    child::encode(geometry, source_lba, left, source_extent.as_slice(), leaf)
        .map_err(Error::Child)?;
    child::encode(geometry, dest_lba, right, &[one_block(dest_leaf)], index)
        .map_err(Error::Child)?;
    read(device, checkpoint.root_lba, transfer)?;
    if root_checksum(transfer) != checkpoint.root_checksum {
        return Err(Error::RootChecksum);
    }
    let root = Root::parse(geometry, checkpoint.root_lba, transfer).map_err(Error::Root)?;
    root.encode_replaced_index_pages(
        geometry,
        root_lba,
        volume::PageReplacement {
            old_page: page,
            new_page: index_lba,
        },
        second,
        root_sector,
    )
    .map_err(Error::Root)?;
    // Node and directory-job counts are unchanged. One source leaf can
    // disappear, and the destination always owns exactly one after the move.
    let next = Root::parse(geometry, root_lba, root_sector).map_err(Error::Root)?;
    let required = current_count
        .checked_sub(old_runs + usize::from(!keep_leaf) + usize::from(destination.leaf().is_some()))
        .ok_or(Error::Layout)?
        + next.index_extents().len()
        + 1
        + usize::from(previous.root_lba == checkpoint.root_lba);
    if required > scratch.current_claims.len() {
        return Err(Error::Inventory(inventory::Error::Budget));
    }
    Ok(Plan {
        geometry,
        slot: state.slot,
        checkpoint,
        previous,
        root_lba,
        source_leaf: keep_leaf.then_some(new_source),
        following: [new_destination, leaf, index, new_index],
        second_index: second_index.map(|bytes| &*bytes),
        root: root_sector,
        transfer,
    })
}

impl Plan<'_> {
    fn verify_pair<D: BlockDevice>(&mut self, device: &mut D) -> Result<(), Error<D::Error>> {
        let observed = recover(device, self.transfer).map_err(Error::Recovery)?;
        if device.geometry() != self.geometry {
            return Err(Error::Geometry);
        }
        if observed.slot != self.slot
            || observed.checkpoint != self.checkpoint
            || observed.other.map_err(|_| Error::AlternateUnverified)? != self.previous
        {
            return Err(Error::Stale);
        }
        Ok(())
    }

    fn publish<D: WritableBlockDevice>(
        mut self,
        device: &mut D,
    ) -> Result<Outcome, Error<D::Error>> {
        self.verify_pair(device)?;
        let first =
            self.root_lba - self.following.len() as u64 - u64::from(self.second_index.is_some());
        if let Some(source) = self.source_leaf {
            stage(device, self.geometry, first - 1, source)?;
        }
        for (lba, bytes) in
            (first..self.root_lba).zip(self.following.into_iter().chain(self.second_index))
        {
            stage(device, self.geometry, lba, bytes)?;
        }
        // Recheck both identities after staging. Only unreachable COW pages
        // may have changed. The mount holds exclusive access across both
        // gates and the complete root/checkpoint publication.
        self.verify_pair(device)?;
        // Publication performs its own recovery. Bind that last read to
        // the original allocation proof even if the preceding check passed.
        commit::publish_from(
            device,
            self.geometry,
            crate::publication_guard::Snapshot {
                slot: self.slot,
                current: self.checkpoint,
                previous: self.previous,
            },
            self.root_lba,
            self.root,
            self.transfer,
        )
        .map(Outcome::Committed)
        .map_err(Error::Publish)
    }
}

pub(crate) fn relocate<D: WritableBlockDevice>(
    device: &mut D,
    request: Request<'_>,
    pinned: &[Extent],
    scratch: Scratch<'_>,
    extra: [&mut [u8]; 2],
    inventory_budget: u32,
    guard: impl FnOnce() -> Result<(), Error<D::Error>>,
) -> Result<Outcome, Error<D::Error>> {
    let plan = prepare(device, request, pinned, scratch, extra, inventory_budget)?;
    guard()?;
    plan.publish(device)
}
