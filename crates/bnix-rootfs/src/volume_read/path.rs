//! Traverse a bounded canonical path through the stable inode index.

use core::num::{NonZeroU32, NonZeroU64};

use super::{
    BlockDevice, Checkpoint, Credentials, Error, Extent, Geometry, Kind, Limits, Reader,
    directory_read, file, inode, inode_index, read_sector, volume,
};
use crate::directory::validate_name;

pub const MAX_PATH_DEPTH: usize = 8;
const MAX_DIRECTORY_BLOCKS: u32 = 4096;
const MAX_INDEX_BLOCKS: u32 = 256;
const MAX_INDEX_ENTRIES: usize = 4096;

pub struct PathRequest<'a> {
    pub credentials: Credentials,
    /// Canonical slash-separated path relative to this volume's root.
    pub path: &'a str,
    pub offset: u64,
}

pub struct PathScratch<'a> {
    /// Holds the leaf extents for all visited directories for alias checks.
    pub extents: &'a mut [Extent],
    /// Holds all validated inode index entries read by this request.
    pub index: &'a mut [Option<inode_index::Entry>],
    pub sector: &'a mut [u8],
    pub inode: &'a mut [u8],
}

/// A lookup and permission grant tied to one immutable volume checkpoint.
/// The owner must keep that snapshot reachable while any handle is open.
pub struct OpenFile {
    checkpoint: Checkpoint,
    geometry: Geometry,
    credentials: Credentials,
    access: file::Access,
    lba: u64,
    inode: inode::Metadata,
    checksum: u32,
}

impl OpenFile {
    pub fn len_bytes(&self) -> u64 {
        self.inode.len_bytes
    }

    pub fn inode_id(&self) -> NonZeroU64 {
        self.inode.inode
    }

    /// Bind a replacement to the exact permission grant and file record.
    /// Only the canonical path resolver can construct this handle.
    pub(crate) fn matches_write_target(
        &self,
        checkpoint: Checkpoint,
        geometry: Geometry,
        credentials: Credentials,
        lba: u64,
        inode: &inode::Inode<'_>,
    ) -> bool {
        self.checkpoint == checkpoint
            && self.geometry == geometry
            && self.credentials == credentials
            && self.access.permits_write()
            && self.lba == lba
            && self.inode == inode.metadata()
            && self.checksum == inode.checksum()
    }
}

/// A writable child parent bound to the exact completed path resolution.
/// Only the resolver can mint this proof; it exports no mutable device view.
pub(crate) struct ParentGrant {
    checkpoint: Checkpoint,
    geometry: Geometry,
    credentials: Credentials,
    lba: u64,
    metadata: volume::child::Metadata,
    leaf: Option<u64>,
}

impl ParentGrant {
    pub(crate) fn lba(&self) -> u64 {
        self.lba
    }

    pub(crate) fn metadata(&self) -> volume::child::Metadata {
        self.metadata
    }

    pub(crate) fn leaf(&self) -> Option<u64> {
        self.leaf
    }

    pub(crate) fn matches_snapshot(
        &self,
        checkpoint: Checkpoint,
        geometry: Geometry,
        credentials: Credentials,
    ) -> bool {
        self.checkpoint == checkpoint
            && self.geometry == geometry
            && self.credentials == credentials
            && self.metadata.directory.modifiable(credentials)
    }

    pub(crate) fn matches_child(&self, child: &volume::child::Child<'_>) -> bool {
        self.metadata == child.metadata && single_leaf(child.leaf_extents()) == Some(self.leaf)
    }
}

/// Empty children need no old leaf. A mutable child with entries must have
/// precisely one leaf block for this bounded namespace operation.
fn single_leaf(mut extents: impl Iterator<Item = Extent>) -> Option<Option<u64>> {
    match extents.next() {
        None => Some(None),
        Some(extent) if extent.end - extent.start == 1 && extents.next().is_none() => {
            Some(Some(extent.start))
        }
        Some(_) => None,
    }
}

enum ResolvedNode<'a> {
    File(Resolved<'a>),
    Parent(ParentGrant),
}

struct Resolved<'a> {
    lba: u64,
    inode: inode::Inode<'a>,
    transfer_sector: &'a mut [u8],
}

impl<D: BlockDevice> Reader<'_, '_, D> {
    /// Traverse at most eight components and read the final regular file.
    /// The directory and index block budgets are cumulative per request.
    /// A child inode must be read to authorize traversal, and its leaves
    /// are only read after search permission succeeds.
    /// Discard output on data I/O errors.
    pub fn read_path(
        &mut self,
        request: PathRequest<'_>,
        output: &mut [u8],
        scratch: PathScratch<'_>,
        limits: Limits,
    ) -> Result<usize, Error<D::Error>> {
        let resolved = self.resolve_path(request.path, request.credentials, scratch, &limits)?;
        file::read_at(
            self.device,
            &resolved.inode,
            request.credentials,
            request.offset,
            output,
            resolved.transfer_sector,
            limits.data_transfer,
        )
        .map_err(Error::File)
    }

    /// Resolve and authorize a file without reading its payload. The resulting
    /// handle does not borrow the device or caller scratch.
    pub fn open_path(
        &mut self,
        path: &str,
        credentials: Credentials,
        scratch: PathScratch<'_>,
        limits: Limits,
    ) -> Result<OpenFile, Error<D::Error>> {
        self.open_path_access(path, credentials, file::Access::ReadOnly, scratch, limits)
    }

    /// Authorize a requested access mode without reading file payload bytes.
    /// The immutable handle cannot read unless its granted mode permits it.
    pub(crate) fn open_path_access(
        &mut self,
        path: &str,
        credentials: Credentials,
        access: file::Access,
        scratch: PathScratch<'_>,
        limits: Limits,
    ) -> Result<OpenFile, Error<D::Error>> {
        let resolved = self.resolve_path(path, credentials, scratch, &limits)?;
        let inode = resolved.inode.metadata();
        if (access.permits_read() && !file::may_read(inode, credentials))
            || (access.permits_write() && !file::may_write(inode, credentials))
        {
            return Err(Error::Denied);
        }
        Ok(OpenFile {
            checkpoint: self.checkpoint,
            geometry: self.geometry,
            credentials,
            access,
            lba: resolved.lba,
            inode,
            checksum: resolved.inode.checksum(),
        })
    }

    /// Check a handle's immutable snapshot identity before exposing its cached
    /// length to an owning backend. This issues no block reads.
    pub fn open_length(&self, handle: &OpenFile) -> Result<u64, Error<D::Error>> {
        if self.checkpoint != handle.checkpoint || self.geometry != handle.geometry {
            return Err(Error::OpenFileChanged);
        }
        if self.device.geometry() != self.geometry {
            return Err(Error::GeometryChanged);
        }
        Ok(handle.len_bytes())
    }

    /// Read through a previously authorized handle on the same snapshot.
    /// A changed checkpoint is refused before any block access. On possible
    /// data I/O errors callers discard the output.
    pub fn read_open(
        &mut self,
        handle: &OpenFile,
        offset: u64,
        output: &mut [u8],
        inode_sector: &mut [u8],
        transfer_sector: &mut [u8],
        limit: NonZeroU32,
    ) -> Result<usize, Error<D::Error>> {
        if !handle.access.permits_read() {
            return Err(Error::Denied);
        }
        self.open_length(handle)?;
        let sector = inode_sector
            .get_mut(..self.geometry.block_bytes() as usize)
            .ok_or(Error::ScratchSize)?;
        read_sector(self.device, self.geometry, handle.lba, sector)?;
        let inode = inode::Inode::parse(self.geometry, handle.lba, sector).map_err(Error::Inode)?;
        if inode.checksum() != handle.checksum || inode.metadata() != handle.inode {
            return Err(Error::OpenFileChanged);
        }
        file::read_at(
            self.device,
            &inode,
            handle.credentials,
            offset,
            output,
            transfer_sector,
            limit,
        )
        .map_err(Error::File)
    }

    fn resolve_path<'a>(
        &mut self,
        path: &str,
        credentials: Credentials,
        scratch: PathScratch<'a>,
        limits: &Limits,
    ) -> Result<Resolved<'a>, Error<D::Error>> {
        match self.resolve_node(path, credentials, scratch, limits, Kind::File)? {
            ResolvedNode::File(file) => Ok(file),
            ResolvedNode::Parent(_) => Err(Error::NotFile),
        }
    }

    pub(crate) fn open_parent_for_create(
        &mut self,
        parent: &str,
        credentials: Credentials,
        scratch: PathScratch<'_>,
        limits: Limits,
    ) -> Result<ParentGrant, Error<D::Error>> {
        match self.resolve_node(parent, credentials, scratch, &limits, Kind::Directory)? {
            ResolvedNode::Parent(grant) => Ok(grant),
            ResolvedNode::File(_) => Err(Error::NotDirectory),
        }
    }

    fn resolve_node<'a>(
        &mut self,
        path: &str,
        credentials: Credentials,
        scratch: PathScratch<'a>,
        limits: &Limits,
        terminal_kind: Kind,
    ) -> Result<ResolvedNode<'a>, Error<D::Error>> {
        let component_count = validate_path(path).ok_or(Error::InvalidPath)?;
        let mut directory = self.root.directory;
        if !directory.searchable(credentials) {
            return Err(Error::Denied);
        }
        let mut ancestors = [directory.inode; MAX_PATH_DEPTH];
        let mut directory_budget = limits.directory_blocks.get().min(MAX_DIRECTORY_BLOCKS);
        let mut first_leaf = 0;
        let root_leaves = self.root.directory_extents();
        let mut claimed_count = root_leaves.len();
        let PathScratch {
            extents,
            index,
            sector,
            inode: inode_sector,
        } = scratch;
        let root_extents = extents.get_mut(..claimed_count).ok_or(Error::ScratchSize)?;
        for (destination, extent) in root_extents.iter_mut().zip(root_leaves) {
            *destination = extent;
        }
        let inode_sector = inode_sector
            .get_mut(..self.geometry.block_bytes() as usize)
            .ok_or(Error::ScratchSize)?;

        let mut index_len = 0;
        for (depth, component) in path.split('/').enumerate() {
            let leaves = &extents[first_leaf..claimed_count];
            let entry = lookup(
                self.device,
                directory,
                leaves,
                &mut directory_budget,
                component,
                sector,
            )?;
            let final_component = depth + 1 == component_count;
            let required_kind = if final_component {
                terminal_kind
            } else {
                Kind::Directory
            };
            if entry.kind != required_kind {
                return Err(match required_kind {
                    Kind::File => Error::NotFile,
                    Kind::Directory => Error::NotDirectory,
                });
            }
            if ancestors[..=depth].contains(&entry.inode) {
                return Err(Error::DirectoryCycle);
            }
            if depth == 0 {
                index_len = self.load_path_index(index, sector, limits.index_blocks)?;
            }
            let index = &index[..index_len];
            let position = index
                .binary_search_by_key(&entry.inode, |record| record.unwrap().inode)
                .map_err(|_| Error::BadReference)?;
            let location = index[position].unwrap().metadata_lba;
            read_sector(self.device, self.geometry, location, inode_sector)?;

            if final_component && entry.kind == Kind::File {
                let inode = inode::Inode::parse(self.geometry, location, inode_sector)
                    .map_err(Error::Inode)?;
                if inode.metadata().inode != entry.inode
                    || inode.extents().any(|extent| {
                        self.path_range_overlaps(extent, &extents[..claimed_count], index)
                    })
                {
                    return Err(Error::BadReference);
                }
                return Ok(ResolvedNode::File(Resolved {
                    lba: location,
                    inode,
                    transfer_sector: sector,
                }));
            }

            let child = volume::child::Child::parse(self.geometry, location, inode_sector)
                .map_err(Error::DirectoryInode)?;
            if child.metadata.directory.inode != entry.inode
                || child.metadata.parent != directory.inode
            {
                return Err(Error::BadReference);
            }
            directory = child.metadata.directory;
            if final_component {
                if !directory.modifiable(credentials) {
                    return Err(Error::Denied);
                }
                let leaf = single_leaf(child.leaf_extents()).ok_or(Error::Budget)?;
                if let Some(lba) = leaf {
                    if directory_budget == 0 {
                        return Err(Error::Budget);
                    }
                    if self.path_range_overlaps(
                        Extent {
                            start: lba,
                            end: lba + 1,
                        },
                        &extents[..claimed_count],
                        index,
                    ) {
                        return Err(Error::BadReference);
                    }
                }
                return Ok(ResolvedNode::Parent(ParentGrant {
                    checkpoint: self.checkpoint,
                    geometry: self.geometry,
                    credentials,
                    lba: location,
                    metadata: child.metadata,
                    leaf,
                }));
            }
            if !directory.searchable(credentials) {
                return Err(Error::Denied);
            }
            let (claimed, available) = extents.split_at_mut(claimed_count);
            let leaves = child.leaf_extents();
            let next = available
                .get_mut(..leaves.len())
                .ok_or(Error::ScratchSize)?;
            for (destination, extent) in next.iter_mut().zip(leaves) {
                if self.path_range_overlaps(extent, claimed, index) {
                    return Err(Error::BadReference);
                }
                *destination = extent;
            }
            ancestors[depth + 1] = directory.inode;
            first_leaf = claimed_count;
            claimed_count += next.len();
        }
        Err(Error::InvalidPath)
    }

    fn load_path_index(
        &mut self,
        records: &mut [Option<inode_index::Entry>],
        sector: &mut [u8],
        budget: NonZeroU32,
    ) -> Result<usize, Error<D::Error>> {
        let mut previous = None;
        let mut remaining = budget.get().min(MAX_INDEX_BLOCKS);
        let mut used = 0;
        for lba in self
            .root
            .index_extents()
            .flat_map(|extent| extent.start..extent.end)
        {
            remaining = remaining.checked_sub(1).ok_or(Error::Budget)?;
            read_sector(self.device, self.geometry, lba, sector)?;
            let page =
                inode_index::Index::parse(self.geometry, lba, sector).map_err(Error::Index)?;
            for record in page.entries() {
                if previous.is_some_and(|prior| prior >= record.inode) {
                    return Err(Error::IndexOrder);
                }
                if record.inode == self.root.directory.inode
                    || self.overlaps_structure(Extent {
                        start: record.metadata_lba,
                        end: record.metadata_lba + 1,
                    })
                {
                    return Err(Error::BadReference);
                }
                if used == MAX_INDEX_ENTRIES {
                    return Err(Error::Budget);
                }
                *records.get_mut(used).ok_or(Error::ScratchSize)? = Some(record);
                used += 1;
                previous = Some(record.inode);
            }
        }
        // The populated prefix contains only initialized entries. Check
        // duplicate physical locations across all pages, then restore ID order.
        let selected = &mut records[..used];
        selected.sort_unstable_by_key(|record| record.unwrap().metadata_lba);
        if selected
            .windows(2)
            .any(|pair| pair[0].unwrap().metadata_lba == pair[1].unwrap().metadata_lba)
        {
            return Err(Error::BadReference);
        }
        selected.sort_unstable_by_key(|record| record.unwrap().inode);
        Ok(used)
    }

    fn path_range_overlaps(
        &self,
        extent: Extent,
        claimed: &[Extent],
        index: &[Option<inode_index::Entry>],
    ) -> bool {
        self.overlaps_structure(extent)
            || claimed
                .iter()
                .any(|part| extent.start < part.end && part.start < extent.end)
            || index
                .iter()
                .any(|record| (extent.start..extent.end).contains(&record.unwrap().metadata_lba))
    }
}

pub(crate) fn validate_path(path: &str) -> Option<usize> {
    let max_bytes = usize::from(u8::MAX) * MAX_PATH_DEPTH + MAX_PATH_DEPTH - 1;
    if path.len() > max_bytes {
        return None;
    }
    let mut depth = 0;
    for component in path.split('/') {
        depth += 1;
        if depth > MAX_PATH_DEPTH || validate_name(component).is_err() {
            return None;
        }
    }
    Some(depth)
}

fn lookup<D: BlockDevice>(
    device: &mut D,
    directory: volume::RootDirectory,
    leaves: &[Extent],
    remaining: &mut u32,
    name: &str,
    sector: &mut [u8],
) -> Result<directory_read::InodeRef, Error<D::Error>> {
    let blocks = leaves
        .iter()
        .try_fold(0_u32, |total, extent| {
            total.checked_add(u32::try_from(extent.end - extent.start).ok()?)
        })
        .ok_or(Error::Budget)?;
    *remaining = remaining.checked_sub(blocks).ok_or(Error::Budget)?;
    // An empty directory needs no reads and has no entries.
    let budget = NonZeroU32::new(blocks).ok_or(Error::Missing)?;
    directory_read::lookup(device, directory.inode, leaves, budget, name, sector)
        .map_err(Error::Directory)?
        .ok_or(Error::Missing)
}

#[cfg(test)]
mod tests;
