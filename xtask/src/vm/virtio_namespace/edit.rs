//! Expected full-image state after each native namespace edit.

use std::path::Path;

use bnix_rootfs::{
    directory::{self, Entry, Kind},
    inode, inode_index,
    space::Extent,
    volume::{self, RootDirectory, child},
};

use super::{Result, checkpoint, geometry, guid, id, replacement::original_image, sector};
use crate::vm::virtio_write::Disk;

#[derive(Clone, Copy)]
pub(crate) enum Operation {
    Rename,
    Unlink,
    Create,
    Mkdir,
    Rmdir,
}

impl Operation {
    pub(crate) fn directory(self) -> &'static str {
        match self {
            Self::Rename => "virtio-rename",
            Self::Unlink => "virtio-unlink",
            Self::Create => "virtio-create",
            Self::Mkdir => "virtio-mkdir",
            Self::Rmdir => "virtio-rmdir",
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
            (Operation::Mkdir, false) => "mkdir",
            (Operation::Mkdir, true) => "mkdir-reopen",
            (Operation::Rmdir, false) => "rmdir",
            (Operation::Rmdir, true) => "rmdir-reopen",
        }
    }
}
pub(crate) fn create_disk(output: &Path, operation: Operation) -> Result<Disk> {
    let geometry = geometry(255);
    let mut original = original_image(geometry)?;
    if matches!(operation, Operation::Rmdir) {
        // Prepare the exact prior mkdir publication independently. The kernel
        // reserves the still-present but unpublished generation-seven tree.
        expected_edit(&mut original, Operation::Mkdir)?;
    }
    let mut committed = original.clone();
    expected_edit(&mut committed, operation)?;
    Disk::create_with_images(output, &original, committed)
}

fn expected_edit(committed: &mut [u8], operation: Operation) -> Result<()> {
    let geometry = geometry(255);
    let renamed = [Entry {
        inode: id(9),
        kind: Kind::File,
        name: "summary",
    }];
    let report = Entry {
        inode: id(9),
        kind: Kind::File,
        name: "report",
    };
    let created = [
        Entry {
            inode: id(10),
            kind: Kind::File,
            name: "empty",
        },
        report,
    ];
    let mkdir = [
        Entry {
            inode: id(10),
            kind: Kind::Directory,
            name: "folder",
        },
        report,
    ];
    let remaining = [report];
    let (leaf, entries): (u64, &[Entry<'_>]) = match operation {
        Operation::Rename => (14, &renamed),
        Operation::Unlink => (14, &[]),
        Operation::Create => (14, &created),
        Operation::Mkdir => (14, &mkdir),
        Operation::Rmdir => (18, &remaining),
    };
    directory::encode(id(1), entries, sector(committed, leaf))
        .map_err(|error| format!("edited fixture leaf: {error:?}"))?;
    let (root, index) = match operation {
        Operation::Rename => (15, 10),
        Operation::Unlink => {
            inode_index::encode(geometry, 15, &[], sector(committed, 15))
                .map_err(|error| format!("edited fixture index: {error:?}"))?;
            (16, 15)
        }
        Operation::Create | Operation::Mkdir => {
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
                sector(committed, 15),
            )
            .map_err(|error| format!("created fixture index: {error:?}"))?;
            if matches!(operation, Operation::Mkdir) {
                child::encode(
                    geometry,
                    16,
                    child::Metadata {
                        directory: RootDirectory {
                            inode: id(10),
                            uid: 1001,
                            gid: 2002,
                            mode: 0o750,
                        },
                        parent: id(1),
                    },
                    &[],
                    sector(committed, 16),
                )
                .map_err(|error| format!("mkdir fixture child: {error:?}"))?;
            } else {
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
                    sector(committed, 16),
                )
                .map_err(|error| format!("created fixture inode: {error:?}"))?;
            }
            (17, 15)
        }
        Operation::Rmdir => {
            inode_index::encode(
                geometry,
                19,
                &[inode_index::Entry {
                    inode: id(9),
                    metadata_lba: 11,
                }],
                sector(committed, 19),
            )
            .map_err(|error| format!("rmdir fixture index: {error:?}"))?;
            (20, 19)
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
        &[Extent {
            start: leaf,
            end: leaf + 1,
        }],
        &[Extent {
            start: index,
            end: index + 1,
        }],
        sector(committed, root),
    )
    .map_err(|error| format!("edited fixture root: {error:?}"))?;
    let (slot, generation) = if matches!(operation, Operation::Rmdir) {
        (1, 14)
    } else {
        (0, 13)
    };
    checkpoint(committed, geometry, guid(0x38, 3), slot, generation, root)?;
    Ok(())
}
pub(crate) fn check(lines: &[&str], exceptions: &[&str], phase: Phase) -> Result {
    let (root, outcome, writes) = match phase.operation {
        Operation::Rename => (15, "renamed payload=600", 3),
        Operation::Unlink => (16, "unlinked", 4),
        Operation::Create => (17, "created empty_bytes=0 original_payload=600", 5),
        Operation::Mkdir => (17, "mkdir child_leaves=0 original_payload=600", 5),
        Operation::Rmdir => (
            20,
            "rmdir folder_absent=1 original_payload=600 pinned_old_gen7=1",
            4,
        ),
    };
    let controls = match (phase.operation, phase.reopen) {
        (Operation::Create | Operation::Mkdir, false) => " denied=1 duplicate=1 full=1",
        (Operation::Rmdir, false) => " denied=1 wrong_type=1 full=1",
        _ => "",
    };
    let (slot, generation, previous_generation, previous_root) =
        if matches!(phase.operation, Operation::Rmdir) {
            (1, 14, 13, 17)
        } else {
            (0, 13, 12, 8)
        };
    let writes = if phase.reopen { 0 } else { writes };
    let flushes = if phase.reopen { 0 } else { 2 };
    super::verdict(
        lines,
        exceptions,
        "BNIX_VIRTIO_NAMESPACE_EDIT ",
        &format!(
            "phase={} slot={slot} generation={generation} root_lba={root} previous_generation={previous_generation} previous_root={previous_root} outcome={outcome}{controls} old_trees_match=1 writes={writes} flushes={flushes}",
            phase.name()
        ),
    )
}
