//! Independent host-only oracle for a provisional 32 MiB ordinary fixture.

use super::*;
const TAG: u8 = 0x42;
const BLOCKS: usize = 73_728;
const LAST: u64 = 69_695;
const WIDTH: usize = super::super::SECTOR;
const LENGTH: usize = 32 * 1024 * 1024;
const HALF: usize = LENGTH / 2;
const HIGH: u64 = 36_000;
const LOW: u64 = 256;
const PATCH: &[u8] = b"RANGE";
pub(crate) const INITIAL_SHA256: &str =
    "dbac976f801939c167c51574d2eacdc7f59d0f0da1995cef3f6a4920c21817a0";
pub(crate) const PUBLISHED_SHA256: &str =
    "5afa179ef1313a273ac7261904451783996b6dd6874de8e9f987f349ae8b1d08";

fn original_byte(offset: usize) -> u8 {
    let position = offset % HALF;
    let salt = if offset < HALF { 0x42 } else { 0xb7 };
    (position as u8)
        .wrapping_mul(17)
        .wrapping_add((position >> 9) as u8)
        .wrapping_add(salt)
}

fn image() -> Vec<u8> {
    let g = geometry(LAST);
    let mut disk = super::super::partitioned_image(BLOCKS, 64, LAST, guid(TAG, 0), guid(TAG, 2));
    root(&mut disk, g, 2, 5).unwrap();
    root(&mut disk, g, 3, 5).unwrap();
    leaf(
        &mut disk,
        4,
        1,
        &[
            record("docs", 2, Kind::Directory),
            record("sibling", 5, Kind::File),
        ],
    )
    .unwrap();
    index(&mut disk, g, 5, 10).unwrap();
    child_descriptor(&mut disk, g, 6, directory_identity(2, 0o710), 1, 7).unwrap();
    leaf(&mut disk, 7, 2, &[record("notes", 3, Kind::Directory)]).unwrap();
    child_descriptor(&mut disk, g, 8, directory_identity(3, 0o700), 2, 9).unwrap();
    leaf(&mut disk, 9, 3, &[record("report", 4, Kind::File)]).unwrap();
    inode::encode(
        g,
        10,
        file_metadata(4, 0o660, LENGTH as u64),
        &[extent(HIGH, 32768), extent(LOW, 32768)],
        sector(&mut disk, 10),
    )
    .unwrap();
    file(&mut disk, g, 13, file_metadata(5, 0o640, 5), extent(14, 1)).unwrap();
    sector(&mut disk, 14)[..5].copy_from_slice(b"guard");
    for (fragment, start) in [HIGH, LOW].into_iter().enumerate() {
        for block in 0..32768_u64 {
            for (index, byte) in sector(&mut disk, start + block).iter_mut().enumerate() {
                *byte = original_byte(fragment * HALF + block as usize * WIDTH + index);
            }
        }
    }
    for (lba, marker) in [
        (HIGH - 1, 0x91),
        (HIGH + 32768, 0x92),
        (LOW - 1, 0x93),
        (LOW + 32768, 0x94),
    ] {
        sector(&mut disk, lba).fill(marker);
    }
    checkpoint(&mut disk, g, guid(TAG, 3), 0, 7, 2).unwrap();
    checkpoint(&mut disk, g, guid(TAG, 3), 1, 12, 3).unwrap();
    disk
}

fn expected_publication(disk: &mut [u8]) {
    let g = geometry(LAST);
    let first: [u8; WIDTH] = sector(disk, HIGH).try_into().unwrap();
    sector(disk, 15).copy_from_slice(&first);
    sector(disk, 15)[75..80].copy_from_slice(PATCH);
    inode::encode(
        g,
        16,
        file_metadata(4, 0o660, LENGTH as u64),
        &[extent(15, 1), extent(HIGH + 1, 32767), extent(LOW, 32768)],
        sector(disk, 16),
    )
    .unwrap();
    index(disk, g, 17, 16).unwrap();
    root(disk, g, 18, 17).unwrap();
    checkpoint(disk, g, guid(TAG, 3), 0, 13, 18).unwrap();
}

// Create the exact disposable initial fixture and its independent expected
// readback image using the ordinary runner's exclusive regular-file helper.
pub(in crate::vm) fn create_disk(
    output: &Path,
    initial_only: bool,
) -> Result<crate::vm::virtio_write::Disk> {
    let original = image();
    let mut committed = original.clone();
    if !initial_only {
        expected_publication(&mut committed);
    }
    crate::vm::virtio_write::Disk::create_with_geometry(output, &original, committed, BLOCKS)
}

#[cfg(test)]
mod tests;
