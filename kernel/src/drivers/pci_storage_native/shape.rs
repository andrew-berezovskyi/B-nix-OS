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

/// Both pairs already passed the profile checks. A scoped operation either
/// leaves the entire pair alone or publishes once into the other slot while
/// retaining the exact admitted predecessor, including its root checksum.
#[cfg(any(test, feature = "storage-write-service"))]
pub(crate) fn retains_scoped_pair(
    admitted: &bnix_rootfs::publication_guard::Snapshot,
    observed: &bnix_rootfs::publication_guard::Snapshot,
    published: bool,
) -> bool {
    if published {
        observed.slot != admitted.slot && observed.previous == admitted.current
    } else {
        observed == admitted
    }
}

#[cfg(any(
    test,
    feature = "storage-write-service",
    feature = "storage-read-guard"
))]
#[path = "shape/snapshot_reads.rs"]
mod snapshot_reads;
#[cfg(any(
    test,
    feature = "storage-write-service",
    feature = "storage-read-guard"
))]
pub(crate) use snapshot_reads::SnapshotReads;

/// Native profile validation needs both physical copies. General recovery
/// can still return one usable copy with its peer's precise rejection.
pub(crate) fn required_pair(
    device: &mut impl bnix_gpt::block::BlockDevice,
    expected: bnix_gpt::Geometry,
) -> Result<bnix_rootfs::publication_guard::Snapshot, &'static str> {
    if device.geometry() != expected {
        return Err("native-geometry");
    }
    let state =
        bnix_rootfs::recover(device, &mut [0; contract::WIDTH]).map_err(|_| "native-recovery")?;
    Ok(bnix_rootfs::publication_guard::Snapshot {
        slot: state.slot,
        current: state.checkpoint,
        previous: state.other.map_err(|_| "native-peer")?,
    })
}

#[cfg(any(test, feature = "storage-write-service"))]
#[path = "shape/readback.rs"]
mod readback;
#[cfg(any(test, feature = "storage-write-service"))]
pub(crate) use readback::{acknowledge_pair, reserve_checkpoint};
#[cfg(any(test, feature = "storage-write-service"))]
pub(crate) use snapshot_reads::PairError;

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

#[cfg(any(
    feature = "storage-read-guard",
    all(test, feature = "storage-write-service")
))]
#[path = "shape/patch/heap.rs"]
mod heap;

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
mod scoped_pair_tests {
    use super::retains_scoped_pair;
    use bnix_rootfs::{Checkpoint, publication_guard::Snapshot};
    use core::num::NonZeroU64;

    fn record(generation: u64, root_lba: u64) -> Checkpoint {
        Checkpoint {
            volume: [3; 16],
            generation: NonZeroU64::new(generation).unwrap(),
            root_lba,
            root_checksum: 0x1234_5678,
        }
    }

    #[test]
    fn scoped_publication_keeps_the_exact_predecessor_on_both_slot_transitions() {
        for (slot, old, new) in [
            (1, record(12, 8), record(13, 18)),
            (0, record(13, 17), record(14, 4)),
        ] {
            let admitted = Snapshot {
                slot,
                current: old,
                previous: if slot == 1 {
                    record(7, 2)
                } else {
                    record(12, 8)
                },
            };
            let mut observed = Snapshot {
                slot: slot ^ 1,
                current: new,
                previous: old,
            };
            assert!(retains_scoped_pair(&admitted, &observed, true));
            assert!(!retains_scoped_pair(&admitted, &observed, false));
            observed.slot = slot;
            assert!(!retains_scoped_pair(&admitted, &observed, true));
            observed.slot ^= 1;
            // Unchanged generation, root LBA and volume, different checksum.
            observed.previous.root_checksum ^= 1;
            assert!(!retains_scoped_pair(&admitted, &observed, true));
        }
    }

    #[test]
    fn reopened_range_with_no_mutation_requires_the_entire_admitted_pair() {
        let admitted = Snapshot {
            slot: 0,
            current: record(13, 18),
            previous: record(12, 8),
        };
        // Range replay can begin Published without issuing a single command.
        assert!(retains_scoped_pair(&admitted, &admitted, false));
        assert!(!retains_scoped_pair(&admitted, &admitted, true));
        let mut observed = admitted;
        observed.previous.root_checksum ^= 1;
        assert!(!retains_scoped_pair(&admitted, &observed, false));
        observed = admitted;
        observed.current.root_checksum ^= 1;
        assert!(!retains_scoped_pair(&admitted, &observed, false));
        observed = admitted;
        observed.slot ^= 1;
        assert!(!retains_scoped_pair(&admitted, &observed, false));
    }
}

#[cfg(test)]
#[path = "shape/tests.rs"]
mod tests;
