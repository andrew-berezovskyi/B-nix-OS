//! Final checkpoint FLUSH readback under the existing native profile.

use super::{PairError, SnapshotReads, required_pair};
use bnix_gpt::{Geometry, block::BlockDevice};
use bnix_rootfs::publication_guard::{GuardCore, Snapshot};
use core::ops::Range;

/// Recovery and the enrolled tree verifiers return stable strings. Retain
/// the underlying, potentially non-Copy transport cause across both steps.
/// SnapshotReads already prevents any physical fallback after a failed read.
pub(crate) struct Readback<'a, D: BlockDevice> {
    reads: SnapshotReads<'a, D>,
    failure: Option<PairError<D::Error>>,
}

impl<D: BlockDevice> BlockDevice for Readback<'_, D> {
    type Error = ();

    fn geometry(&self) -> Geometry {
        self.reads.geometry()
    }

    fn read_blocks(&mut self, range: Range<u64>, output: &mut [u8]) -> Result<usize, ()> {
        if self.failure.is_some() {
            return Err(());
        }
        match self.reads.read_blocks(range, output) {
            Ok(actual) if actual == output.len() => Ok(actual),
            Ok(_) | Err(None) => {
                self.failure = Some(PairError::Rejected("native-final-read"));
                Err(())
            }
            Err(Some(error)) => {
                self.failure = Some(PairError::Device(error));
                Err(())
            }
        }
    }
}

/// Called only after a successful physical checkpoint FLUSH. Require the
/// existing profile scan before the guard rotates either ownership map.
pub(crate) fn acknowledge_pair<D: BlockDevice, B: AsRef<[u64]> + AsMut<[u64]>>(
    device: &mut D,
    guard: &mut GuardCore<B>,
    expected: Geometry,
    inspect: impl FnOnce(&mut Readback<'_, D>, Snapshot) -> Result<(), &'static str>,
) -> Result<(), PairError<D::Error>> {
    let mut reader = Readback {
        reads: SnapshotReads::new(device),
        failure: None,
    };
    let observed = required_pair(&mut reader, expected).and_then(|state| {
        inspect(&mut reader, state)?;
        Ok(state)
    });
    if let Some(error) = reader.failure {
        guard.poison();
        return Err(error);
    }
    let observed = observed.map_err(|reason| {
        guard.poison();
        PairError::Rejected(reason)
    })?;
    guard
        .ack_final_flush(observed)
        .map_err(|_| PairError::Rejected("native-final-flush-ack"))
}
