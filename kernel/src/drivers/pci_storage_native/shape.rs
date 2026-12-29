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
