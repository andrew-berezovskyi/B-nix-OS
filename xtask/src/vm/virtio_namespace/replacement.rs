//! Expected disk bytes for the healthy replacement and reservation controls.

use std::path::Path;

use bnix_gpt::Geometry;
use bnix_rootfs::{
    directory::{self, Entry, Kind},
    inode::{self, Metadata},
    inode_index::{self, Entry as IndexEntry},
    space::Extent,
    volume::{self, RootDirectory},
};

use super::{FIRST, Result, checkpoint, geometry, guid, id, partition_image, sector};
use crate::vm::virtio_write::Disk;

const LAST: u64 = 255;
const VOLUME: [u8; 16] = guid(0x38, 3);

#[derive(Clone, Copy)]
pub(crate) enum Phase {
    Commit,
    Reopen,
    Full,
}

impl Phase {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Commit => "commit",
            Self::Reopen => "reopen",
            Self::Full => "full",
        }
    }

    pub(crate) fn readonly(self) -> bool {
        !matches!(self, Self::Commit)
    }
}

pub(crate) fn create_disk(output: &Path, full: bool) -> Result<Disk> {
    let geometry = geometry(LAST);
    let original = original_image(geometry)?;
    let mut committed = original.clone();
    if !full {
        encode_tree(
            &mut committed,
            geometry,
            Tree {
                root: 18,
                dir: 9,
                index: 17,
                inode: 16,
                data: 14,
            },
            700,
        )?;
        write_payload(&mut committed, 14, 700, 41, 0xa9);
        checkpoint(&mut committed, geometry, VOLUME, 0, 13, 18)?;
    }
    Disk::create_with_images(output, &original, committed)
}

pub(super) fn original_image(geometry: Geometry) -> Result<Vec<u8>> {
    original_image_for(geometry, 0x38, LAST)
}

pub(super) fn original_image_for(geometry: Geometry, tag: u8, last: u64) -> Result<Vec<u8>> {
    let mut original = partition_image(tag, last);
    for (root, file, step, offset) in [(2, 6, 11, 0x65), (8, 12, 17, 0x42)] {
        encode_tree(
            &mut original,
            geometry,
            Tree {
                root,
                dir: root + 1,
                index: root + 2,
                inode: root + 3,
                data: file,
            },
            600,
        )?;
        write_payload(&mut original, file, 600, step, offset);
    }
    checkpoint(&mut original, geometry, guid(tag, 3), 0, 7, 2)?;
    checkpoint(&mut original, geometry, guid(tag, 3), 1, 12, 8)?;
    Ok(original)
}

struct Tree {
    root: u64,
    dir: u64,
    index: u64,
    inode: u64,
    data: u64,
}

fn encode_tree(disk: &mut [u8], geometry: Geometry, tree: Tree, length: u64) -> Result {
    let file = id(9);
    let directory = id(1);
    volume::encode(
        geometry,
        tree.root,
        RootDirectory {
            inode: directory,
            uid: 1001,
            gid: 2002,
            mode: 0o750,
        },
        &[extent(tree.dir, 1)],
        &[extent(tree.index, 1)],
        sector(disk, tree.root),
    )
    .map_err(|error| format!("replacement root fixture: {error:?}"))?;
    directory::encode(
        directory,
        &[Entry {
            inode: file,
            name: "report",
            kind: Kind::File,
        }],
        sector(disk, tree.dir),
    )
    .map_err(|error| format!("replacement directory fixture: {error:?}"))?;
    inode_index::encode(
        geometry,
        tree.index,
        &[IndexEntry {
            inode: file,
            metadata_lba: tree.inode,
        }],
        sector(disk, tree.index),
    )
    .map_err(|error| format!("replacement index fixture: {error:?}"))?;
    inode::encode(
        geometry,
        tree.inode,
        Metadata {
            inode: file,
            len_bytes: length,
            uid: 1001,
            gid: 2002,
            mode: 0o640,
        },
        &[extent(tree.data, 2)],
        sector(disk, tree.inode),
    )
    .map_err(|error| format!("replacement inode fixture: {error:?}"))?;
    Ok(())
}

fn extent(start: u64, size: u64) -> Extent {
    Extent {
        start,
        end: start + size,
    }
}

fn write_payload(disk: &mut [u8], lba: u64, length: usize, step: u8, offset: u8) {
    let start = (FIRST + lba) as usize * super::SECTOR;
    for (index, byte) in disk[start..start + length].iter_mut().enumerate() {
        *byte = (index as u8).wrapping_mul(step).wrapping_add(offset);
    }
}

pub(crate) fn check(lines: &[&str], exceptions: &[&str], phase: Phase) -> Result {
    let selected = "slot=0 generation=13 root_lba=18 previous_generation=12 previous_root=8 bytes=700 old_trees_match=1 file_match=1";
    let outcome = match phase {
        Phase::Commit => format!("{selected} writes=6 flushes=2 order=data-inode-index-root-flush-checkpoint-flush"),
        Phase::Reopen => selected.to_owned(),
        Phase::Full => "slot=1 generation=12 root_lba=8 previous_generation=7 previous_root=2 old_trees_match=1 outcome=full writes=0 flushes=0 pins=1".to_owned(),
    };
    super::verdict(
        lines,
        exceptions,
        "BNIX_VIRTIO_REPLACEMENT ",
        &format!(
            "phase={} partition=1 first={FIRST} last={LAST} {outcome}",
            phase.name()
        ),
    )
}
