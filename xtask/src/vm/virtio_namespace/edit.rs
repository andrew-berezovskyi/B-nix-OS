//! Expected full-image state after each native namespace edit.

use std::path::Path;

use bnix_rootfs::{
    directory::{self, Entry, Kind},
    inode_index,
    space::Extent,
    volume::{self, RootDirectory},
};

use super::{Result, checkpoint, geometry, guid, id, replacement::original_image, sector};
use crate::vm::virtio_write::Disk;

#[derive(Clone, Copy)]
pub(crate) struct Phase {
    pub unlink: bool,
    pub reopen: bool,
}

impl Phase {
    pub(crate) fn name(self) -> &'static str {
        match (self.unlink, self.reopen) {
            (false, false) => "rename",
            (false, true) => "rename-reopen",
            (true, false) => "unlink",
            (true, true) => "unlink-reopen",
        }
    }
}

pub(crate) fn create_disk(output: &Path, unlink: bool) -> Result<Disk> {
    let geometry = geometry(255);
    let original = original_image(geometry)?;
    let mut committed = original.clone();
    let entry = [Entry {
        inode: id(9),
        kind: Kind::File,
        name: "summary",
    }];
    directory::encode(
        id(1),
        if unlink { &[] } else { &entry },
        sector(&mut committed, 14),
    )
    .map_err(|error| format!("edited fixture leaf: {error:?}"))?;
    let (root, index) = if unlink {
        inode_index::encode(geometry, 15, &[], sector(&mut committed, 15))
            .map_err(|error| format!("edited fixture index: {error:?}"))?;
        (16, 15)
    } else {
        (15, 10)
    };
    volume::encode(
        geometry,
        root,
        RootDirectory {
            inode: id(1),
            uid: 1001,
            gid: 2002,
            mode: 0o750,
        },
        &[Extent { start: 14, end: 15 }],
        &[Extent {
            start: index,
            end: index + 1,
        }],
        sector(&mut committed, root),
    )
    .map_err(|error| format!("edited fixture root: {error:?}"))?;
    checkpoint(&mut committed, geometry, guid(0x38, 3), 0, 13, root)?;
    Disk::create_with_images(output, &original, committed)
}

pub(crate) fn check(lines: &[&str], exceptions: &[&str], phase: Phase) -> Result {
    let root = if phase.unlink { 16 } else { 15 };
    let outcome = if phase.unlink {
        "unlinked"
    } else {
        "renamed payload=600"
    };
    let writes = if phase.reopen {
        0
    } else if phase.unlink {
        4
    } else {
        3
    };
    let flushes = if phase.reopen { 0 } else { 2 };
    super::verdict(
        lines,
        exceptions,
        "BNIX_VIRTIO_NAMESPACE_EDIT ",
        &format!(
            "phase={} slot=0 generation=13 root_lba={root} previous_generation=12 previous_root=8 outcome={outcome} old_trees_match=1 writes={writes} flushes={flushes}",
            phase.name()
        ),
    )
}
