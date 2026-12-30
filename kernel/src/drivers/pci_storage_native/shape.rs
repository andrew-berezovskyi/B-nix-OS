//! Partition-relative root metadata bounds for the ordinary native inventory.
//! This helper admits no endpoint or mutation. The caller still scans the full
//! tree and applies its exact enrolled profile shape and byte predicates.

extern crate alloc;

use self::alloc::vec::Vec;
#[path = "shape/layout.rs"]
mod layout;
pub(crate) use layout::{Demand, Pair, contract};

#[cfg(any(
    test,
    feature = "storage-write-service",
    feature = "storage-read-guard"
))]
#[path = "shape/planner.rs"]
pub(crate) mod planner;

#[cfg(any(test, feature = "storage-write-service"))]
#[path = "shape/planner/workspace.rs"]
mod workspace;

/// A single native snapshot precedes guard installation or verifies a
/// publication. RootFS still evaluates both copies, but a failed transfer
/// ends physical submissions for this snapshot, including the peer probe.
#[cfg(any(test, feature = "storage-write-service"))]
pub(crate) struct SnapshotReads<'a, D> {
    device: &'a mut D,
    retired: bool,
}

#[cfg(any(test, feature = "storage-write-service"))]
impl<'a, D> SnapshotReads<'a, D> {
    pub(crate) fn new(device: &'a mut D) -> Self {
        Self {
            device,
            retired: false,
        }
    }
}

#[cfg(any(test, feature = "storage-write-service"))]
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
#[cfg(any(test, feature = "storage-write-service"))]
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

/// Recovery may try the other checkpoint after a read error. Retire the
/// physical owner and its independent publication maps on transport failure
/// before that fallback can submit another command. An exactly transferred
/// sector can still contain invalid metadata; only RootFS decides that case.
#[cfg(any(test, feature = "storage-write-service"))]
pub(crate) fn guarded_read<B: AsRef<[u64]> + AsMut<[u64]>, E>(
    poisoned: &mut bool,
    guard: &mut bnix_rootfs::publication_guard::GuardCore<B>,
    expected: Option<usize>,
    max_bytes: usize,
    output: &mut [u8],
    refused: E,
    submit: impl FnOnce(&mut [u8]) -> Result<usize, E>,
) -> Result<usize, E> {
    if *poisoned || output.is_empty() || output.len() > max_bytes || expected != Some(output.len())
    {
        return Err(refused);
    }
    // Keep any short count for the BlockDevice caller's exact transfer error.
    let result = submit(output);
    if !matches!(&result, Ok(actual) if Some(*actual) == expected) {
        *poisoned = true;
        guard.poison();
    }
    result
}

// Only the explicit read-only preflight may exercise the first-patch
// inventory contract in a guest. This does not opt in to writable PCI.
#[cfg(any(test, feature = "storage-read-guard"))]
#[path = "shape/patch.rs"]
pub(crate) mod patch;

// All enrolled native roots have a single 512-byte index page. Every non-root
// identity fits one 16-byte entry and can claim up to 29 payload extents.
pub(crate) const SINGLE_PAGE: Demand = {
    const ENTRIES: usize = (512 - 32 - 4) / 16;
    Demand {
        nodes: ENTRIES,
        jobs: ENTRIES,
        claims: 4 + ENTRIES * 29,
    }
};

pub(crate) fn filled<T: Clone>(length: usize, value: T) -> Result<Vec<T>, &'static str> {
    let mut buffer = Vec::new();
    buffer
        .try_reserve_exact(length)
        .map_err(|_| "native-inventory-allocation")?;
    buffer.resize(length, value);
    Ok(buffer)
}

#[cfg(test)]
#[path = "shape/tests.rs"]
mod tests;
