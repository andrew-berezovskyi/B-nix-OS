//! A single observation across metadata scans that erase device errors.

use super::{PairError, SnapshotReads};
use bnix_gpt::{Geometry, block::BlockDevice};
use core::ops::Range;

enum Failure<E> {
    Device(E),
    Short,
}

/// Recovery and the enrolled tree verifiers return stable strings. Retain
/// the underlying, potentially non-Copy transport cause across both steps.
/// SnapshotReads already prevents any physical fallback after a failed read.
pub(crate) struct Readback<'a, D: BlockDevice> {
    reads: SnapshotReads<'a, D>,
    failure: Option<Failure<D::Error>>,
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
                self.failure = Some(Failure::Short);
                Err(())
            }
            Err(Some(error)) => {
                self.failure = Some(Failure::Device(error));
                Err(())
            }
        }
    }
}

/// A usable copy or a later format refusal cannot supersede the first
/// physical failure. No transfer may be repeated within this observation.
pub(super) fn inspect<D: BlockDevice, T>(
    device: &mut D,
    short: &'static str,
    check: impl FnOnce(&mut Readback<'_, D>) -> Result<T, &'static str>,
) -> Result<T, PairError<D::Error>> {
    let mut reader = Readback {
        reads: SnapshotReads::new(device),
        failure: None,
    };
    let observed = check(&mut reader);
    match reader.failure {
        Some(Failure::Device(error)) => Err(PairError::Device(error)),
        Some(Failure::Short) => Err(PairError::Rejected(short)),
        None => observed.map_err(PairError::Rejected),
    }
}
