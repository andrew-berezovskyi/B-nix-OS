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

/// Re-read both physical checkpoint records and the roots they name after
/// the first barrier and candidate scan, immediately before reserving a slot.
/// A good surviving copy is enough for recovery, never for publication.
impl<D: bnix_gpt::block::BlockDevice> SnapshotReads<'_, D> {
    pub(crate) fn verify_pair(
        mut self,
        expected: bnix_rootfs::publication_guard::Snapshot,
    ) -> Result<(), &'static str> {
        let recovered = bnix_rootfs::recover(&mut self, &mut [0; contract::WIDTH]);
        if self.retired {
            return Err("native-precommit-read");
        }
        let found = recovered.map_err(|_| "native-precommit-recovery")?;
        if found.slot != expected.slot
            || found.checkpoint != expected.current
            || found.other.ok() != Some(expected.previous)
        {
            return Err("native-precommit-snapshot");
        }
        Ok(())
    }
}
