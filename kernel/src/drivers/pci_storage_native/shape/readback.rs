//! Typed inventory and pair observations around the physical checkpoint write.

use super::{PairError, SnapshotReads, required_pair};
use bnix_gpt::{Geometry, block::BlockDevice};
use bnix_rootfs::{
    Checkpoint,
    publication_guard::{GuardCore, Snapshot},
    space::Extent,
};

#[path = "readback/capture.rs"]
mod capture;

/// The root FLUSH has completed. Scan the proposed tree once, then bind the
/// original physical pair again before reserving the checkpoint. The claim
/// prefix borrows the owner's inventory, never this transient reader.
pub(crate) fn reserve_checkpoint<'a, D: BlockDevice, B: AsRef<[u64]> + AsMut<[u64]>>(
    device: &mut D,
    guard: &mut GuardCore<B>,
    slot: u64,
    sector: &[u8],
    scan: impl FnOnce(
        &mut capture::Readback<'_, D>,
        Checkpoint,
        Checkpoint,
    ) -> Result<&'a [Extent], &'static str>,
) -> Result<(), PairError<D::Error>> {
    use PairError::Rejected;
    let candidate = guard
        .checkpoint_candidate(slot, sector)
        .map_err(|_| Rejected("native-checkpoint-candidate"))?;
    let baseline = guard.snapshot();
    let claims = capture::inspect(device, "native-precommit-read", |reader| {
        scan(reader, candidate, baseline.current)
    })
    .inspect_err(|_| guard.poison())?;
    // Inventory follows a captured pair and cannot establish that staging
    // left the physical slots intact. A failed transfer above never gets here.
    SnapshotReads::new(device)
        .check_pair(baseline)
        .inspect_err(|_| guard.poison())?;
    guard
        .begin_checkpoint(slot, sector, claims)
        .map_err(|_| Rejected("native-checkpoint-admission"))
}

/// Called only after a successful physical checkpoint FLUSH. Require the
/// existing profile scan before the guard rotates either ownership map.
pub(crate) fn acknowledge_pair<D: BlockDevice, B: AsRef<[u64]> + AsMut<[u64]>>(
    device: &mut D,
    guard: &mut GuardCore<B>,
    expected: Geometry,
    inspect: impl FnOnce(&mut capture::Readback<'_, D>, Snapshot) -> Result<(), &'static str>,
) -> Result<(), PairError<D::Error>> {
    let observed = capture::inspect(device, "native-final-read", |reader| {
        let state = required_pair(reader, expected)?;
        inspect(reader, state)?;
        Ok(state)
    })
    .inspect_err(|_| guard.poison())?;
    guard
        .ack_final_flush(observed)
        .map_err(|_| PairError::Rejected("native-final-flush-ack"))
}
