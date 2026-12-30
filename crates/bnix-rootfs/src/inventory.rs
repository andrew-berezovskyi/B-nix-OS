//! Bounded metadata and extent ownership scan of one stable checkpoint tree.

use bnix_gpt::{Geometry, block::BlockDevice};
use core::num::NonZeroU64;

use crate::{
    Checkpoint, FIRST_ROOT_LBA,
    directory::{self, Kind},
    inode,
    inode_index::{self, Index},
    root_checksum,
    space::Extent,
    volume::{self, Root, child::Child},
    volume_read::MAX_PATH_DEPTH,
};

#[derive(Debug, Eq, PartialEq)]
pub enum Error<E> {
    Geometry,
    ShortRead { lba: u64, actual: usize },
    Device { lba: u64, error: E },
    RootChecksum,
    Descriptor { lba: u64, error: volume::Error },
    Index { lba: u64, error: inode_index::Error },
    Directory { lba: u64, error: directory::Error },
    File { lba: u64, error: inode::Error },
    IndexOrder,
    InodeInUse(NonZeroU64),
    NameOrder,
    DirectoryOwner,
    Reference(NonZeroU64),
    Orphan,
    Depth,
    Overlap(Extent),
    Budget,
}

#[derive(Clone, Copy, Default)]
pub struct Node {
    id: Option<NonZeroU64>,
    // Keep the sorted search key after consuming the single allowed link.
    // Validated metadata sectors cannot be zero. None marks a linked node
    // within the initialized prefix, without a separate padded flag.
    unlinked_lba: Option<NonZeroU64>,
}

#[derive(Clone, Copy, Default)]
pub struct DirectoryJob {
    id: Option<NonZeroU64>,
    parent: Option<NonZeroU64>,
    lba: u64,
    depth: usize,
}

pub struct Scratch<'a> {
    pub nodes: &'a mut [Node],
    pub jobs: &'a mut [DirectoryJob],
    pub claims: &'a mut [Extent],
    pub root: &'a mut [u8],
    pub leaf: &'a mut [u8],
    pub inode: &'a mut [u8],
}

#[derive(Debug, Eq, PartialEq)]
pub struct Summary {
    pub directories: usize,
    pub files: usize,
    pub file_bytes: u64,
    pub owned_blocks: u64,
    pub extent_count: usize,
}

impl Summary {
    /// Project the selected inventory after replacing encoded extent records.
    /// The next root is always distinct from its peer. A mirrored pair only
    /// charged one root during the scan, so reopening needs one more claim.
    pub(crate) fn projected_claims(
        &self,
        current: Checkpoint,
        previous: Checkpoint,
        retired: usize,
        encoded: usize,
    ) -> Option<usize> {
        self.extent_count
            .checked_sub(retired)?
            .checked_add(encoded)?
            .checked_add(usize::from(current.root_lba == previous.root_lba))
    }
}

/// Check every reachable metadata record in one clean, stable block snapshot.
/// The optional peer checkpoint comes from recovery and reserves its root
/// location. Scan that checkpoint separately for its full ownership inventory.
/// A successful call leaves the sorted disjoint claimed ranges in the first
/// `extent_count` scratch entries. The two reserved checkpoint sectors are
/// counted and are implicit in that list. An error invalidates all outputs.
/// The caller sets the total leaf/index sector budget and scratch capacities.
pub fn scan<D: BlockDevice>(
    device: &mut D,
    checkpoint: Checkpoint,
    peer: Option<Checkpoint>,
    scratch: Scratch<'_>,
    block_budget: u32,
) -> Result<Summary, Error<D::Error>> {
    scan_requiring_unused(device, checkpoint, peer, scratch, block_budget, None)
}

/// Scan the same complete ownership inventory while reserving an unused inode
/// identity. A root identity and every indexed node are checked, including
/// those reachable only in the older checkpoint during namespace creation.
pub(crate) fn scan_requiring_unused<D: BlockDevice>(
    device: &mut D,
    checkpoint: Checkpoint,
    peer: Option<Checkpoint>,
    scratch: Scratch<'_>,
    block_budget: u32,
    unused: Option<NonZeroU64>,
) -> Result<Summary, Error<D::Error>> {
    let geometry = device.geometry();
    let bytes = geometry.block_bytes() as usize;
    let root_sector = scratch.root.get_mut(..bytes).ok_or(Error::Budget)?;
    let leaf = scratch.leaf.get_mut(..bytes).ok_or(Error::Budget)?;
    let inode = scratch.inode.get_mut(..bytes).ok_or(Error::Budget)?;
    read(device, geometry, checkpoint.root_lba, root_sector)?;
    if root_checksum(root_sector) != checkpoint.root_checksum {
        return Err(Error::RootChecksum);
    }
    let root = Root::parse(geometry, checkpoint.root_lba, root_sector).map_err(|error| {
        Error::Descriptor {
            lba: checkpoint.root_lba,
            error,
        }
    })?;
    if unused == Some(root.directory.inode) {
        return Err(Error::InodeInUse(root.directory.inode));
    }
    let mut scan = Scan {
        device,
        geometry,
        leaf,
        inode,
        nodes: scratch.nodes,
        jobs: scratch.jobs,
        claims: scratch.claims,
        nodes_used: 0,
        jobs_used: 0,
        blocks_left: block_budget,
        summary: Summary {
            directories: 0,
            files: 0,
            file_bytes: 0,
            owned_blocks: FIRST_ROOT_LBA,
            extent_count: 0,
        },
    };
    scan.claim_sector(checkpoint.root_lba)?;
    if let Some(peer) = peer {
        if peer.volume != checkpoint.volume {
            return Err(Error::Geometry);
        }
        if peer.root_lba != checkpoint.root_lba {
            scan.claim_sector(peer.root_lba)?;
        }
    }
    scan.load_index(&root, unused)?;
    scan.directory(root.directory.inode, 0, root.directory_extents())?;
    let mut next = 0;
    while next < scan.jobs_used {
        scan.child(scan.jobs[next])?;
        next += 1;
    }
    if scan.nodes[..scan.nodes_used]
        .iter()
        .any(|node| node.unlinked_lba.is_some())
    {
        return Err(Error::Orphan);
    }
    Ok(scan.summary)
}

struct Scan<'a, D> {
    device: &'a mut D,
    geometry: Geometry,
    leaf: &'a mut [u8],
    inode: &'a mut [u8],
    nodes: &'a mut [Node],
    jobs: &'a mut [DirectoryJob],
    claims: &'a mut [Extent],
    nodes_used: usize,
    jobs_used: usize,
    blocks_left: u32,
    summary: Summary,
}

impl<D: BlockDevice> Scan<'_, D> {
    fn load_index(
        &mut self,
        root: &Root<'_>,
        unused: Option<NonZeroU64>,
    ) -> Result<(), Error<D::Error>> {
        let mut previous = None;
        for extent in root.index_extents() {
            self.leaf_extent(extent)?;
            for lba in extent.start..extent.end {
                read(self.device, self.geometry, lba, self.leaf)?;
                let index = Index::parse(self.geometry, lba, self.leaf)
                    .map_err(|error| Error::Index { lba, error })?;
                for entry in index.entries() {
                    if Some(entry.inode) <= previous || entry.inode == root.directory.inode {
                        return Err(Error::IndexOrder);
                    }
                    if unused == Some(entry.inode) {
                        return Err(Error::InodeInUse(entry.inode));
                    }
                    let slot = self.nodes.get_mut(self.nodes_used).ok_or(Error::Budget)?;
                    *slot = Node {
                        id: Some(entry.inode),
                        unlinked_lba: NonZeroU64::new(entry.metadata_lba),
                    };
                    self.nodes_used += 1;
                    previous = Some(entry.inode);
                }
            }
        }
        for position in 0..self.nodes_used {
            let lba = self.nodes[position].unlinked_lba.ok_or(Error::Geometry)?;
            self.claim_sector(lba.get())?;
        }
        Ok(())
    }

    fn child(&mut self, job: DirectoryJob) -> Result<(), Error<D::Error>> {
        read(self.device, self.geometry, job.lba, self.inode)?;
        let child = Child::parse(self.geometry, job.lba, self.inode).map_err(|error| {
            Error::Descriptor {
                lba: job.lba,
                error,
            }
        })?;
        let id = child.metadata.directory.inode;
        if Some(id) != job.id || Some(child.metadata.parent) != job.parent {
            return Err(Error::DirectoryOwner);
        }
        let mut leaves = [Extent { start: 0, end: 0 }; MAX_CHILD_EXTENTS];
        let count = child.leaf_extents().len();
        for (slot, extent) in leaves[..count].iter_mut().zip(child.leaf_extents()) {
            *slot = extent;
        }
        self.directory(id, job.depth, leaves[..count].iter().copied())
    }

    fn directory(
        &mut self,
        owner: NonZeroU64,
        depth: usize,
        leaves: impl Iterator<Item = Extent>,
    ) -> Result<(), Error<D::Error>> {
        self.summary.directories += 1;
        let mut prior_name = [0; 255];
        let mut prior_len = 0;
        for extent in leaves {
            self.leaf_extent(extent)?;
            for lba in extent.start..extent.end {
                read(self.device, self.geometry, lba, self.leaf)?;
                let directory = directory::Directory::parse(self.leaf)
                    .map_err(|error| Error::Directory { lba, error })?;
                if directory.owner() != owner {
                    return Err(Error::DirectoryOwner);
                }
                for entry in directory.entries() {
                    if depth == MAX_PATH_DEPTH {
                        return Err(Error::Depth);
                    }
                    let name = entry.name.as_bytes();
                    if name <= &prior_name[..prior_len] {
                        return Err(Error::NameOrder);
                    }
                    prior_name[..name.len()].copy_from_slice(name);
                    prior_len = name.len();
                    let nodes = &mut self.nodes[..self.nodes_used];
                    let position = nodes
                        .binary_search_by_key(&Some(entry.inode), |node| node.id)
                        .map_err(|_| Error::Reference(entry.inode))?;
                    let inode_lba = nodes[position]
                        .unlinked_lba
                        .take()
                        .ok_or(Error::Reference(entry.inode))?
                        .get();
                    match entry.kind {
                        Kind::File => {
                            read(self.device, self.geometry, inode_lba, self.inode)?;
                            let inode = inode::Inode::parse(self.geometry, inode_lba, self.inode)
                                .map_err(|error| Error::File {
                                lba: inode_lba,
                                error,
                            })?;
                            if inode.metadata().inode != entry.inode {
                                return Err(Error::Reference(entry.inode));
                            }
                            add_file(&mut self.summary, self.claims, inode)?;
                        }
                        Kind::Directory => {
                            let job = self.jobs.get_mut(self.jobs_used).ok_or(Error::Budget)?;
                            *job = DirectoryJob {
                                id: Some(entry.inode),
                                parent: Some(owner),
                                lba: inode_lba,
                                depth: depth + 1,
                            };
                            self.jobs_used += 1;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn leaf_extent(&mut self, extent: Extent) -> Result<(), Error<D::Error>> {
        let count = u32::try_from(extent.end - extent.start).map_err(|_| Error::Budget)?;
        self.blocks_left = self.blocks_left.checked_sub(count).ok_or(Error::Budget)?;
        claim(&mut self.summary, self.claims, extent)
    }

    fn claim_sector(&mut self, lba: u64) -> Result<(), Error<D::Error>> {
        if !(FIRST_ROOT_LBA..self.geometry.block_count()).contains(&lba) {
            return Err(Error::Geometry);
        }
        claim(
            &mut self.summary,
            self.claims,
            Extent {
                start: lba,
                end: lba + 1,
            },
        )
    }
}

// Supported logical sectors are at most 4 KiB and each extent is 16 bytes.
const MAX_CHILD_EXTENTS: usize = 4096 / 16;

fn add_file<E>(
    summary: &mut Summary,
    claims: &mut [Extent],
    inode: inode::Inode<'_>,
) -> Result<(), Error<E>> {
    for extent in inode.extents() {
        claim(summary, claims, extent)?;
    }
    summary.files += 1;
    summary.file_bytes = summary
        .file_bytes
        .checked_add(inode.metadata().len_bytes)
        .ok_or(Error::Geometry)?;
    Ok(())
}

fn claim<E>(summary: &mut Summary, claims: &mut [Extent], extent: Extent) -> Result<(), Error<E>> {
    let used = summary.extent_count;
    let position = claims[..used].partition_point(|prior| prior.start < extent.start);
    if position > 0 && claims[position - 1].end > extent.start
        || position < used && claims[position].start < extent.end
    {
        return Err(Error::Overlap(extent));
    }
    if used == claims.len() {
        return Err(Error::Budget);
    }
    claims.copy_within(position..used, position + 1);
    claims[position] = extent;
    summary.extent_count += 1;
    summary.owned_blocks += extent.end - extent.start;
    Ok(())
}

fn read<D: BlockDevice>(
    device: &mut D,
    geometry: Geometry,
    lba: u64,
    sector: &mut [u8],
) -> Result<(), Error<D::Error>> {
    if geometry != device.geometry() || !(FIRST_ROOT_LBA..geometry.block_count()).contains(&lba) {
        return Err(Error::Geometry);
    }
    let actual = device
        .read_blocks(lba..lba + 1, sector)
        .map_err(|error| Error::Device { lba, error })?;
    if actual != sector.len() {
        return Err(Error::ShortRead { lba, actual });
    }
    Ok(())
}
