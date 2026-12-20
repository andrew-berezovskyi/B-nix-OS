//! Independent 32 MiB two-checkpoint streaming fixture image oracle.

use bnix_gpt::Geometry;
use bnix_rootfs::{
    Checkpoint,
    directory::{self, Kind},
    inode::{self, Metadata},
    inode_index::{self, Entry},
    root_checksum,
    space::Extent,
    volume::{self, RootDirectory},
};
use std::path::Path;

use super::{Result, guid, id, verdict};
use crate::vm::{
    virtio_gpt::{SECTOR, partitioned_image},
    virtio_write::Disk,
};

const BLOCKS: usize = 143_360;
const FIRST: u64 = 2048;
const LAST: u64 = 142_047;
const LENGTH: usize = 32 * 1024 * 1024;
const OLD: [Extent; 2] = [
    Extent {
        start: 34_000,
        end: 66_768,
    },
    Extent {
        start: 64,
        end: 32_832,
    },
];
const NEW: Extent = Extent {
    start: 66_769,
    end: 132_305,
};
const INODE: u64 = 132_305;
const INDEX: u64 = 132_306;
const ROOT: u64 = 132_307;
const GUARDS: [(u64, u8); 4] = [(63, 0x47), (32_832, 0x48), (33_999, 0x49), (66_768, 0x4a)];

fn sector(disk: &mut [u8], lba: u64) -> &mut [u8] {
    let start = (FIRST + lba) as usize * SECTOR;
    &mut disk[start..start + SECTOR]
}

fn pattern(disk: &mut [u8], extent: Extent, mut offset: usize, new: bool) {
    for lba in extent.start..extent.end {
        for byte in sector(disk, lba) {
            *byte = if new {
                (offset * 23 + offset / 257 * 11 + offset / 1_048_576 * 7 + 145) as u8
            } else {
                (offset * 31 + offset / 257 * 17 + offset / 1_048_576 * 113) as u8
            };
            offset += 1;
        }
    }
}

fn root(disk: &mut [u8], geometry: Geometry, root: u64, index: u64) -> Result {
    volume::encode(
        geometry,
        root,
        RootDirectory {
            inode: id(1),
            uid: 1001,
            gid: 2002,
            mode: 0o750,
        },
        &[Extent { start: 4, end: 5 }],
        &[Extent {
            start: index,
            end: index + 1,
        }],
        sector(disk, root),
    )
    .map_err(|error| format!("streaming root fixture: {error:?}"))?;
    Ok(())
}
fn checkpoint(
    disk: &mut [u8],
    geometry: Geometry,
    slot: u64,
    generation: u64,
    root: u64,
) -> Result {
    Checkpoint {
        volume: guid(0x39, 3),
        generation: id(generation),
        root_lba: root,
        root_checksum: root_checksum(sector(disk, root)),
    }
    .encode(geometry, sector(disk, slot))
    .map_err(|error| format!("streaming checkpoint fixture: {error:?}"))?;
    Ok(())
}
fn file(
    disk: &mut [u8],
    geometry: Geometry,
    inode_lba: u64,
    index_lba: u64,
    extents: &[Extent],
) -> Result {
    inode::encode(
        geometry,
        inode_lba,
        Metadata {
            inode: id(9),
            len_bytes: LENGTH as u64,
            uid: 1001,
            gid: 2002,
            mode: 0o640,
        },
        extents,
        sector(disk, inode_lba),
    )
    .map_err(|error| format!("streaming inode fixture: {error:?}"))?;
    inode_index::encode(
        geometry,
        index_lba,
        &[Entry {
            inode: id(9),
            metadata_lba: inode_lba,
        }],
        sector(disk, index_lba),
    )
    .map_err(|error| format!("streaming index fixture: {error:?}"))?;
    Ok(())
}

pub(crate) fn create_disk(output: &Path) -> Result<Disk> {
    let geometry =
        Geometry::new(SECTOR as u32, LAST - FIRST + 1).expect("fixed streaming fixture geometry");
    let mut original = partitioned_image(BLOCKS, FIRST, LAST, guid(0x39, 0), guid(0x39, 2));
    directory::encode(
        id(1),
        &[directory::Entry {
            inode: id(9),
            kind: Kind::File,
            name: "report",
        }],
        sector(&mut original, 4),
    )
    .map_err(|error| format!("streaming directory fixture: {error:?}"))?;
    file(&mut original, geometry, 6, 5, &OLD)?;
    let mut offset = 0;
    for extent in OLD {
        pattern(&mut original, extent, offset, false);
        offset += (extent.end - extent.start) as usize * SECTOR;
    }
    for (lba, byte) in GUARDS {
        sector(&mut original, lba).fill(byte);
    }
    root(&mut original, geometry, 2, 5)?;
    root(&mut original, geometry, 3, 5)?;
    checkpoint(&mut original, geometry, 0, 7, 2)?;
    checkpoint(&mut original, geometry, 1, 12, 3)?;
    let mut committed = original.clone();
    pattern(&mut committed, NEW, 0, true);
    file(&mut committed, geometry, INODE, INDEX, &[NEW])?;
    root(&mut committed, geometry, ROOT, INDEX)?;
    checkpoint(&mut committed, geometry, 0, 13, ROOT)?;
    Disk::create_with_geometry(output, &original, committed, BLOCKS)
}

pub(crate) fn check(lines: &[&str], exceptions: &[&str], reopen: bool) -> Result {
    let (phase, controls, writes, flushes, source_calls) = if reopen {
        ("reopen", "", 0, 0, 0)
    } else {
        ("commit", " denied=1 full=1 noop=1", 65540, 2, 65536)
    };
    verdict(
        lines,
        exceptions,
        "BNIX_VIRTIO_STREAMING ",
        &format!(
            "phase={phase} slot=0 generation=13 root_lba={ROOT} previous_generation=12 previous_root=3 file_bytes={LENGTH} old_crc=6a64d240 new_crc=7843d678 old_extents=2 new_extents=1 guards=4 old_trees_match=1 file_match=1{controls} writes={writes} flushes={flushes} source_calls={source_calls}"
        ),
    )
}
