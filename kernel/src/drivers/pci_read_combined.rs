//! One read-only synthetic 0x43 volume. Never used by writable admission.
use super::{
    BYTES, BlockDevice, Checkpoint, EMPTY_EXTENT, FrameAllocator, Inventory, MountedVolume,
    Snapshot, Tables, inventory, prepare_native_mount, recover, release_rejected_mount,
    run_read_callback,
    storage_native::{
        self,
        contract::{self, Tree},
    },
};

#[path = "pci_storage_native/shape/wire.rs"]
mod wire;

pub(super) const DISK_BLOCKS: u64 = 143_360;
pub(super) const LAST: u64 = 64 + 131_072 - 1;

#[inline(never)]
fn scan(
    device: &mut impl BlockDevice,
    inventory: &mut Inventory,
    point: Checkpoint,
    other: Checkpoint,
    budget: u32,
) -> Result<Tree, &'static str> {
    let summary = inventory::scan(device, point, Some(other), inventory.scratch(), budget)
        .map_err(|_| "combined-inventory")?;
    let mut sector = [0; BYTES];
    sector.copy_from_slice(inventory.scratch().root);
    let mut claims = core::mem::take(&mut inventory.claims);
    if summary.extent_count > claims.len() {
        return Err("combined-scratch");
    }
    claims.truncate(summary.extent_count);
    Ok(Tree {
        point,
        sector,
        summary,
        claims,
    })
}

#[inline(never)]
fn validate(
    device: &mut impl BlockDevice,
    inventory: &mut Inventory,
    state: &Snapshot,
    limits: &contract::Scratch,
) -> Result<inventory::Summary, &'static str> {
    let retained = scan(
        device,
        inventory,
        state.previous,
        state.current,
        limits.scan,
    )?;
    inventory.claims = storage_native::filled(limits.planner.claims, EMPTY_EXTENT)?;
    let selected = scan(
        device,
        inventory,
        state.current,
        state.previous,
        limits.scan,
    )?;
    contract::check_pair(device.geometry(), state.slot, &selected, &retained, limits)?;
    wire::inspect(device, state.current.generation.get())?;
    // Reuse the selected storage for the independent mounted-owner scan.
    // The retained bank drops before the reader callback.
    inventory.claims = selected.claims;
    Ok(selected.summary)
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
    let limits = contract::resources(generation);
    let mut inventory = Inventory::with_capacity(
        limits.planner.nodes,
        limits.planner.jobs,
        limits.previous_claims,
    )?;
    let summary = validate(device, &mut inventory, &state, &limits)?;
    let mut root = [0; BYTES];
    let mut owner = prepare_native_mount(
        device,
        &mut root,
        &mut inventory,
        contract::VOLUME,
        limits.scan,
    )?;
    let mounted = &mut owner[0];
    drop(inventory);
    if mounted.checkpoint() != state.current || *mounted.summary() != summary {
        return release_rejected_mount(mounted, [false; 2], "combined-reopen-mount");
    }
    let result = run_read_callback(mounted, tables, frames, operation)?;
    Ok((result, Some(storage_native::Evidence::new(state, &summary))))
}
