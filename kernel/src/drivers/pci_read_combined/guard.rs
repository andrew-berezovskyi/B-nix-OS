//! Read-only planning on the already validated current and retained trees.
//! The owner lends only partition reads, metadata scratch and immutable maps.

use super::{
    BYTES, Inventory, Owner, Snapshot, contract, inventory, preflight, release_rejected_mount,
    storage_native::{self, patch},
};
use alloc::vec::Vec;
use bnix_gpt::block::BlockDevice;
use bnix_rootfs::{
    file_write::PlannerRead, publication_guard::Counts, space::Extent, volume_read::PathScratch,
};

#[cfg(any(feature = "storage-write-service", feature = "vm-test"))]
compile_error!("the storage read guard requires an exclusive ordinary read-only build");

pub(super) struct Scans<'a> {
    pub(super) peer_root: &'a [u8; BYTES],
    pub(super) current: &'a inventory::Summary,
    pub(super) previous: &'a inventory::Summary,
}

#[inline(never)]
pub(super) fn mount<'device, 'root, D: BlockDevice>(
    device: &'device mut D,
    mounted_root: &'root mut [u8; BYTES],
    state: Snapshot,
    inventory: &mut Inventory,
    retained: &mut Vec<Extent>,
    scans: Scans<'_>,
    limits: &contract::Scratch,
) -> Result<Owner<'device, 'root, D>, &'static str> {
    let geometry = device.geometry();
    let Scans {
        peer_root,
        current: selected,
        previous,
    } = scans;
    let lookup = limits.lookup;
    let mut root = [0; BYTES];
    root.copy_from_slice(inventory.scratch().root);
    let verified = patch::validate(
        geometry,
        state,
        [(&root, selected), (peer_root, previous)],
        inventory.banks(retained),
        lookup,
    )?;
    // Avoid a late growth request with four maps and the planner already live.
    // Reserve the real mounted owner, not a surrogate allocation.
    let initial = crate::memory::heap::usage();
    let owner = super::super::reserve_native_owner()?;
    let before = crate::memory::heap::usage();
    if before.live_bytes.checked_sub(initial.live_bytes) != Some(8192)
        || before.allocations.checked_sub(initial.allocations) != Some(1)
    {
        return Err("combined-owner-heap");
    }
    let guard = verified.heap_guard().map_err(|error| match error {
        bnix_rootfs::publication_guard::HeapError::Allocation => "combined-guard-allocation",
        bnix_rootfs::publication_guard::HeapError::Guard(_) => "combined-guard-inventory",
    })?;
    let held = crate::memory::heap::usage();
    verified.check_stages(&guard, &patch::REPORT_STAGES)?;
    // The bound prefix slices are no longer needed: the guard copied each
    // retained map. Reserve both extra buffers before detaching any array.
    let enrollment = verified.enrollment;
    let mut index = storage_native::filled(lookup, None)?;
    let mut sectors = storage_native::filled(preflight::SECTORS, [0u8; BYTES])?;
    let active = crate::memory::heap::usage();
    let mut arrays = enrollment
        .take(inventory.banks(retained))
        .ok_or("combined-guard-owner")?;
    let identity = arrays.identity();
    // Reuse the inventory leaf and inode sectors for canonical path lookup.
    // No early exit between take and restore, including ordinary I/O errors.
    let scan = inventory.scratch();
    let result = preflight::check(
        &mut PlannerRead::new(device),
        state,
        arrays.scratch(),
        PathScratch {
            index: &mut index,
            extents: &mut [super::EMPTY_EXTENT; 8],
            sector: scan.leaf,
            inode: scan.inode,
        },
        &mut sectors,
    );
    let same = arrays.identity() == identity;
    if !enrollment.restore(inventory.banks(retained), arrays) || !same {
        return Err("combined-guard-owner");
    }
    let preview = result?;
    if preview.stages != patch::REPORT_STAGES {
        return Err("combined-stage-order");
    }
    // Check the actual paired claim prefixes again after the independent
    // preparation scans. The owner must be intact before mount admission.
    let current = contract::TreeView::from_scan(state.current, &root, selected, &inventory.claims)?;
    let peer = contract::TreeView::from_scan(state.previous, peer_root, previous, retained)?;
    contract::check_views(
        geometry,
        state.slot,
        &current,
        &peer,
        &contract::resources(9),
    )?;
    if guard.snapshot() != state || guard.finish() != Ok(Counts::default()) {
        return Err("combined-guard-state");
    }
    let (claims, next_claims) = patch::mount_budget(inventory.banks(retained), index.len())?;
    // The immutable reader performs its own recovery and full scan while
    // both banks, all maps and every preview buffer still belong to us.
    let mut owner = super::super::mount_reserved(
        owner,
        device,
        mounted_root,
        inventory,
        contract::VOLUME,
        state,
        limits.scan,
    )?;
    let mounted = crate::memory::heap::usage();
    let reader = &mut owner[0];
    if reader.checkpoint() != state.current || reader.summary() != selected {
        return release_rejected_mount(reader, [false; 2], "combined-reopen-mount");
    }
    // MountedVolume::mount reused our current scan. Validate its *new*
    // prefix and the surviving companion before discarding either map.
    let verify = || {
        let current = contract::TreeView::from_scan(
            reader.checkpoint(),
            &root,
            reader.summary(),
            &inventory.claims,
        )?;
        let peer = contract::TreeView::from_scan(state.previous, peer_root, previous, retained)?;
        contract::check_views(
            geometry,
            state.slot,
            &current,
            &peer,
            &contract::resources(9),
        )?;
        if guard.snapshot() != state || guard.finish() != Ok(Counts::default()) {
            return Err("combined-guard-state");
        }
        if (mounted.live_bytes, mounted.allocations) != (active.live_bytes, active.allocations) {
            return Err("combined-mount-heap");
        }
        Ok(())
    };
    if let Err(reason) = verify() {
        return release_rejected_mount(reader, [false; 2], reason);
    }
    drop(sectors);
    drop(index);
    let retired = crate::memory::heap::usage();
    let bytes = active.live_bytes.checked_sub(held.live_bytes);
    let allocations = active.allocations.checked_sub(held.allocations);
    if bytes != Some(20_480)
        || allocations != Some(2)
        || (retired.live_bytes, retired.allocations) != (held.live_bytes, held.allocations)
    {
        return release_rejected_mount(reader, [false; 2], "combined-preview-heap");
    }
    drop(guard);
    let after = crate::memory::heap::usage();
    if held.live_bytes.checked_sub(before.live_bytes) != Some(65_536)
        || held.allocations.checked_sub(before.allocations) != Some(4)
        || (before.live_bytes, before.allocations) != (after.live_bytes, after.allocations)
    {
        return release_rejected_mount(reader, [false; 2], "combined-guard-heap");
    }
    let [first, last, inode, page, root] = preview.stages;
    crate::arch::serial::line(format_args!(
        "BNIX_STORAGE_COMBINED_PREFLIGHT_RO generation={} peer={} report={} offset={} length={} data_start={} data_end={} inode={} index={} root={} lookup={} budget={} scratch_bytes={} scratch_allocations={} restored=1 read_only=1 data_checked={}",
        state.current.generation.get(),
        state.previous.generation.get(),
        preview.inode,
        preview.offset,
        preview.length,
        first,
        last + 1,
        inode,
        page,
        root,
        lookup,
        preview.scan,
        active.live_bytes - held.live_bytes,
        active.allocations - held.allocations,
        preview.data_checked,
    ));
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
    crate::arch::serial::line(format_args!(
        "BNIX_STORAGE_COMBINED_MOUNT_RO generation={} claims={} next_claims={} next_refused=1 live_before={} live_mounted={} live_after={} allocations_before={} allocations_mounted={} allocations_after={}",
        state.current.generation.get(),
        claims,
        next_claims,
        initial.live_bytes,
        mounted.live_bytes,
        after.live_bytes,
        initial.allocations,
        mounted.allocations,
        after.allocations,
    ));
    Ok(owner)
}
