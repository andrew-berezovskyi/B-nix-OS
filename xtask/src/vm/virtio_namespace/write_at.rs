//! Independent complete-image expectations for native write-at fixtures.

use std::path::Path;

use bnix_rootfs::{
    inode::{self, Metadata},
    inode_index::{self, Entry},
    space::Extent,
    volume::{self, RootDirectory},
};

use super::{Result, checkpoint, geometry, guid, id, replacement::original_image, sector};
use crate::vm::virtio_write::Disk;

#[derive(Clone, Copy)]
pub(crate) enum Operation {
    Partial,
    Gap,
}

impl Operation {
    pub(crate) fn directory(self) -> &'static str {
        match self {
            Self::Partial => "virtio-write-at-partial",
            Self::Gap => "virtio-write-at-gap",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Phase {
    pub operation: Operation,
    pub reopen: bool,
}

impl Phase {
    pub(crate) fn name(self) -> &'static str {
        match (self.operation, self.reopen) {
            (Operation::Partial, false) => "partial",
            (Operation::Partial, true) => "partial-reopen",
            (Operation::Gap, false) => "gap",
            (Operation::Gap, true) => "gap-reopen",
        }
    }
}

pub(crate) fn create_disk(output: &Path, operation: Operation) -> Result<Disk> {
    let geometry = geometry(255);
    let original = original_image(geometry)?;
    let mut committed = original.clone();
    let mut payload: Vec<u8> = (0..600)
        .map(|i| (i as u8).wrapping_mul(17).wrapping_add(0x42))
        .collect();
    let (inode, index, root) = match operation {
        Operation::Partial => {
            payload[509..519].copy_from_slice(b"BNIX-RANGE");
            (16, 17, 18)
        }
        Operation::Gap => {
            payload.resize(1025, 0);
            payload.extend_from_slice(b"GAP!");
            (17, 18, 19)
        }
    };
    for (offset, bytes) in payload.chunks(super::SECTOR).enumerate() {
        let data = sector(&mut committed, 14 + offset as u64);
        data.fill(0);
        data[..bytes.len()].copy_from_slice(bytes);
    }
    inode::encode(
        geometry,
        inode,
        Metadata {
            inode: id(9),
            len_bytes: payload.len() as u64,
            uid: 1001,
            gid: 2002,
            mode: 0o640,
        },
        &[Extent {
            start: 14,
            end: inode,
        }],
        sector(&mut committed, inode),
    )
    .map_err(|error| format!("write-at inode fixture: {error:?}"))?;
    inode_index::encode(
        geometry,
        index,
        &[Entry {
            inode: id(9),
            metadata_lba: inode,
        }],
        sector(&mut committed, index),
    )
    .map_err(|error| format!("write-at index fixture: {error:?}"))?;
    volume::encode(
        geometry,
        root,
        RootDirectory {
            inode: id(1),
            uid: 1001,
            gid: 2002,
            mode: 0o750,
        },
        &[Extent { start: 9, end: 10 }],
        &[Extent {
            start: index,
            end: index + 1,
        }],
        sector(&mut committed, root),
    )
    .map_err(|error| format!("write-at root fixture: {error:?}"))?;
    checkpoint(&mut committed, geometry, guid(0x38, 3), 0, 13, root)?;
    Disk::create_with_images(output, &original, committed)
}

pub(crate) fn check(lines: &[&str], exceptions: &[&str], phase: Phase) -> Result {
    let (root, length, range, gap, writes) = match phase.operation {
        Operation::Partial => (18, 600, 10, 0, 6),
        Operation::Gap => (19, 1029, 4, 425, 7),
    };
    let controls = if phase.reopen {
        ""
    } else {
        " denied=1 full=1 noop=1"
    };
    let writes = if phase.reopen { 0 } else { writes };
    let flushes = if phase.reopen { 0 } else { 2 };
    super::verdict(
        lines,
        exceptions,
        "BNIX_VIRTIO_WRITE_AT ",
        &format!(
            "phase={} slot=0 generation=13 root_lba={root} previous_generation=12 previous_root=8 file_bytes={length} range_bytes={range} gap_bytes={gap} old_trees_match=1 file_match=1{controls} writes={writes} flushes={flushes}",
            phase.name()
        ),
    )
}
