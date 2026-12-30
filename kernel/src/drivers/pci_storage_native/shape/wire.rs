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

// The reader and the portable pre-commit check share this projection.
#[path = "wire/report_patch.rs"]
pub(super) mod report_patch;

// The generic map guard accepts a nonempty prefix. The report fixture must
// have all five staged sectors before its first barrier and exactly one
// checkpoint write since that barrier before the second can be submitted.
#[cfg(test)]
pub(crate) fn authorize_patch_flush(
    counts: bnix_rootfs::publication_guard::Counts,
) -> Result<bnix_rootfs::publication_guard::FlushKind, &'static str> {
    counts.expected_flush(&[5]).ok_or(BAD)
}

/// Encode the exact root from the enrolled pair and return its canonical
/// checkpoint. This pure projection observes no I/O or barrier completion.
pub(super) fn checkpoint_for_slot(
    generation: u64,
    slot: u64,
    root: &mut [u8; WIDTH],
) -> Result<Checkpoint, &'static str> {
    let (number, lba) = match (generation, slot) {
        (8, 0) => (7, 2),
        (8 | 9, 1) => (8, 3),
        (9 | 10, 0) => (9, 1109),
        (10, 1) => (10, 1114),
        _ => return Err(BAD),
    };
    root_sector(lba, root)?;
    Ok(Checkpoint {
        volume: VOLUME,
        generation: identity(number),
        root_lba: lba,
        root_checksum: root_checksum(root),
    })
}

#[cfg(test)]
use bnix_rootfs::publication_guard::{Error as GuardError, FlushKind, GuardCore, Snapshot};

// Neither a current slot number nor an equal generation pair is sufficient.
// Bind the complete exclusive-owner snapshot before comparing the exact live
// wire image. The same binding applies between the first sync and slot zero.
#[cfg(test)]
pub(crate) fn check_patch_owner(observed: Snapshot) -> Result<(), &'static str> {
    let mut page = [0; WIDTH];
    let enrolled = Snapshot {
        slot: 1,
        current: checkpoint_for_slot(8, 1, &mut page)?,
        previous: checkpoint_for_slot(8, 0, &mut page)?,
    };
    if observed != enrolled {
        return Err(BAD);
    }
    Ok(())
}

/// Observe the physical pair only after the caller has received the actual
/// successful flush completion and before it acknowledges that phase. The
/// counts are necessary but insufficient: the exclusive owner still owns
/// the pending reservation, transport, poison and acknowledgement edges.
#[cfg(test)]
pub(crate) fn after_patch_flush<D: BlockDevice>(
    device: &mut D,
    baseline: Snapshot,
    counts: bnix_rootfs::publication_guard::Counts,
    kind: FlushKind,
) -> Result<Snapshot, super::snapshot_reads::PairError<D::Error>> {
    use super::snapshot_reads::{PairError::Rejected, SnapshotReads};

    if device.geometry() != geometry() || authorize_patch_flush(counts).map_err(Rejected)? != kind {
        return Err(Rejected(BAD));
    }
    check_patch_owner(baseline).map_err(Rejected)?;
    let expected = match kind {
        FlushKind::Root => baseline,
        FlushKind::Checkpoint => Snapshot {
            slot: 0,
            current: checkpoint_for_slot(9, 0, &mut [0; WIDTH]).map_err(Rejected)?,
            previous: baseline.current,
        },
    };
    SnapshotReads::new(device).check_pair(expected)
}

// This read-only view cannot reserve a barrier or acknowledge transport.
// An exact count alone could describe a different set. Non-mutating stage
// checks must find all five addresses already acknowledged, in a clean phase
// with no command outstanding. Order and proposals remain per-write checks.
#[cfg(test)]
pub(crate) fn before_patch_root<B: AsRef<[u64]> + AsMut<[u64]>>(
    device: &mut impl BlockDevice,
    guard: &GuardCore<B>,
) -> Result<(), &'static str> {
    if authorize_patch_flush(guard.counts())? != FlushKind::Root
        || device.geometry() != geometry()
        || !(1105..=1109).all(|block| guard.check_stage(block) == Err(GuardError::Duplicate))
    {
        return Err(BAD);
    }
    check_patch_owner(guard.snapshot())?;
    read_patch_prefix(device, None)
}

// Before either boundary the old two slots are still on the reader. Validate
// both complete old roots, the original input pages and the five real staged
// sectors. No projected bytes override reads from the disposable image.
#[cfg(test)]
fn read_patch_prefix(
    device: &mut impl BlockDevice,
    proposed: Option<&[u8; WIDTH]>,
) -> Result<(), &'static str> {
    inspect(device, 8)?;
    let mut page = [0; WIDTH];
    let candidate = checkpoint_for_slot(9, 0, &mut page)?;
    verify(device, candidate.root_lba, &page)?;
    if let Some(record) = proposed {
        candidate.encode(geometry(), &mut page).map_err(|_| BAD)?;
        if record != &page {
            return Err(BAD);
        }
    }
    report_patch::verify_staged(device, &mut page)?;
    patch_pages(device, &mut page)
}

// The host gate receives only counts from the actual guard, never a submitted
// barrier or an inferred acknowledgement. Its phase and poison checks still
// apply separately. No publication operation can be issued through this view.
#[cfg(test)]
pub(crate) fn before_patch_commit(
    device: &mut impl BlockDevice,
    acknowledged: bnix_rootfs::publication_guard::Counts,
    slot: u64,
    proposed: &[u8; WIDTH],
) -> Result<(), &'static str> {
    if (
        acknowledged.writes,
        acknowledged.flushes,
        acknowledged.commits,
    ) != (5, 1, 0)
        || slot != 0
        || device.geometry() != geometry()
    {
        return Err(BAD);
    }
    read_patch_prefix(device, Some(proposed))
}

pub(crate) fn inspect(device: &mut impl BlockDevice, generation: u64) -> Result<(), &'static str> {
    let mut sector = [0; WIDTH];
    for slot in [0, 1] {
        let point = checkpoint_for_slot(generation, slot, &mut sector)?;
        verify(device, point.root_lba, &sector)?;
        point.encode(geometry(), &mut sector).map_err(|_| BAD)?;
        verify(device, slot, &sector)?;
    }
    // The independently encoded oracle retains the original pages as well.
    // Validate the boundary payload separately from this metadata walk.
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
    if generation == 9 {
        // The retained generation still points at both original sectors.
        // Reading only the active file would miss damage under the edit.
        report_patch::preflight(device)?;
    }
    if generation >= 9 {
        // Generation ten retains generation nine, not eight. Its old source
        // sectors may be free, so compare the shared new pages independently.
        for destination in [1105, 1106] {
            report_patch::expected(destination, &mut sector)?;
            verify(device, destination, &sector)?;
        }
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
