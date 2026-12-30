//! Read-only, bounded slot-zero predicate for the enrolled 8 -> 9 proposal.
//! Only the disposable mounted host caller binds this module. It receives
//! no writable transport, barrier completion or checkpoint reservation.

use super::{PairError, SnapshotReads, capture, contract::WIDTH, preflight, wire};
use bnix_gpt::block::BlockDevice;
use bnix_rootfs::{
    file_write::PlannerScratch,
    publication_guard::{GuardCore, Snapshot},
    space::Extent,
};

// Run real recovery separately from the canonical wire oracle. Even if a
// single good slot permits reopening, publication requires the complete pair.
pub(super) fn recovered(
    media: &mut impl BlockDevice,
) -> core::result::Result<Snapshot, &'static str> {
    let state =
        bnix_rootfs::recover(media, &mut [0; WIDTH]).map_err(|_| "combined-host-recovery")?;
    Ok(Snapshot {
        slot: state.slot,
        current: state.checkpoint,
        previous: state.other.map_err(|_| "combined-host-peer")?,
    })
}

pub(super) fn verify_owner<D: BlockDevice>(
    device: &mut D,
    expected: Snapshot,
) -> Result<(), PairError<D::Error>> {
    capture::inspect(device, "combined-host-peer", |reader| {
        let observed = recovered(reader)?;
        if observed != expected {
            return Err("combined-host-owner");
        }
        wire::check_patch_owner(expected)
    })
}

/// The selected prefix borrows the actual reusable bank. On failure the
/// caller must poison the owner; on success it still owes begin_checkpoint
/// with the same proposal and prefix before submitting any checkpoint I/O.
pub(super) fn candidate_claims<'a, D: BlockDevice, B: AsRef<[u64]> + AsMut<[u64]>>(
    device: &mut D,
    guard: &mut GuardCore<B>,
    lba: u64,
    record: &[u8; WIDTH],
    mut banks: PlannerScratch<'a>,
    pages: &mut [&mut [u8; WIDTH]; 4],
) -> Result<&'a [Extent], PairError<D::Error>> {
    use PairError::Rejected;

    let baseline = guard.snapshot();
    verify_owner(device, baseline)?;
    capture::inspect(device, "combined-wire", |reader| {
        wire::before_patch_commit(reader, guard.counts(), lba, record)
    })?;
    let candidate = guard
        .checkpoint_candidate(lba, record)
        .map_err(|_| Rejected("combined-host-checkpoint-candidate"))?;
    let next = Snapshot {
        slot: baseline.slot ^ 1,
        current: candidate,
        previous: baseline.current,
    };
    // Reload the physical candidate and its real peer. Retained generation
    // eight must protect root 1109 instead of two, even with the same count.
    let [selected, retained] = capture::inspect(device, "combined-preview-inventory", |reader| {
        preflight::scan_pair(reader, next, &mut banks, pages)
    })?;
    if (selected.extent_count, retained.extent_count) != (1023, 1021) {
        return Err(Rejected("combined-host-pair-counts"));
    }
    // Both inventories follow captured roots. At the last physical check
    // only the original slots and their complete roots can authorize reuse.
    SnapshotReads::new(device).check_pair(baseline)?;
    Ok(&banks.current_claims[..selected.extent_count])
}
