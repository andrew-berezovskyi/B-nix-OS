//! Single-use, read-only publication-map preflight on the already scanned trees.
//! This helper has no device handle, staged requests or writable callback.

use super::{BYTES, Inventory, Snapshot, contract, inventory, storage_native::patch};
use alloc::vec::Vec;
use bnix_gpt::Geometry;
use bnix_rootfs::{publication_guard::Counts, space::Extent};

#[cfg(any(feature = "storage-write-service", feature = "vm-test"))]
compile_error!("the storage read guard requires an exclusive ordinary read-only build");

#[inline(never)]
pub(super) fn verify(
    geometry: Geometry,
    state: Snapshot,
    inventory: &mut Inventory,
    retained: &mut Vec<Extent>,
    peer_root: &[u8; BYTES],
    summaries: [&inventory::Summary; 2],
    lookup: usize,
) -> Result<(), &'static str> {
    let [selected, previous] = summaries;
    let mut root = [0; BYTES];
    root.copy_from_slice(inventory.scratch().root);
    let verified = patch::validate(
        geometry,
        state,
        [(&root, selected), (peer_root, previous)],
        inventory.banks(retained),
        lookup,
    )?;
    let before = crate::memory::heap::usage();
    let guard = verified.heap_guard().map_err(|error| match error {
        bnix_rootfs::publication_guard::HeapError::Allocation => "combined-guard-allocation",
        bnix_rootfs::publication_guard::HeapError::Guard(_) => "combined-guard-inventory",
    })?;
    let held = crate::memory::heap::usage();
    verified.check_stages(&guard, &patch::REPORT_STAGES)?;
    // Revalidate the completed owner prefixes through the ordered bound banks.
    // Restore every bank before propagating a metadata failure. This closure
    // never receives a device, writer or publication authority.
    let enrollment = verified.enrollment;
    let mut arrays = enrollment
        .take(inventory.banks(retained))
        .ok_or("combined-guard-owner")?;
    let identity = arrays.identity();
    let scratch = arrays.scratch();
    let current =
        contract::TreeView::from_scan(state.current, &root, selected, scratch.current_claims);
    let peer =
        contract::TreeView::from_scan(state.previous, peer_root, previous, scratch.previous_claims);
    let result = current.and_then(|current| {
        peer.and_then(|peer| {
            contract::check_views(
                geometry,
                state.slot,
                &current,
                &peer,
                &contract::resources(9),
            )
        })
    });
    let same = arrays.identity() == identity;
    if !enrollment.restore(inventory.banks(retained), arrays) || !same {
        return Err("combined-guard-owner");
    }
    result?;
    if guard.snapshot() != state || guard.finish() != Ok(Counts::default()) {
        return Err("combined-guard-state");
    }
    drop(guard);
    let after = crate::memory::heap::usage();
    if held.live_bytes.checked_sub(before.live_bytes) != Some(65_536)
        || held.allocations.checked_sub(before.allocations) != Some(4)
        || (before.live_bytes, before.allocations) != (after.live_bytes, after.allocations)
    {
        return Err("combined-guard-heap");
    }
    crate::arch::serial::line(format_args!(
        "BNIX_STORAGE_COMBINED_GUARD_RO generation={} peer={} capacity={} current={} previous={} maps=4 lookup={} writes=0 flushes=0 commits=0 live_before={} live_held={} live_after={} allocations_before={} allocations_held={} allocations_after={}",
        state.current.generation.get(),
        state.previous.generation.get(),
        inventory.claims.len(),
        selected.extent_count,
        previous.extent_count,
        lookup,
        before.live_bytes,
        held.live_bytes,
        after.live_bytes,
        before.allocations,
        held.allocations,
        after.allocations,
    ));
    Ok(())
}
