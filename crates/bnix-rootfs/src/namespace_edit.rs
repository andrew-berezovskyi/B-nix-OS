//! Copy-on-write edits for one shallow, single-leaf regular-file namespace.

use bnix_gpt::{Geometry, block::BlockDevice};
use bnix_initramfs::crc32;
use core::num::NonZeroU64;

use crate::{
    RecoveryError,
    commit::{self, Committed, WritableBlockDevice},
    directory::{self, Directory, Entry, Kind},
    file::Credentials,
    inode_index::{self, Index},
    inventory::{self, DirectoryJob, Node},
    recover,
    space::{self, Extent},
    volume::{self, Root},
};

pub enum Change<'a> {
    Rename(&'a str),
    Unlink,
}

pub struct Request<'a> {
    pub volume: [u8; 16],
    pub generation: NonZeroU64,
    pub credentials: Credentials,
    pub name: &'a str,
    pub inode: NonZeroU64,
    pub change: Change<'a>,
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
    NotFile,
    Layout,
    Geometry,
    Scratch,
    RootChecksum,
    Full,
    Recovery(RecoveryError<E>),
    Root(volume::Error),
    Directory(directory::Error),
    Index(inode_index::Error),
    Inventory(inventory::Error<E>),
    Space(space::Error),
    Read { lba: u64, error: E },
    ShortRead { lba: u64, actual: usize },
    UncertainWrite { lba: u64, error: E },
    UncertainShortWrite { lba: u64, actual: usize },
    Publish(commit::Error<E>),
}

#[derive(Debug, Eq, PartialEq)]
pub enum Outcome {
    Committed(Committed),
    Unchanged,
}

/// Modify the root's single directory and index leaves. The caller owns
/// exclusive device access and supplies sorted ranges pinned by open snapshots.
/// Both existing trees must pass the bounded inventory before any write. The
/// same call reserves, stages and publishes a new root. Reopen and recover
/// before retrying any uncertain write or publication error.
pub fn apply<D: WritableBlockDevice>(
    device: &mut D,
    request: Request<'_>,
    pinned: &[Extent],
    scratch: Scratch<'_>,
    inventory_budget: u32,
) -> Result<Outcome, Error<D::Error>> {
    directory::validate_name(request.name).map_err(|_| Error::BadName)?;
    if let Change::Rename(name) = request.change {
        directory::validate_name(name).map_err(|_| Error::BadName)?;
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
    if checkpoint.volume != request.volume || checkpoint.generation != request.generation {
        return Err(Error::Stale);
    }
    let previous = recovered.other.map_err(|_| Error::AlternateUnverified)?;
    read(device, checkpoint.root_lba, root_sector)?;
    if crc32(root_sector) != checkpoint.root_checksum {
        return Err(Error::RootChecksum);
    }
    let root = Root::parse(geometry, checkpoint.root_lba, root_sector).map_err(Error::Root)?;
    let directory = root.directory;
    if !directory.modifiable(request.credentials) {
        return Err(Error::Denied);
    }
    let leaf = single_block(root.directory_extents()).ok_or(Error::Layout)?;
    let index = single_block(root.index_extents()).ok_or(Error::Layout)?;

    read(device, leaf, leaf_sector)?;
    let entries = Directory::parse(leaf_sector).map_err(Error::Directory)?;
    if entries.owner() != directory.inode {
        return Err(Error::Layout);
    }
    let target = entries.lookup(request.name).ok_or(Error::Missing)?;
    let target_inode = target.inode;
    if target.inode != request.inode {
        return Err(Error::Stale);
    }
    if target.kind != Kind::File {
        return Err(Error::NotFile);
    }
    match request.change {
        Change::Rename(name) if name == target.name => return Ok(Outcome::Unchanged),
        Change::Rename(name) if entries.lookup(name).is_some() => return Err(Error::Exists),
        _ => {}
    }
    if checkpoint.generation.get() == u64::MAX {
        return Err(Error::Publish(commit::Error::GenerationExhausted));
    }

    let remaining = entries.entries().filter(|entry| entry.name != target.name);
    match request.change {
        Change::Rename(name) => {
            let earlier = remaining.clone().take_while(|entry| entry.name < name);
            let later = remaining.skip_while(|entry| entry.name < name);
            let renamed = Entry { name, ..target };
            directory::encode_entries(
                directory.inode,
                earlier.chain(core::iter::once(renamed)).chain(later),
                new_leaf,
            )
        }
        Change::Unlink => directory::encode_entries(directory.inode, remaining, new_leaf),
    }
    .map_err(Error::Directory)?;

    let mut scan = |root, peer, claims| {
        inventory::scan(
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
        )
        .map(|summary| summary.extent_count)
        .map_err(Error::Inventory)
    };
    let active_claims = scan(checkpoint, previous, scratch.current_claims)?;
    let previous_claims = scan(previous, checkpoint, scratch.previous_claims)?;
    let unlink = matches!(request.change, Change::Unlink);
    let blocks = NonZeroU64::new(if unlink { 3 } else { 2 }).unwrap();
    let allocated = space::find_free(
        geometry,
        blocks,
        &scratch.current_claims[..active_claims],
        &scratch.previous_claims[..previous_claims],
        pinned,
    )
    .map_err(|error| match error {
        space::Error::NoSpace => Error::Full,
        _ => Error::Space(error),
    })?;
    let new_index_lba = if unlink { allocated.start + 1 } else { index };
    let new_root_lba = allocated.end - 1;
    if unlink {
        read(device, index, index_sector)?;
        let old = Index::parse(geometry, index, index_sector).map_err(Error::Index)?;
        inode_index::encode_entries(
            geometry,
            new_index_lba,
            old.entries().filter(|entry| entry.inode != target_inode),
            new_index,
        )
        .map_err(Error::Index)?;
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

    stage(device, geometry, allocated.start, new_leaf)?;
    if unlink {
        stage(device, geometry, new_index_lba, new_index)?;
    }
    commit::publish(device, new_root_lba, root_sector, transfer)
        .map(Outcome::Committed)
        .map_err(Error::Publish)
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
