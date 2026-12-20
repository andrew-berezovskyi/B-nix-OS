//! Resolve and read a regular file through validated root metadata.

use bnix_gpt::{Geometry, block::BlockDevice};
use core::num::{NonZeroU32, NonZeroU64};

use crate::{
    Checkpoint, RecoveryError,
    directory::Kind,
    directory_read,
    file::{self, Credentials},
    inode, inode_index, recover, root_checksum,
    space::Extent,
    volume,
};

mod path;
pub use path::{MAX_PATH_DEPTH, OpenFile, PathRequest, PathScratch};
pub(crate) use path::{ParentGrant, validate_path};

#[derive(Debug, Eq, PartialEq)]
pub enum Error<E> {
    Recovery(RecoveryError<E>),
    VolumeMismatch,
    RootChanged,
    OpenFileChanged,
    Volume(volume::Error),
    Directory(directory_read::Error<E>),
    Index(inode_index::Error),
    Inode(inode::Error),
    File(file::Error<E>),
    Read {
        lba: u64,
        error: E,
    },
    TransferLength {
        lba: u64,
        expected: usize,
        actual: usize,
    },
    ScratchSize,
    GeometryChanged,
    Denied,
    Missing,
    NotFile,
    NotDirectory,
    InvalidPath,
    DirectoryInode(volume::Error),
    DirectoryCycle,
    IndexOrder,
    BadReference,
    Budget,
}

pub struct Limits {
    pub directory_blocks: NonZeroU32,
    pub index_blocks: NonZeroU32,
    pub data_transfer: NonZeroU32,
}

pub struct Request<'a> {
    pub credentials: Credentials,
    pub name: &'a str,
    pub offset: u64,
}

pub struct Scratch<'a> {
    pub extents: &'a mut [Extent],
    pub sector: &'a mut [u8],
    pub inode: &'a mut [u8],
}

pub struct Reader<'device, 'root, D> {
    device: &'device mut D,
    geometry: Geometry,
    checkpoint: Checkpoint,
    previous_root: Option<u64>,
    root: volume::Root<'root>,
}

impl<'device, 'root, D: BlockDevice> Reader<'device, 'root, D> {
    /// Validate the selected checkpoint, expected volume and root descriptor.
    /// The underlying device must represent a stable read-only snapshot.
    pub fn open(
        device: &'device mut D,
        expected_volume: [u8; 16],
        root_sector: &'root mut [u8],
    ) -> Result<Self, Error<D::Error>> {
        let geometry = device.geometry();
        let sector = root_sector
            .get_mut(..geometry.block_bytes() as usize)
            .ok_or(Error::ScratchSize)?;
        let recovered = recover(device, sector).map_err(Error::Recovery)?;
        Self::open_recovered(device, geometry, expected_volume, root_sector, recovered)
    }

    pub(crate) fn open_recovered(
        device: &'device mut D,
        geometry: Geometry,
        expected_volume: [u8; 16],
        root_sector: &'root mut [u8],
        recovered: crate::Recovered<D::Error>,
    ) -> Result<Self, Error<D::Error>> {
        let sector = root_sector
            .get_mut(..geometry.block_bytes() as usize)
            .ok_or(Error::ScratchSize)?;
        let checkpoint = recovered.checkpoint;
        let previous_root = recovered.other.ok().map(|other| other.root_lba);
        if checkpoint.volume != expected_volume {
            return Err(Error::VolumeMismatch);
        }
        read_sector(device, geometry, checkpoint.root_lba, sector)?;
        if root_checksum(sector) != checkpoint.root_checksum {
            return Err(Error::RootChanged);
        }
        let root =
            volume::Root::parse(geometry, checkpoint.root_lba, sector).map_err(Error::Volume)?;
        if previous_root.is_some_and(|previous| {
            root.directory_extents()
                .chain(root.index_extents())
                .any(|extent| (extent.start..extent.end).contains(&previous))
        }) {
            return Err(Error::BadReference);
        }
        Ok(Self {
            device,
            geometry,
            checkpoint,
            previous_root,
            root,
        })
    }

    pub fn checkpoint(&self) -> Checkpoint {
        self.checkpoint
    }

    /// Read one file in the root directory. Discard output after an error.
    pub fn read_file(
        &mut self,
        request: Request<'_>,
        output: &mut [u8],
        scratch: Scratch<'_>,
        limits: Limits,
    ) -> Result<usize, Error<D::Error>> {
        if !self.root.directory.searchable(request.credentials) {
            return Err(Error::Denied);
        }
        let leaves = self.root.directory_extents();
        let extents = scratch
            .extents
            .get_mut(..leaves.len())
            .ok_or(Error::ScratchSize)?;
        for (slot, extent) in extents.iter_mut().zip(leaves) {
            *slot = extent;
        }
        let entry = directory_read::lookup(
            self.device,
            self.root.directory.inode,
            extents,
            limits.directory_blocks,
            request.name,
            scratch.sector,
        )
        .map_err(Error::Directory)?
        .ok_or(Error::Missing)?;
        if entry.kind != Kind::File {
            return Err(Error::NotFile);
        }
        let location = self.inode_location(entry.inode, scratch.sector, limits.index_blocks)?;
        if self.overlaps_structure(Extent {
            start: location,
            end: location + 1,
        }) {
            return Err(Error::BadReference);
        }
        let inode_sector = scratch
            .inode
            .get_mut(..self.geometry.block_bytes() as usize)
            .ok_or(Error::ScratchSize)?;
        read_sector(self.device, self.geometry, location, inode_sector)?;
        let inode =
            inode::Inode::parse(self.geometry, location, inode_sector).map_err(Error::Inode)?;
        if inode.metadata().inode != entry.inode
            || inode
                .extents()
                .any(|extent| self.overlaps_structure(extent))
        {
            return Err(Error::BadReference);
        }
        file::read_at(
            self.device,
            &inode,
            request.credentials,
            request.offset,
            output,
            scratch.sector,
            limits.data_transfer,
        )
        .map_err(Error::File)
    }

    fn inode_location(
        &mut self,
        inode: NonZeroU64,
        scratch: &mut [u8],
        budget: NonZeroU32,
    ) -> Result<u64, Error<D::Error>> {
        let sector = scratch
            .get_mut(..self.geometry.block_bytes() as usize)
            .ok_or(Error::ScratchSize)?;
        let mut previous = None;
        let mut location = None;
        let mut remaining = budget.get();
        for lba in self
            .root
            .index_extents()
            .flat_map(|extent| extent.start..extent.end)
        {
            remaining = remaining.checked_sub(1).ok_or(Error::Budget)?;
            read_sector(self.device, self.geometry, lba, sector)?;
            let index =
                inode_index::Index::parse(self.geometry, lba, sector).map_err(Error::Index)?;
            if let Some((first, last)) = index.bounds() {
                if previous.is_some_and(|prior| prior >= first) {
                    return Err(Error::IndexOrder);
                }
                previous = Some(last);
            }
            if let Some(found) = index.lookup(inode) {
                location = Some(found);
            }
        }
        location.ok_or(Error::Missing)
    }

    fn overlaps_structure(&self, data: Extent) -> bool {
        let range = data.start..data.end;
        range.contains(&self.checkpoint.root_lba)
            || self.previous_root.is_some_and(|root| range.contains(&root))
            || self
                .root
                .directory_extents()
                .chain(self.root.index_extents())
                .any(|metadata| data.start < metadata.end && metadata.start < data.end)
    }
}

fn read_sector<D: BlockDevice>(
    device: &mut D,
    geometry: Geometry,
    lba: u64,
    sector: &mut [u8],
) -> Result<(), Error<D::Error>> {
    if device.geometry() != geometry {
        return Err(Error::GeometryChanged);
    }
    let actual = device
        .read_blocks(lba..lba + 1, sector)
        .map_err(|error| Error::Read { lba, error })?;
    if actual != sector.len() {
        return Err(Error::TransferLength {
            lba,
            expected: sector.len(),
            actual,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
