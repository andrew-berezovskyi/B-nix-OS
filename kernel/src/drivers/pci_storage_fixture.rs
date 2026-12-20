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
const VOLUME: [u8; 16] = [
    3, 0, 0x38, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
];

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum ReadProfile {
    Initial,
    RangeReopen,
    RenameReopen,
    UnlinkReopen,
}

#[cfg(feature = "storage-write-service")]
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum WriteProfile {
    Range,
    Rename,
    Unlink,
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
    let geometry = device.geometry();
    for (start, step, offset) in [(2, 11_u8, 0x65_u8), (8, 17_u8, 0x42_u8)] {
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
