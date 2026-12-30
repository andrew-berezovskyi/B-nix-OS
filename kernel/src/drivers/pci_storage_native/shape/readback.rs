//! Final checkpoint FLUSH readback under the existing native profile.

use super::{PairError, SnapshotReads, required_pair};
use bnix_gpt::{Geometry, block::BlockDevice};
use bnix_rootfs::publication_guard::{GuardCore, Snapshot};

#[path = "readback/capture.rs"]
mod capture;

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
