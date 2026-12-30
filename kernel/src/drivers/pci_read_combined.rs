//! One read-only synthetic 0x43 volume. Never used by writable admission.
use super::{
    BYTES, BlockDevice, EMPTY_EXTENT, FrameAllocator, Inventory, MountedVolume, Snapshot, Tables,
    inventory, recover, release_rejected_mount, run_read_callback,
    storage_native::{
        self,
        contract::{self, TreeView},
    },
};

#[path = "pci_storage_native/shape/wire.rs"]
mod wire;

// Import the same source projection as the portable planner test. It takes
// a read-only partition and never inspects staged sectors on fresh media.
#[cfg(feature = "storage-read-guard")]
use contract::WIDTH;
#[cfg(feature = "storage-read-guard")]
#[path = "pci_storage_native/shape/wire/report_patch.rs"]
mod report_patch;

#[cfg(feature = "storage-read-guard")]
#[path = "pci_read_combined/guard.rs"]
mod guard;
#[cfg(feature = "storage-read-guard")]
#[path = "pci_read_combined/preflight.rs"]
mod preflight;

pub(super) const DISK_BLOCKS: u64 = 143_360;
pub(super) const LAST: u64 = 64 + 131_072 - 1;

type Owner<'device, 'root, D> = alloc::vec::Vec<MountedVolume<'device, 'root, D, 8, 8>>;

#[inline(never)]
fn validate<'device, 'root, D: BlockDevice>(
    device: &'device mut D,
    root: &'root mut [u8; BYTES],
    inventory: &mut Inventory,
    state: &Snapshot,
    limits: &contract::Scratch,
) -> Result<(inventory::Summary, Owner<'device, 'root, D>), &'static str> {
    // Only the claims and root sector must survive the second scan. Keep
    // the selected bank in place for the later independent mounted scan.
    let mut peer_claims = storage_native::filled(limits.previous_claims, EMPTY_EXTENT)?;
    let peer_summary = inventory::scan(
        device,
        state.previous,
        Some(state.current),
        inventory::Scratch {
            claims: &mut peer_claims,
            ..inventory.scratch()
        },
        limits.scan,
    )
    .map_err(|_| "combined-inventory")?;
    let mut peer_root = [0; BYTES];
    peer_root.copy_from_slice(inventory.scratch().root);
    let retained = TreeView::from_scan(state.previous, &peer_root, &peer_summary, &peer_claims)?;
    let summary = inventory::scan(
        device,
        state.current,
        Some(state.previous),
        inventory.scratch(),
        limits.scan,
    )
    .map_err(|_| "combined-inventory")?;
    let scratch = inventory.scratch();
    let selected = TreeView::from_scan(state.current, scratch.root, &summary, scratch.claims)?;
    contract::check_views(device.geometry(), state.slot, &selected, &retained, limits)?;
    wire::inspect(device, state.current.generation.get())?;
    #[cfg(feature = "storage-read-guard")]
    report_patch::preflight(device)?;
    #[cfg(feature = "storage-read-guard")]
    let owner = guard::mount(
        device,
        root,
        *state,
        inventory,
        &mut peer_claims,
        guard::Scans {
            peer_root: &peer_root,
            current: &summary,
            previous: &peer_summary,
        },
        limits,
    )?;
    #[cfg(not(feature = "storage-read-guard"))]
    let owner = {
        drop(peer_claims);
        super::prepare_native_mount(device, root, inventory, contract::VOLUME, limits.scan)?
    };
    Ok((summary, owner))
}

#[inline(never)]
pub(super) fn mount<T, D: BlockDevice>(
    device: &mut D,
    tables: &Tables,
    frames: &mut FrameAllocator<'_>,
    operation: impl FnOnce(
        &mut MountedVolume<'_, '_, D, 8, 8>,
        &Tables,
        &mut FrameAllocator<'_>,
    ) -> Result<T, &'static str>,
) -> Result<(T, Option<storage_native::Evidence>), &'static str> {
    if device.geometry() != contract::geometry() {
        return Err("combined-geometry");
    }
    let recovered = recover(device, &mut [0; BYTES]).map_err(|_| "combined-recovery")?;
    let state = Snapshot {
        slot: recovered.slot,
        current: recovered.checkpoint,
        previous: recovered.other.map_err(|_| "combined-peer")?,
    };
    let generation = state.current.generation.get();
    if !(8..=10).contains(&generation)
        || state.current.volume != contract::VOLUME
        || state.previous.volume != contract::VOLUME
    {
        return Err("combined-identity");
    }
    #[cfg(feature = "storage-read-guard")]
    if generation != 8 {
        return Err("combined-initial-generation");
    }
    let limits = contract::resources(generation);
    #[cfg(feature = "storage-read-guard")]
    let limits = contract::Scratch {
        // Keep the existing generation-eight reader and path budgets. Only
        // the two claim banks receive the two additional spare scan records.
        planner: contract::resources(9).planner,
        previous_claims: contract::resources(9).previous_claims,
        ..limits
    };
    let mut inventory = Inventory::with_capacity(
        limits.planner.nodes,
        limits.planner.jobs,
        limits.planner.claims,
    )?;
    let mut root = [0; BYTES];
    let (summary, mut owner) = validate(device, &mut root, &mut inventory, &state, &limits)?;
    let mounted = &mut owner[0];
    drop(inventory);
    if mounted.checkpoint() != state.current || *mounted.summary() != summary {
        return release_rejected_mount(mounted, [false; 2], "combined-reopen-mount");
    }
    let result = run_read_callback(mounted, tables, frames, operation)?;
    Ok((result, Some(storage_native::Evidence::new(state, &summary))))
}
