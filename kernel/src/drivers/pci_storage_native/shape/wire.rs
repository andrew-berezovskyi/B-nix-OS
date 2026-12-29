//! Immutable canonical metadata for the dedicated combined read-only image.
//! Validate all selected and retained slots, metadata pages and physical report
//! extents before handing the existing read-only mount to the scheduler.
//! File payload verification is the caller's complete logical read and the
//! host's independent whole-media comparison.
use super::contract::{OWNER, VOLUME, WIDTH, extent, geometry};
use bnix_gpt::block::BlockDevice;
use bnix_rootfs::{
    Checkpoint,
    directory::{self, Entry, Kind},
    inode, inode_index, root_checksum,
    space::Extent,
    volume,
};
use core::num::NonZeroU64;

const BAD: &str = "combined-wire";
const CREATED_ID: u64 = (1 << 63) | 10;

fn identity(number: u64) -> NonZeroU64 {
    NonZeroU64::new(number).expect("nonzero combined fixture identity")
}

fn verify(
    device: &mut impl BlockDevice,
    block: u64,
    expected: &[u8; WIDTH],
) -> Result<(), &'static str> {
    let mut bytes = [0; WIDTH];
    if device
        .read_blocks(block..block + 1, &mut bytes)
        .map_err(|_| "combined-read")?
        != WIDTH
        || &bytes != expected
    {
        return Err(BAD);
    }
    Ok(())
}

#[inline(never)]
fn directory_page(first: usize, count: usize, output: &mut [u8]) -> Result<(), &'static str> {
    let mut names = [[b'f'; 5]; 20];
    let mut rows = [Entry {
        inode: NonZeroU64::MIN,
        name: "report",
        kind: Kind::File,
    }; 20];
    for (offset, (name, entry)) in names.iter_mut().zip(&mut rows[..count]).enumerate() {
        let ordinal = first + offset;
        let (number, text) = match ordinal {
            1014 => (2, "report"),
            1015 => (CREATED_ID, "zzzz"),
            _ => {
                let mut value = ordinal;
                for digit in name[1..].iter_mut().rev() {
                    *digit = b'0' + (value % 10) as u8;
                    value /= 10;
                }
                (
                    10 + ordinal as u64,
                    core::str::from_utf8(name).map_err(|_| BAD)?,
                )
            }
        };
        *entry = Entry {
            inode: identity(number),
            name: text,
            kind: Kind::File,
        };
    }
    directory::encode(OWNER.inode, &rows[..count], output).map_err(|_| BAD)
}

#[inline(never)]
pub(super) fn index_page(
    lba: u64,
    first: usize,
    count: usize,
    output: &mut [u8],
) -> Result<(), &'static str> {
    let report = inode_index::Entry {
        inode: identity(2),
        metadata_lba: if lba == 1108 { 1107 } else { 90 },
    };
    let mut entries = [report; 29];
    for (offset, entry) in entries[..count].iter_mut().enumerate() {
        let row = first + offset;
        *entry = match row {
            0 => report,
            1015 => inode_index::Entry {
                inode: identity(CREATED_ID),
                metadata_lba: 1113,
            },
            _ => inode_index::Entry {
                inode: identity(9 + row as u64),
                metadata_lba: 90 + row as u64,
            },
        };
    }
    inode_index::encode(geometry(), lba, &entries[..count], output).map_err(|_| BAD)
}

pub(super) fn metadata(lba: u64, output: &mut [u8]) -> Result<(), &'static str> {
    let empty = |number| inode::Metadata {
        inode: identity(number),
        uid: OWNER.uid,
        gid: OWNER.gid,
        mode: 0o640,
        len_bytes: 0,
    };
    let (meta, data): (_, &[_]) = match lba {
        90 => (
            inode::Metadata {
                len_bytes: 32 * 1024 * 1024,
                ..empty(2)
            },
            &[extent(70000, 102768), extent(2000, 34768)],
        ),
        1107 => (
            inode::Metadata {
                len_bytes: 32 * 1024 * 1024,
                ..empty(2)
            },
            &[
                extent(70000, 102767),
                extent(1105, 1107),
                extent(2001, 34768),
            ],
        ),
        1113 => (empty(CREATED_ID), &[]),
        91..=1104 => (empty(10 + lba - 91), &[]),
        _ => return Err(BAD),
    };
    inode::encode(geometry(), lba, meta, data, output).map_err(|_| BAD)
}

pub(super) fn root_sector(lba: u64, output: &mut [u8]) -> Result<(), &'static str> {
    let (leaves, index): (&[Extent], &[Extent]) = match lba {
        2 | 3 => (&[extent(4, 55)], &[extent(55, 90)]),
        1109 => (&[extent(4, 55)], &[extent(1108, 1109), extent(56, 90)]),
        1114 => (
            &[extent(4, 54), extent(1110, 1111)],
            &[extent(1108, 1109), extent(56, 89), extent(1111, 1113)],
        ),
        _ => return Err(BAD),
    };
    volume::encode(geometry(), lba, OWNER, leaves, index, output).map_err(|_| BAD)
}

fn patch_pages(
    device: &mut impl BlockDevice,
    sector: &mut [u8; WIDTH],
) -> Result<(), &'static str> {
    metadata(1107, sector)?;
    verify(device, 1107, sector)?;
    index_page(1108, 0, 29, sector)?;
    verify(device, 1108, sector)
}

// The host gate shares the mounted planner's wire contract. A future
// read-only source preflight can compute both expected payload pages without
// touching a destination or acknowledging any planner operation.
#[cfg(test)]
#[path = "wire/report_patch.rs"]
pub(super) mod report_patch;

// This is an exact operation policy, not an allocator. It assumes a separate
// lease and guard for the verified generation 8/7 pair.
#[cfg(test)]
fn encode_stage(block: u64, sector: &mut [u8; WIDTH]) -> Result<(), &'static str> {
    match block {
        1105 | 1106 => report_patch::expected(block, sector),
        1107 => metadata(block, sector),
        1108 => index_page(block, 0, 29, sector),
        1109 => root_sector(block, sector),
        _ => Err(BAD),
    }
}

#[cfg(test)]
pub(crate) fn authorize_stage(
    counts: bnix_rootfs::publication_guard::Counts,
    block: u64,
    proposed: &[u8],
) -> Result<(), &'static str> {
    if counts.writes >= 5
        || counts.flushes != 0
        || counts.commits != 0
        || block != 1105 + counts.writes
    {
        return Err(BAD);
    }
    let mut sector = [0; WIDTH];
    encode_stage(block, &mut sector)?;
    if proposed != sector {
        return Err(BAD);
    }
    Ok(())
}

// The generic map guard accepts a nonempty prefix. The report fixture must
// have all five staged sectors before its first barrier and exactly one
// checkpoint write since that barrier before the second can be submitted.
#[cfg(test)]
pub(crate) fn authorize_patch_flush(
    counts: bnix_rootfs::publication_guard::Counts,
) -> Result<bnix_rootfs::publication_guard::FlushKind, &'static str> {
    use bnix_rootfs::publication_guard::FlushKind;
    match (counts.writes, counts.flushes, counts.commits) {
        (5, 0, 0) => Ok(FlushKind::Root),
        (6, 1, 0) => Ok(FlushKind::Checkpoint),
        _ => Err(BAD),
    }
}

// Host admission gate until the combined write service owns the volume.
// Only the proposed checkpoint is supplied by the planner. Both existing
// slots and all five staged pages must still be read from the device.
#[cfg(test)]
pub(crate) fn before_patch_commit(
    device: &mut impl BlockDevice,
    slot: u64,
    proposed: &[u8; WIDTH],
) -> Result<(), &'static str> {
    if slot != 0 {
        return Err(BAD);
    }
    inspect(device, 8)?;
    let mut sector = [0; WIDTH];
    root_sector(1109, &mut sector)?;
    verify(device, 1109, &sector)?;
    Checkpoint {
        volume: VOLUME,
        generation: identity(9),
        root_lba: 1109,
        root_checksum: root_checksum(&sector),
    }
    .encode(geometry(), &mut sector)
    .map_err(|_| BAD)?;
    if proposed != &sector {
        return Err(BAD);
    }
    report_patch::verify_staged(device, &mut sector)?;
    patch_pages(device, &mut sector)
}

pub(crate) fn inspect(device: &mut impl BlockDevice, generation: u64) -> Result<(), &'static str> {
    let (even, odd) = match generation {
        8 => ((7, 2), (8, 3)),
        9 => ((9, 1109), (8, 3)),
        10 => ((9, 1109), (10, 1114)),
        _ => return Err(BAD),
    };
    let mut sector = [0; WIDTH];
    for (slot, (number, lba)) in [(0, even), (1, odd)] {
        root_sector(lba, &mut sector)?;
        verify(device, lba, &sector)?;
        Checkpoint {
            volume: VOLUME,
            generation: identity(number),
            root_lba: lba,
            root_checksum: root_checksum(&sector),
        }
        .encode(geometry(), &mut sector)
        .map_err(|_| BAD)?;
        verify(device, slot, &sector)?;
    }
    // The independently encoded oracle retains the original pages as well.
    // Skip only report payload sectors; no payload is buffered here.
    for lba in 4..=1104u64 {
        match lba {
            4..=54 => directory_page(
                (lba as usize - 4) * 20,
                if lba == 54 { 15 } else { 20 },
                &mut sector,
            )?,
            55..=89 => index_page(lba, (lba as usize - 55) * 29, 29, &mut sector)?,
            _ => metadata(lba, &mut sector)?,
        }
        verify(device, lba, &sector)?;
    }
    if generation >= 9 {
        patch_pages(device, &mut sector)?;
    }
    if generation == 10 {
        directory_page(1000, 16, &mut sector)?;
        verify(device, 1110, &sector)?;
        for (lba, first) in [(1111, 986), (1112, 1001)] {
            index_page(lba, first, 15, &mut sector)?;
            verify(device, lba, &sector)?;
        }
        metadata(1113, &mut sector)?;
        verify(device, 1113, &sector)?;
    }
    Ok(())
}
