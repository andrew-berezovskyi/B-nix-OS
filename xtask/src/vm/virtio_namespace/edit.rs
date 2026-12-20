//! Expected full-image state after each native namespace edit.

use std::path::Path;

use bnix_rootfs::{
    directory::{self, Entry, Kind},
    inode, inode_index,
    space::Extent,
    volume::{self, RootDirectory},
};

use super::{Result, checkpoint, geometry, guid, id, replacement::original_image, sector};
use crate::vm::virtio_write::Disk;

#[derive(Clone, Copy)]
pub(crate) enum Operation {
    Rename,
    Unlink,
    Create,
}

impl Operation {
    pub(crate) fn directory(self) -> &'static str {
        match self {
            Self::Rename => "virtio-rename",
            Self::Unlink => "virtio-unlink",
            Self::Create => "virtio-create",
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
            (Operation::Rename, false) => "rename",
            (Operation::Rename, true) => "rename-reopen",
            (Operation::Unlink, false) => "unlink",
            (Operation::Unlink, true) => "unlink-reopen",
            (Operation::Create, false) => "create",
            (Operation::Create, true) => "create-reopen",
        }
    }
}
pub(crate) fn create_disk(output: &Path, operation: Operation) -> Result<Disk> {
    let geometry = geometry(255);
    let original = original_image(geometry)?;
    let mut committed = original.clone();
    let renamed = [Entry {
        inode: id(9),
        kind: Kind::File,
        name: "summary",
    }];
    let created = [
        Entry {
            inode: id(10),
            kind: Kind::File,
            name: "empty",
        },
        Entry {
            inode: id(9),
            kind: Kind::File,
            name: "report",
        },
    ];
    let entries: &[Entry<'_>] = match operation {
        Operation::Rename => &renamed,
        Operation::Unlink => &[],
        Operation::Create => &created,
    };
    directory::encode(id(1), entries, sector(&mut committed, 14))
        .map_err(|error| format!("edited fixture leaf: {error:?}"))?;
    let (root, index) = match operation {
        Operation::Rename => (15, 10),
        Operation::Unlink => {
            inode_index::encode(geometry, 15, &[], sector(&mut committed, 15))
                .map_err(|error| format!("edited fixture index: {error:?}"))?;
            (16, 15)
        }
        Operation::Create => {
            inode_index::encode(
                geometry,
                15,
                &[
                    inode_index::Entry {
                        inode: id(9),
                        metadata_lba: 11,
                    },
                    inode_index::Entry {
                        inode: id(10),
                        metadata_lba: 16,
                    },
                ],
                sector(&mut committed, 15),
            )
            .map_err(|error| format!("created fixture index: {error:?}"))?;
            inode::encode(
                geometry,
                16,
                inode::Metadata {
                    inode: id(10),
                    len_bytes: 0,
                    uid: 1001,
                    gid: 2002,
                    mode: 0o640,
                },
                &[],
                sector(&mut committed, 16),
            )
            .map_err(|error| format!("created fixture inode: {error:?}"))?;
            (17, 15)
        }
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
    let (root, outcome, writes) = match phase.operation {
        Operation::Rename => (15, "renamed payload=600", 3),
        Operation::Unlink => (16, "unlinked", 4),
        Operation::Create => (17, "created empty_bytes=0 original_payload=600", 5),
    };
    let controls = if matches!(phase.operation, Operation::Create) && !phase.reopen {
        " denied=1 duplicate=1 full=1"
    } else {
        ""
    };
    let writes = if phase.reopen { 0 } else { writes };
    let flushes = if phase.reopen { 0 } else { 2 };
    super::verdict(
        lines,
        exceptions,
        "BNIX_VIRTIO_NAMESPACE_EDIT ",
        &format!(
            "phase={} slot=0 generation=13 root_lba={root} previous_generation=12 previous_root=8 outcome={outcome}{controls} old_trees_match=1 writes={writes} flushes={flushes}",
            phase.name()
        ),
    )
}
