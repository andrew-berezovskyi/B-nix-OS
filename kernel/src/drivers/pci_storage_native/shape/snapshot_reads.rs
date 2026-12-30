//! Single-sector reads shared by native mount and pre-publication checks.

use super::contract;

/// A single native snapshot precedes guard installation or verifies a
/// publication. RootFS still evaluates both copies, but a failed transfer
/// ends physical submissions for this snapshot, including the peer probe.
pub(crate) struct SnapshotReads<'a, D> {
    device: &'a mut D,
    retired: bool,
}

impl<'a, D> SnapshotReads<'a, D> {
    pub(crate) fn new(device: &'a mut D) -> Self {
        Self {
            device,
            retired: false,
        }
    }
}

impl<D: bnix_gpt::block::BlockDevice> bnix_gpt::block::BlockDevice for SnapshotReads<'_, D> {
    // Some preserves the first device error. None is a local refusal.
    type Error = Option<D::Error>;

    fn geometry(&self) -> bnix_gpt::Geometry {
        self.device.geometry()
    }

    fn read_blocks(
        &mut self,
        range: core::ops::Range<u64>,
        output: &mut [u8],
    ) -> Result<usize, Self::Error> {
        // All native snapshot metadata is read one sector at a time.
        if self.retired
            || range.end.checked_sub(range.start) != Some(1)
            || range.end > self.geometry().block_count()
            || output.len() != self.geometry().block_bytes() as usize
        {
            return Err(None);
        }
        let result = self.device.read_blocks(range, output);
        if !matches!(&result, Ok(count) if *count == output.len()) {
            self.retired = true;
        }
        result.map_err(Some)
    }
}

/// Preserve the first transport error for callers that can propagate it.
/// The existing precommit interface retains its stable diagnostic strings.
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum PairError<E> {
    Device(E),
    Rejected(&'static str),
}

/// Re-read both physical checkpoint records and the roots they name after
/// the first barrier and candidate scan, immediately before reserving a slot.
/// A good surviving copy is enough for recovery, never for publication.
impl<D: bnix_gpt::block::BlockDevice> SnapshotReads<'_, D> {
    // The read guard and its host fixture use stable string diagnostics.
    // The native writer calls check_pair directly for typed transport errors.
    #[cfg_attr(not(test), cfg(feature = "storage-read-guard"))]
    pub(crate) fn verify_pair(
        self,
        expected: bnix_rootfs::publication_guard::Snapshot,
    ) -> Result<(), &'static str> {
        self.check_pair(expected)
            .map(|_| ())
            .map_err(|error| match error {
                PairError::Device(_) => "native-precommit-read",
                PairError::Rejected(reason) => reason,
            })
    }

    pub(crate) fn check_pair(
        mut self,
        expected: bnix_rootfs::publication_guard::Snapshot,
    ) -> Result<bnix_rootfs::publication_guard::Snapshot, PairError<D::Error>> {
        use PairError::Rejected;
        use bnix_rootfs::{CopyError::Device, RecoveryError::BothInvalid};
        let recovered = bnix_rootfs::recover(&mut self, &mut [0; contract::WIDTH]);
        if self.retired {
            // Recovery can hide a failed second transfer behind a usable
            // first slot. A retired reader cannot submit another physical
            // request, so at most one device error can contain a cause.
            return Err(match recovered {
                Ok(bnix_rootfs::Recovered {
                    other: Err(Device(Some(error))),
                    ..
                }) => PairError::Device(error),
                Err(BothInvalid(Device(Some(error)), _) | BothInvalid(_, Device(Some(error)))) => {
                    PairError::Device(error)
                }
                _ => Rejected("native-precommit-read"),
            });
        }
        let found = recovered.map_err(|_| Rejected("native-precommit-recovery"))?;
        let observed = bnix_rootfs::publication_guard::Snapshot {
            slot: found.slot,
            current: found.checkpoint,
            previous: found
                .other
                .map_err(|_| Rejected("native-precommit-snapshot"))?,
        };
        if observed != expected {
            return Err(Rejected("native-precommit-snapshot"));
        }
        Ok(observed)
    }
}
