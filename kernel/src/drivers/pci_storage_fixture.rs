//! Exact byte authority for disposable ordinary Q35 namespace fixtures.

use super::BYTES;
use bnix_gpt::{Geometry, block::BlockDevice};
use bnix_rootfs::{
    Checkpoint,
    directory::{self, Entry, Kind},
    inode, inode_index, root_checksum,
    space::Extent,
    volume::{self, RootDirectory},
};
use core::num::NonZeroU64;

const OWNER: RootDirectory = RootDirectory {
    inode: NonZeroU64::MIN,
    uid: 1001,
    gid: 2002,
    mode: 0o750,
};
const FILE: NonZeroU64 = NonZeroU64::new(9).unwrap();
const CREATED_INODE: NonZeroU64 = NonZeroU64::new(0x8000_0000_0000_000d).unwrap();
const VOLUME: [u8; 16] = [
    3, 0, 0x38, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
];

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum ReadProfile {
    Combined,
    Initial,
    Inventory,
    RangeReopen,
    RenameReopen,
    UnlinkReopen,
    CreateReopen,
    MkdirReopen,
    RmdirReopen,
    NativeReopen,
    NestedReopen,
    NestedCreateReopen,
    NestedGeneralReopen,
    NestedDirectoryReopen,
    NestedFixedRangeReopen,
    NestedLargeFixedRangeReopen,
}

#[cfg(feature = "storage-write-service")]
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum WriteProfile {
    Range,
    Rename,
    Unlink,
    Create,
    Mkdir,
    Rmdir,
    Native,
    Nested,
    NestedCreate,
    NestedGeneral,
    NestedDirectory,
    NestedFixedRange,
    NestedLargeFixedRange,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum CreationFixture {
    File,
    Directory,
}

impl CreationFixture {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::File => "created",
            Self::Directory => "folder",
        }
    }
    pub(super) fn counts(self) -> (usize, usize) {
        match self {
            Self::File => (1, 2),
            Self::Directory => (2, 1),
        }
    }
}

impl ReadProfile {
    pub(super) fn creation(self) -> Option<CreationFixture> {
        match self {
            Self::CreateReopen => Some(CreationFixture::File),
            Self::MkdirReopen => Some(CreationFixture::Directory),
            _ => None,
        }
    }
}

#[cfg(feature = "storage-write-service")]
impl WriteProfile {
    pub(super) fn creation(self) -> Option<CreationFixture> {
        match self {
            Self::Create => Some(CreationFixture::File),
            Self::Mkdir => Some(CreationFixture::Directory),
            _ => None,
        }
    }
}

fn root(
    geometry: Geometry,
    lba: u64,
    leaf: u64,
    index: u64,
    output: &mut [u8],
) -> Result<(), &'static str> {
    volume::encode(
        geometry,
        lba,
        OWNER,
        &[Extent {
            start: leaf,
            end: leaf + 1,
        }],
        &[Extent {
            start: index,
            end: index + 1,
        }],
        output,
    )
    .map_err(|_| "rename fixture root encoding")
}

fn leaf(name: &str, output: &mut [u8]) -> Result<(), &'static str> {
    directory::encode(
        OWNER.inode,
        &[Entry {
            inode: FILE,
            kind: Kind::File,
            name,
        }],
        output,
    )
    .map_err(|_| "rename fixture leaf encoding")
}

/// Only these exact sectors may be written by the approved rename workload.
/// The independently encoded host image still verifies the entire raw disk.
pub(super) fn rename_sector(
    geometry: Geometry,
    lba: u64,
    output: &mut [u8; BYTES],
) -> Result<(), &'static str> {
    match lba {
        14 => leaf("renamed", output),
        15 => root(geometry, 15, 14, 10, output),
        0 => {
            let mut descriptor = [0; BYTES];
            root(geometry, 15, 14, 10, &mut descriptor)?;
            Checkpoint {
                volume: VOLUME,
                generation: NonZeroU64::new(13).unwrap(),
                root_lba: 15,
                root_checksum: root_checksum(&descriptor),
            }
            .encode(geometry, output)
            .map_err(|_| "rename fixture checkpoint encoding")
        }
        _ => Err("unapproved rename sector"),
    }
}

/// Only these exact sectors may be written by the approved unlink workload.
pub(super) fn unlink_sector(
    geometry: Geometry,
    lba: u64,
    output: &mut [u8; BYTES],
) -> Result<(), &'static str> {
    match lba {
        14 => {
            directory::encode(OWNER.inode, &[], output).map_err(|_| "unlink fixture leaf encoding")
        }
        15 => inode_index::encode(geometry, 15, &[], output)
            .map_err(|_| "unlink fixture index encoding"),
        16 => root(geometry, 16, 14, 15, output),
        0 => {
            let mut descriptor = [0; BYTES];
            root(geometry, 16, 14, 15, &mut descriptor)?;
            Checkpoint {
                volume: VOLUME,
                generation: NonZeroU64::new(13).unwrap(),
                root_lba: 16,
                root_checksum: root_checksum(&descriptor),
            }
            .encode(geometry, output)
            .map_err(|_| "unlink fixture checkpoint encoding")
        }
        _ => Err("unapproved unlink sector"),
    }
}

/// Encode the exact trusted generation-13 creation publication. The original
/// report inode and payload remain shared by the old and new trees.
pub(super) fn creation_sector(
    geometry: Geometry,
    fixture: CreationFixture,
    lba: u64,
    output: &mut [u8; BYTES],
) -> Result<(), &'static str> {
    match lba {
        14 => directory::encode(
            OWNER.inode,
            &[
                Entry {
                    inode: CREATED_INODE,
                    kind: if fixture == CreationFixture::File {
                        Kind::File
                    } else {
                        Kind::Directory
                    },
                    name: fixture.name(),
                },
                Entry {
                    inode: FILE,
                    kind: Kind::File,
                    name: "report",
                },
            ],
            output,
        )
        .map_err(|_| "creation fixture leaf encoding"),
        15 => inode_index::encode(
            geometry,
            15,
            &[
                inode_index::Entry {
                    inode: FILE,
                    metadata_lba: 11,
                },
                inode_index::Entry {
                    inode: CREATED_INODE,
                    metadata_lba: 16,
                },
            ],
            output,
        )
        .map_err(|_| "creation fixture index encoding"),
        16 => match fixture {
            CreationFixture::File => inode::encode(
                geometry,
                16,
                inode::Metadata {
                    inode: CREATED_INODE,
                    len_bytes: 0,
                    uid: OWNER.uid,
                    gid: OWNER.gid,
                    mode: 0o640,
                },
                &[],
                output,
            )
            .map_err(|_| "creation fixture inode encoding"),
            CreationFixture::Directory => volume::child::encode(
                geometry,
                16,
                volume::child::Metadata {
                    directory: RootDirectory {
                        inode: CREATED_INODE,
                        uid: OWNER.uid,
                        gid: OWNER.gid,
                        mode: 0o750,
                    },
                    parent: OWNER.inode,
                },
                &[],
                output,
            )
            .map_err(|_| "creation fixture child encoding"),
        },
        17 => root(geometry, 17, 14, 15, output),
        0 => {
            let mut descriptor = [0; BYTES];
            root(geometry, 17, 14, 15, &mut descriptor)?;
            Checkpoint {
                volume: VOLUME,
                generation: NonZeroU64::new(13).unwrap(),
                root_lba: 17,
                root_checksum: root_checksum(&descriptor),
            }
            .encode(geometry, output)
            .map_err(|_| "creation fixture checkpoint encoding")
        }
        _ => Err("unapproved creation sector"),
    }
}

/// Exact rmdir publication on the prior durable mkdir image. The formerly
/// published gen7 sectors 2..4 are now free, so no artificial pins are used.
pub(super) fn rmdir_sector(
    geometry: Geometry,
    lba: u64,
    output: &mut [u8; BYTES],
) -> Result<(), &'static str> {
    match lba {
        2 => leaf("report", output),
        3 => inode_index::encode(
            geometry,
            3,
            &[inode_index::Entry {
                inode: FILE,
                metadata_lba: 11,
            }],
            output,
        )
        .map_err(|_| "rmdir fixture index encoding"),
        4 => root(geometry, 4, 2, 3, output),
        1 => {
            let mut descriptor = [0; BYTES];
            root(geometry, 4, 2, 3, &mut descriptor)?;
            Checkpoint {
                volume: VOLUME,
                generation: NonZeroU64::new(14).unwrap(),
                root_lba: 4,
                root_checksum: root_checksum(&descriptor),
            }
            .encode(geometry, output)
            .map_err(|_| "rmdir fixture checkpoint encoding")
        }
        _ => Err("unapproved rmdir sector"),
    }
}

fn require_sector(
    device: &mut impl BlockDevice,
    lba: u64,
    expected: &[u8; BYTES],
) -> Result<(), &'static str> {
    let mut observed = [0; BYTES];
    if device.read_blocks(lba..lba + 1, &mut observed).ok() != Some(BYTES) || observed != *expected
    {
        return Err("rename fixture sector differs");
    }
    Ok(())
}

/// Verify both old physical trees, including the generation-seven tree that
/// ceases to be published after slot zero changes. No old byte may change.
pub(super) fn verify_predecessors(device: &mut impl BlockDevice) -> Result<(), &'static str> {
    verify_tree(device, 2, 11, 0x65)?;
    verify_tree(device, 8, 17, 0x42)
}

fn verify_tree(
    device: &mut impl BlockDevice,
    start: u64,
    step: u8,
    offset: u8,
) -> Result<(), &'static str> {
    let geometry = device.geometry();
    let mut expected = [0; BYTES];
    root(geometry, start, start + 1, start + 2, &mut expected)?;
    require_sector(device, start, &expected)?;
    leaf("report", &mut expected)?;
    require_sector(device, start + 1, &expected)?;
    inode_index::encode(
        geometry,
        start + 2,
        &[inode_index::Entry {
            inode: FILE,
            metadata_lba: start + 3,
        }],
        &mut expected,
    )
    .map_err(|_| "rename predecessor index encoding")?;
    require_sector(device, start + 2, &expected)?;
    verify_tree_tail(device, start, step, offset)
}

fn verify_tree_tail(
    device: &mut impl BlockDevice,
    start: u64,
    step: u8,
    offset: u8,
) -> Result<(), &'static str> {
    let geometry = device.geometry();
    let mut expected = [0; BYTES];
    inode::encode(
        geometry,
        start + 3,
        inode::Metadata {
            inode: FILE,
            len_bytes: 600,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o640,
        },
        &[Extent {
            start: start + 4,
            end: start + 6,
        }],
        &mut expected,
    )
    .map_err(|_| "rename predecessor inode encoding")?;
    require_sector(device, start + 3, &expected)?;
    for block in 0..2 {
        for (i, byte) in expected.iter_mut().enumerate() {
            let logical = block * BYTES + i;
            *byte = if logical < 600 {
                (logical as u8).wrapping_mul(step).wrapping_add(offset)
            } else {
                0
            };
        }
        require_sector(device, start + 4 + block as u64, &expected)?;
    }
    Ok(())
}

/// Both previously retained trees (gen12 and gen13) are still physically
/// intact after rmdir. The unrelated old gen7 inode and data remain intact
/// too. Its root/leaf/index locations are no longer retained and are reused.
pub(super) fn verify_rmdir_retained(device: &mut impl BlockDevice) -> Result<(), &'static str> {
    verify_tree(device, 8, 17, 0x42).map_err(|_| "rmdir gen12 tree differs")?;
    verify_creation_publication(device, CreationFixture::Directory)
        .map_err(|_| "rmdir gen13 tree differs")?;
    verify_tree_tail(device, 2, 11, 0x65).map_err(|_| "rmdir unrelated old bytes differ")
}

#[cfg(feature = "storage-write-service")]
pub(super) fn verify_rmdir_initial(device: &mut impl BlockDevice) -> Result<(), &'static str> {
    verify_predecessors(device).map_err(|_| "rmdir initial old trees differ")?;
    verify_creation_publication(device, CreationFixture::Directory)
        .map_err(|_| "rmdir initial mkdir publication differs")
}

pub(super) fn verify_rmdir_publication(device: &mut impl BlockDevice) -> Result<(), &'static str> {
    let geometry = device.geometry();
    for lba in [2, 3, 4, 1] {
        let mut expected = [0; BYTES];
        rmdir_sector(geometry, lba, &mut expected)?;
        require_sector(device, lba, &expected).map_err(|_| "rmdir fixture sector differs")?;
    }
    Ok(())
}
#[cfg(feature = "storage-write-service")]
pub(super) fn verify_unpublished(device: &mut impl BlockDevice) -> Result<(), &'static str> {
    require_sector(device, 14, &[0; BYTES])?;
    require_sector(device, 15, &[0; BYTES])
}

pub(super) fn verify_publication(device: &mut impl BlockDevice) -> Result<(), &'static str> {
    let geometry = device.geometry();
    for lba in [14, 15, 0] {
        let mut expected = [0; BYTES];
        rename_sector(geometry, lba, &mut expected)?;
        require_sector(device, lba, &expected)?;
    }
    Ok(())
}
#[cfg(feature = "storage-write-service")]
pub(super) fn verify_unlink_unpublished(device: &mut impl BlockDevice) -> Result<(), &'static str> {
    for lba in [14, 15, 16] {
        require_sector(device, lba, &[0; BYTES])
            .map_err(|_| "unlink fixture allocation differs")?;
    }
    Ok(())
}

pub(super) fn verify_unlink_publication(device: &mut impl BlockDevice) -> Result<(), &'static str> {
    let geometry = device.geometry();
    for lba in [14, 15, 16, 0] {
        let mut expected = [0; BYTES];
        unlink_sector(geometry, lba, &mut expected)?;
        require_sector(device, lba, &expected).map_err(|_| "unlink fixture sector differs")?;
    }
    Ok(())
}

#[cfg(feature = "storage-write-service")]
pub(super) fn verify_creation_unpublished(
    device: &mut impl BlockDevice,
) -> Result<(), &'static str> {
    for lba in 14..=17 {
        require_sector(device, lba, &[0; BYTES])
            .map_err(|_| "creation fixture allocation differs")?;
    }
    Ok(())
}

pub(super) fn verify_creation_publication(
    device: &mut impl BlockDevice,
    fixture: CreationFixture,
) -> Result<(), &'static str> {
    let geometry = device.geometry();
    for lba in [14, 15, 16, 17, 0] {
        let mut expected = [0; BYTES];
        creation_sector(geometry, fixture, lba, &mut expected)?;
        require_sector(device, lba, &expected).map_err(|_| "creation fixture sector differs")?;
    }
    Ok(())
}
