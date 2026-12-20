//! Bounded copy-on-write writes to an existing shallow regular file.

use bnix_gpt::{Geometry, block::BlockDevice};
use core::num::{NonZeroU32, NonZeroU64};

use crate::{
    RecoveryError,
    commit::{self, Committed, WritableBlockDevice},
    directory::{self, Directory, Kind},
    file::{self, Credentials},
    inode::{self, Inode},
    inode_index::{self, Index},
    inventory::{self, DirectoryJob, Node},
    recover,
    replacement::{self, OccupiedGeneration, Plan, Snapshot},
    root_checksum,
    space::Extent,
    volume::{self, Root},
};

pub struct Request<'a> {
    pub volume: [u8; 16],
    pub generation: NonZeroU64,
    pub credentials: Credentials,
    pub name: &'a str,
    pub inode: NonZeroU64,
    pub offset: u64,
    pub bytes: &'a [u8],
}

/// All buffers belong exclusively to the trusted filesystem owner. In
/// particular, payload, transfer and stage must be kernel-owned, never a
/// user mapping. A write-only caller may not access preserved old bytes.
pub struct Scratch<'a> {
    pub nodes: &'a mut [Node],
    pub jobs: &'a mut [DirectoryJob],
    pub current_claims: &'a mut [Extent],
    pub previous_claims: &'a mut [Extent],
    pub root: &'a mut [u8],
    pub leaf: &'a mut [u8],
    pub index: &'a mut [u8],
    pub inode: &'a mut [u8],
    pub new_index: &'a mut [u8],
    pub transfer: &'a mut [u8],
    /// Two complete logical sectors for the existing replacement stage.
    pub stage: &'a mut [u8],
    /// The entire new logical file, bounded by the replacement plan limit.
    pub payload: &'a mut [u8],
}

#[derive(Debug, Eq, PartialEq)]
pub enum Error<E> {
    BadName,
    Missing,
    NotFile,
    Denied,
    Stale,
    AlternateUnverified,
    Layout,
    Geometry,
    OffsetOverflow,
    Scratch,
    Full,
    TooLarge,
    RootChecksum,
    Recovery(RecoveryError<E>),
    Root(volume::Error),
    Directory(directory::Error),
    Index(inode_index::Error),
    Inode(inode::Error),
    Inventory(inventory::Error<E>),
    Plan(replacement::PlanError),
    Read { lba: u64, error: E },
    ShortRead { lba: u64, actual: usize },
    OldPayload(file::Error<E>),
    OldPayloadLength,
    Stage(replacement::StageError<E>),
    UncertainStagedIdentity,
    UncertainGeometry,
    UncertainIndexWrite { lba: u64, error: E },
    UncertainIndexTransfer { lba: u64, actual: usize },
    Publish(commit::Error<E>),
}

#[derive(Debug, Eq, PartialEq)]
pub enum Outcome {
    Unchanged {
        length: u64,
    },
    Committed {
        commit: Committed,
        bytes: usize,
        length: u64,
    },
}

/// Preserve the unchanged prefix/suffix and zero-fill a dense extension.
///
/// The caller serializes the writable device and maintains the complete pins
/// of open snapshots and other reservations. Both checkpoint inventories
/// are validated before mutation. No success is returned before both ordered
/// flushes complete. An uncertain stage/index/publication requires recovery
/// before reuse or retry. The bounded replacement planner permits at most
/// 128 data blocks; this slice modifies existing files in a single-leaf root.
///
/// An empty authorized write leaves the length unchanged even beyond EOF.
/// Nonempty identical writes still publish, so a write-only caller cannot
/// infer old contents from an unchanged result. Private byte scratch is
/// cleared after every data-attempt result, including uncertain failures.
pub fn write_at<D: WritableBlockDevice>(
    device: &mut D,
    request: Request<'_>,
    pinned: &[Extent],
    scratch: Scratch<'_>,
    inventory_budget: u32,
    max_blocks_per_transfer: NonZeroU32,
) -> Result<Outcome, Error<D::Error>> {
    directory::validate_name(request.name).map_err(|_| Error::BadName)?;
    let count = u64::try_from(request.bytes.len()).map_err(|_| Error::OffsetOverflow)?;
    let end = request
        .offset
        .checked_add(count)
        .ok_or(Error::OffsetOverflow)?;
    let geometry = device.geometry();
    let width = geometry.block_bytes() as usize;
    let root_sector = sector(scratch.root, width)?;
    let leaf_sector = sector(scratch.leaf, width)?;
    let index_sector = sector(scratch.index, width)?;
    let inode_sector = sector(scratch.inode, width)?;
    let state = recover(device, root_sector).map_err(Error::Recovery)?;
    let checkpoint = state.checkpoint;
    if checkpoint.volume != request.volume || checkpoint.generation != request.generation {
        return Err(Error::Stale);
    }
    let previous = state.other.map_err(|_| Error::AlternateUnverified)?;
    read_sector(device, geometry, checkpoint.root_lba, root_sector)?;
    if root_checksum(root_sector) != checkpoint.root_checksum {
        return Err(Error::RootChecksum);
    }
    let root = Root::parse(geometry, checkpoint.root_lba, root_sector).map_err(Error::Root)?;
    let directory = root.directory;
    if !directory.searchable(request.credentials) {
        return Err(Error::Denied);
    }
    let leaf = single_block(root.directory_extents()).ok_or(Error::Layout)?;
    let index = single_block(root.index_extents()).ok_or(Error::Layout)?;
    read_sector(device, geometry, leaf, leaf_sector)?;
    let entries = Directory::parse(leaf_sector).map_err(Error::Directory)?;
    if entries.owner() != directory.inode {
        return Err(Error::Layout);
    }
    let target = entries.lookup(request.name).ok_or(Error::Missing)?;
    if target.inode != request.inode {
        return Err(Error::Stale);
    }
    if target.kind != Kind::File {
        return Err(Error::NotFile);
    }
    read_sector(device, geometry, index, index_sector)?;
    let old_index = Index::parse(geometry, index, index_sector).map_err(Error::Index)?;
    let location = old_index.lookup(request.inode).ok_or(Error::Layout)?;
    read_sector(device, geometry, location, inode_sector)?;
    let old_inode = Inode::parse(geometry, location, inode_sector).map_err(Error::Inode)?;
    let metadata = old_inode.metadata();
    let old_checksum = old_inode.checksum();
    if metadata.inode != request.inode {
        return Err(Error::Layout);
    }
    if !file::may_write(metadata, request.credentials) {
        return Err(Error::Denied);
    }
    if count == 0 {
        return Ok(Outcome::Unchanged {
            length: metadata.len_bytes,
        });
    }
    let length = metadata.len_bytes.max(end);
    let new_index = sector(scratch.new_index, width)?;
    let transfer = sector(scratch.transfer, width)?;
    let stage = scratch.stage.get_mut(..2 * width).ok_or(Error::Scratch)?;

    let mut scan = |selected, peer, claims| {
        inventory::scan(
            device,
            selected,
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
    let current_count = scan(checkpoint, previous, scratch.current_claims)?;
    let previous_count = scan(previous, checkpoint, scratch.previous_claims)?;
    let plan = Plan::new(
        geometry,
        Snapshot {
            current_slot: state.slot,
            current: OccupiedGeneration {
                checkpoint,
                reachable: &scratch.current_claims[..current_count],
            },
            previous: OccupiedGeneration {
                checkpoint: previous,
                reachable: &scratch.previous_claims[..previous_count],
            },
            pinned,
        },
        inode::Metadata {
            len_bytes: length,
            ..metadata
        },
    )
    .map_err(|error| match error {
        replacement::PlanError::Full => Error::Full,
        replacement::PlanError::FileTooLarge => Error::TooLarge,
        _ => Error::Plan(error),
    })?;
    let placement = plan.placement();
    let length_usize = usize::try_from(length).map_err(|_| Error::TooLarge)?;
    let old_length = usize::try_from(metadata.len_bytes).map_err(|_| Error::TooLarge)?;
    let offset = usize::try_from(request.offset).map_err(|_| Error::TooLarge)?;
    let payload = scratch
        .payload
        .get_mut(..length_usize)
        .ok_or(Error::Scratch)?;

    // Finalize the new metadata and revalidate the exact old file before any
    // byte reaches the device. The exclusive snapshot remains borrowed.
    read_sector(device, geometry, index, index_sector)?;
    let old_index = Index::parse(geometry, index, index_sector).map_err(Error::Index)?;
    if old_index.lookup(request.inode) != Some(location) {
        return Err(Error::Stale);
    }
    inode_index::encode_entries(
        geometry,
        placement.index_lba,
        old_index.entries().map(|entry| {
            if entry.inode == request.inode {
                inode_index::Entry {
                    metadata_lba: placement.inode_lba,
                    ..entry
                }
            } else {
                entry
            }
        }),
        new_index,
    )
    .map_err(Error::Index)?;
    volume::encode(
        geometry,
        placement.root_lba,
        directory,
        &[one_block(leaf)],
        &[one_block(placement.index_lba)],
        root_sector,
    )
    .map_err(Error::Root)?;
    read_sector(device, geometry, location, inode_sector)?;
    let old_inode = Inode::parse(geometry, location, inode_sector).map_err(Error::Inode)?;
    if old_inode.metadata() != metadata || old_inode.checksum() != old_checksum {
        return Err(Error::Stale);
    }

    let result = (|| {
        // Reconstruct the full old payload inside private writer scratch even
        // when the caller has write permission but no read permission.
        payload.fill(0);
        let old_read = file::read_at_authorized(
            device,
            &old_inode,
            0,
            &mut payload[..old_length],
            transfer,
            max_blocks_per_transfer,
        )
        .map_err(Error::OldPayload)?;
        if old_read != old_length {
            return Err(Error::OldPayloadLength);
        }
        payload[offset..offset + request.bytes.len()].copy_from_slice(request.bytes);
        let staged = plan.stage(device, payload, stage).map_err(Error::Stage)?;
        if staged.placement() != placement || staged.inactive_slot() != (state.slot ^ 1) {
            return Err(Error::UncertainStagedIdentity);
        }
        if device.geometry() != geometry {
            return Err(Error::UncertainGeometry);
        }
        let written = device
            .write_block(placement.index_lba, new_index)
            .map_err(|error| Error::UncertainIndexWrite {
                lba: placement.index_lba,
                error,
            })?;
        if written != width {
            return Err(Error::UncertainIndexTransfer {
                lba: placement.index_lba,
                actual: written,
            });
        }
        let commit = commit::publish(device, placement.root_lba, root_sector, transfer)
            .map_err(Error::Publish)?;
        Ok(Outcome::Committed {
            commit,
            bytes: request.bytes.len(),
            length,
        })
    })();
    payload.fill(0);
    transfer.fill(0);
    stage.fill(0);
    result
}

fn single_block(mut extents: impl ExactSizeIterator<Item = Extent>) -> Option<u64> {
    if extents.len() != 1 {
        return None;
    }
    let extent = extents.next()?;
    (extent.end - extent.start == 1).then_some(extent.start)
}

fn one_block(start: u64) -> Extent {
    Extent {
        start,
        end: start + 1,
    }
}

fn sector<E>(scratch: &mut [u8], width: usize) -> Result<&mut [u8], Error<E>> {
    scratch.get_mut(..width).ok_or(Error::Scratch)
}

fn read_sector<D: BlockDevice>(
    device: &mut D,
    geometry: Geometry,
    lba: u64,
    sector: &mut [u8],
) -> Result<(), Error<D::Error>> {
    if device.geometry() != geometry {
        return Err(Error::Geometry);
    }
    let actual = device
        .read_blocks(lba..lba + 1, sector)
        .map_err(|error| Error::Read { lba, error })?;
    if actual != sector.len() {
        return Err(Error::ShortRead { lba, actual });
    }
    if device.geometry() != geometry {
        return Err(Error::Geometry);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
