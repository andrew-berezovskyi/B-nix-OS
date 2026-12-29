//! Explicit opt-in ownership of one fresh late-inserted synthetic Q35 endpoint.

use bnix_memory::FrameAllocator;
use bnix_virtio_pci::{
    bar::{self, Assignment},
    bridge::{self, MemoryWindows, Width},
};

use crate::{
    arch::{serial, timer::PreemptionTimer},
    boot::mp::Boot,
    memory::paging::Tables,
};

#[cfg(feature = "storage-write-service")]
use super::StorageWritable;
use super::{
    Bdf, HotplugFixture, Mechanism1, NO_VENDOR, Registry, StorageVolume, TARGET, inventory, read,
    registry::{Claim, ExclusiveRoute, Identity, MemoryRange, Resources},
};

const PROFILE: &str = "q35-rootfs-ro-v1";
const COMBINED_PROFILE: &str = "q35-rootfs-combined-readonly-v1";
const INVENTORY_PROFILE: &str = "q35-rootfs-inventory-ro-v1";
// The only caller is the scoped read-only callback after mount admission.
// Counts alone cannot select the larger lookup. Bind both the opt-in and the
// recovered partition identity to the same bounded per-generation policy.
#[cfg(not(feature = "vm-test"))]
pub(crate) fn combined_lookup(
    checkpoint: bnix_rootfs::Checkpoint,
    summary: &bnix_rootfs::inventory::Summary,
) -> Result<Option<(usize, bnix_rootfs::volume_read::Limits)>, &'static str> {
    use super::read::storage_native::contract;
    if !matches!(
        option_env!("BNIX_STORAGE_SERVICE_PROFILE"),
        Some(COMBINED_PROFILE)
    ) {
        return Ok(None);
    }
    let generation = checkpoint.generation.get();
    if option_env!("BNIX_STORAGE_WRITE_SERVICE_PROFILE").is_some()
        || checkpoint.volume != contract::VOLUME
        || !matches!(
            (generation, checkpoint.root_lba),
            (8, 3) | (9, 1109) | (10, 1114)
        )
    {
        return Err("combined-reader-identity");
    }
    let resources = contract::resources(generation);
    if summary.files != resources.lookup
        || summary.directories != 1
        || summary.file_bytes != 32 * 1024 * 1024
        || summary.extent_count != resources.planner.claims
    {
        return Err("combined-reader-summary");
    }
    Ok(Some((resources.lookup, resources.path)))
}

const REOPEN_PROFILE: &str = "q35-rootfs-ro-reopen-v1";
const RENAME_REOPEN_PROFILE: &str = "q35-rootfs-rename-reopen-v1";
const UNLINK_REOPEN_PROFILE: &str = "q35-rootfs-unlink-reopen-v1";
const CREATE_REOPEN_PROFILE: &str = "q35-rootfs-create-reopen-v1";
const MKDIR_REOPEN_PROFILE: &str = "q35-rootfs-mkdir-reopen-v1";
const RMDIR_REOPEN_PROFILE: &str = "q35-rootfs-rmdir-reopen-v1";
const NATIVE_REOPEN_PROFILE: &str = "q35-rootfs-native-reopen-v1";
const NESTED_REOPEN_PROFILE: &str = "q35-rootfs-nested-reopen-v1";
const NESTED_CREATE_REOPEN_PROFILE: &str = "q35-rootfs-nested-create-reopen-v1";
const FIXED_RANGE_NESTED_REOPEN_PROFILE: &str = "q35-rootfs-nested-fixed-range-reopen-v1";
const LARGE_FIXED_RANGE_NESTED_REOPEN_PROFILE: &str =
    "q35-rootfs-nested-large-fixed-range-reopen-v1";
const DIRECTORY_NESTED_REOPEN_PROFILE: &str = "q35-rootfs-native-nested-dir-reopen-v1";
const GENERAL_NESTED_REOPEN_PROFILE: &str = "q35-rootfs-native-nested-reopen-v1";
#[cfg(feature = "storage-write-service")]
const WRITE_PROFILE: &str = "q35-rootfs-rw-v1";
#[cfg(feature = "storage-write-service")]
const RENAME_PROFILE: &str = "q35-rootfs-rename-v1";
#[cfg(feature = "storage-write-service")]
const UNLINK_PROFILE: &str = "q35-rootfs-unlink-v1";
#[cfg(feature = "storage-write-service")]
const CREATE_PROFILE: &str = "q35-rootfs-create-v1";
#[cfg(feature = "storage-write-service")]
const MKDIR_PROFILE: &str = "q35-rootfs-mkdir-v1";
#[cfg(feature = "storage-write-service")]
const RMDIR_PROFILE: &str = "q35-rootfs-rmdir-v1";
#[cfg(feature = "storage-write-service")]
const NATIVE_PROFILE: &str = "q35-rootfs-native-v1";
#[cfg(feature = "storage-write-service")]
const NESTED_PROFILE: &str = "q35-rootfs-nested-v1";
#[cfg(feature = "storage-write-service")]
const NESTED_CREATE_PROFILE: &str = "q35-rootfs-nested-create-v1";
#[cfg(feature = "storage-write-service")]
const FIXED_RANGE_NESTED_PROFILE: &str = "q35-rootfs-nested-fixed-range-v1";
#[cfg(feature = "storage-write-service")]
const LARGE_FIXED_RANGE_NESTED_PROFILE: &str = "q35-rootfs-nested-large-fixed-range-v1";
#[cfg(feature = "storage-write-service")]
const DIRECTORY_NESTED_PROFILE: &str = "q35-rootfs-native-nested-dir-v1";
#[cfg(feature = "storage-write-service")]
const GENERAL_NESTED_PROFILE: &str = "q35-rootfs-native-nested-v1";
const ROOT_PORT: u32 = 0x000c_1b36;
const MODERN_BLOCK: u32 = 0x1042_1af4;
const WINDOW_BYTES: u64 = 1 << 20;
const WAIT_TICKS: u64 = 1_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Route {
    bus: u8,
    last_bus: u8,
    windows: MemoryWindows,
    command: u16,
}

#[derive(Clone, Copy)]
struct Refusal {
    reason: &'static str,
    selector_restored: bool,
}

/// Mount the configured disposable RootFS before the normal init/shell starts.
/// The caller owns the sole BSP while the scoped service runs. No authorization
/// is inferred from PCI IDs: the explicit build profile and external Q35
/// runner reserve the root port and forbid physical devices, IOMMU remapping,
/// sibling insertion, removal and reconfiguration for this complete lifetime.
/// Refusal before the callback permits archive boot. Any callback failure is
/// terminal after the scoped device has been released; init must not run twice.
///
/// # Safety
/// The caller must use only the explicitly authorized synthetic runner and
/// keep all devices, PCI configuration consumers and address-space borrowers
/// serialized throughout the returned scope.
pub(crate) unsafe fn run_service<T>(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    boot: &Boot,
    boot_inventory: Option<&inventory::Inventory>,
    registry: &mut Registry<1>,
    operation: impl FnOnce(
        &mut StorageVolume<'_, '_, '_, '_, '_, '_>,
        &Tables,
        &mut FrameAllocator<'_>,
    ) -> Result<T, &'static str>,
) -> Option<T> {
    // The inventory preflight image accepts exactly the existing read-only
    // combined selector. A mismatched image cannot fall back to another scope.
    #[cfg(feature = "storage-read-guard")]
    if !matches!(
        option_env!("BNIX_STORAGE_SERVICE_PROFILE"),
        Some(COMBINED_PROFILE)
    ) || option_env!("BNIX_STORAGE_WRITE_SERVICE_PROFILE").is_some()
    {
        return None;
    }
    let profile = match option_env!("BNIX_STORAGE_SERVICE_PROFILE") {
        Some(COMBINED_PROFILE) if option_env!("BNIX_STORAGE_WRITE_SERVICE_PROFILE").is_none() => {
            read::ReadProfile::Combined
        }
        Some(INVENTORY_PROFILE) if option_env!("BNIX_STORAGE_WRITE_SERVICE_PROFILE").is_none() => {
            read::ReadProfile::Inventory
        }
        Some(PROFILE) if option_env!("BNIX_STORAGE_WRITE_SERVICE_PROFILE").is_none() => {
            read::ReadProfile::Initial
        }
        Some(REOPEN_PROFILE) if option_env!("BNIX_STORAGE_WRITE_SERVICE_PROFILE").is_none() => {
            read::ReadProfile::RangeReopen
        }
        Some(RENAME_REOPEN_PROFILE)
            if option_env!("BNIX_STORAGE_WRITE_SERVICE_PROFILE").is_none() =>
        {
            read::ReadProfile::RenameReopen
        }
        Some(UNLINK_REOPEN_PROFILE)
            if option_env!("BNIX_STORAGE_WRITE_SERVICE_PROFILE").is_none() =>
        {
            read::ReadProfile::UnlinkReopen
        }
        Some(CREATE_REOPEN_PROFILE)
            if option_env!("BNIX_STORAGE_WRITE_SERVICE_PROFILE").is_none() =>
        {
            read::ReadProfile::CreateReopen
        }
        Some(MKDIR_REOPEN_PROFILE)
            if option_env!("BNIX_STORAGE_WRITE_SERVICE_PROFILE").is_none() =>
        {
            read::ReadProfile::MkdirReopen
        }
        Some(RMDIR_REOPEN_PROFILE)
            if option_env!("BNIX_STORAGE_WRITE_SERVICE_PROFILE").is_none() =>
        {
            read::ReadProfile::RmdirReopen
        }
        Some(NATIVE_REOPEN_PROFILE)
            if option_env!("BNIX_STORAGE_WRITE_SERVICE_PROFILE").is_none() =>
        {
            read::ReadProfile::NativeReopen
        }
        Some(NESTED_REOPEN_PROFILE)
            if option_env!("BNIX_STORAGE_WRITE_SERVICE_PROFILE").is_none() =>
        {
            read::ReadProfile::NestedReopen
        }
        Some(NESTED_CREATE_REOPEN_PROFILE)
            if option_env!("BNIX_STORAGE_WRITE_SERVICE_PROFILE").is_none() =>
        {
            read::ReadProfile::NestedCreateReopen
        }
        Some(FIXED_RANGE_NESTED_REOPEN_PROFILE)
            if option_env!("BNIX_STORAGE_WRITE_SERVICE_PROFILE").is_none() =>
        {
            read::ReadProfile::NestedFixedRangeReopen
        }
        Some(LARGE_FIXED_RANGE_NESTED_REOPEN_PROFILE)
            if option_env!("BNIX_STORAGE_WRITE_SERVICE_PROFILE").is_none() =>
        {
            read::ReadProfile::NestedLargeFixedRangeReopen
        }
        Some(DIRECTORY_NESTED_REOPEN_PROFILE)
            if option_env!("BNIX_STORAGE_WRITE_SERVICE_PROFILE").is_none() =>
        {
            read::ReadProfile::NestedDirectoryReopen
        }
        Some(GENERAL_NESTED_REOPEN_PROFILE)
            if option_env!("BNIX_STORAGE_WRITE_SERVICE_PROFILE").is_none() =>
        {
            read::ReadProfile::NestedGeneralReopen
        }
        _ => {
            serial::line(format_args!(
                "BNIX_STORAGE_SERVICE outcome=skipped reason=profile config_writes=0"
            ));
            return None;
        }
    };
    if boot.cpus().len() != 1 {
        serial::line(format_args!(
            "BNIX_STORAGE_SERVICE outcome=skipped reason=multiple-cpus config_writes=0"
        ));
        return None;
    }
    if !inventory::current_tcg_bsp(boot) {
        serial::line(format_args!(
            "BNIX_STORAGE_SERVICE outcome=skipped reason=unsupported-platform config_writes=0"
        ));
        return None;
    }
    // SAFETY: This checked sole BSP owns the PCI selector and no alternate
    // consumer exists. IRQs are masked for each selector/data access and
    // restore. Timer and user slices may run only between transactions; no
    // interrupt path may access the PCI configuration or queue.
    let fixture = unsafe { acquire_late_endpoint(boot_inventory, registry) };
    let (mut fixture, claim) = match fixture {
        Ok(fixture) => fixture,
        Err(failure) => {
            serial::line(format_args!(
                "BNIX_STORAGE_SERVICE outcome=refused reason={} config_writes=0 selector_restored={}",
                failure.reason,
                u8::from(failure.selector_restored)
            ));
            return None;
        }
    };
    let bus = fixture.address.bus;
    let mut started = false;
    let outcome = read::run_storage(
        tables,
        frames,
        &mut fixture,
        profile,
        |mounted, tables, frames| {
            started = true;
            operation(mounted, tables, frames)
        },
    );
    assert!(
        fixture.io.restore_verified(),
        "storage PCI selector restore failed"
    );
    retire_device_claim(registry, claim, bus);
    // The generic lease returned only after reset, exact PCI Command/BAR
    // restoration, scoped MMIO revocation and DMA frame reclamation.
    match outcome {
        Ok((value, Some(evidence))) if profile == read::ReadProfile::Combined => {
            let state = evidence.state;
            serial::line(format_args!(
                "BNIX_STORAGE_SERVICE outcome=combined-mounted bdf={bus:02x}:00.0 generation={} slot={} previous_generation={} root_lba={} directories={} files={} file_bytes={} owned_blocks={} readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1",
                state.current.generation,
                state.slot,
                state.previous.generation,
                state.current.root_lba,
                evidence.directories,
                evidence.files,
                evidence.file_bytes,
                evidence.owned_blocks,
            ));
            Some(value)
        }
        Ok((value, Some(evidence))) if profile == read::ReadProfile::Inventory => {
            let state = evidence.state;
            serial::line(format_args!(
                "BNIX_STORAGE_SERVICE outcome=inventory-mounted bdf={bus:02x}:00.0 generation={} slot={} previous_generation={} root_lba={} directories={} files={} file_bytes={} owned_blocks=1166 denied_reads=0 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1",
                state.current.generation,
                state.slot,
                state.previous.generation,
                state.current.root_lba,
                evidence.directories,
                evidence.files,
                evidence.file_bytes,
            ));
            Some(value)
        }
        Ok((value, Some(evidence))) => {
            let outcome = match profile {
                read::ReadProfile::NativeReopen => "native-reopened",
                read::ReadProfile::NestedReopen => "nested-reopened",
                read::ReadProfile::NestedCreateReopen => "nested-create-reopened",
                read::ReadProfile::NestedGeneralReopen => "native-nested-reopened",
                read::ReadProfile::NestedDirectoryReopen => "native-nested-dir-reopened",
                read::ReadProfile::NestedFixedRangeReopen => "nested-fixed-range-reopened",
                read::ReadProfile::NestedLargeFixedRangeReopen => {
                    "nested-large-fixed-range-reopened"
                }
                _ => panic!("invalid native reopen profile evidence"),
            };
            let state = evidence.state;
            serial::line(format_args!(
                "BNIX_STORAGE_SERVICE outcome={outcome} bdf={bus:02x}:00.0 generation={} slot={} previous_generation={} root_lba={} directories={} files={} file_bytes={} readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1",
                state.current.generation,
                state.slot,
                state.previous.generation,
                state.current.root_lba,
                evidence.directories,
                evidence.files,
                evidence.file_bytes,
            ));
            Some(value)
        }
        Ok((value, None)) if profile == read::ReadProfile::RmdirReopen => {
            serial::line(format_args!(
                "BNIX_STORAGE_SERVICE outcome=rmdir-reopened bdf={bus:02x}:00.0 generation=14 slot=1 root_lba=4 previous_generation=13 previous_root=17 directories=1 files=1 file_bytes=600 directory_absent=1 report_preserved=1 reused_free=1 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            ));
            Some(value)
        }
        Ok((value, None)) if profile == read::ReadProfile::CreateReopen => {
            serial::line(format_args!(
                "BNIX_STORAGE_SERVICE outcome=create-reopened bdf={bus:02x}:00.0 generation=13 slot=0 root_lba=17 previous_generation=12 previous_root=8 directories=1 files=2 file_bytes=600 created=created inode=0x800000000000000d empty_bytes=0 report_preserved=1 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            ));
            Some(value)
        }
        Ok((value, None)) if profile == read::ReadProfile::MkdirReopen => {
            serial::line(format_args!(
                "BNIX_STORAGE_SERVICE outcome=mkdir-reopened bdf={bus:02x}:00.0 generation=13 slot=0 root_lba=17 previous_generation=12 previous_root=8 directories=2 files=1 file_bytes=600 directory=folder inode=0x800000000000000d child_leaves=0 report_preserved=1 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            ));
            Some(value)
        }
        Ok((value, None)) if profile == read::ReadProfile::UnlinkReopen => {
            serial::line(format_args!(
                "BNIX_STORAGE_SERVICE outcome=unlink-reopened bdf={bus:02x}:00.0 generation=13 slot=0 root_lba=16 previous_generation=12 previous_root=8 files=0 file_bytes=0 source_absent=1 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            ));
            Some(value)
        }
        Ok((value, None)) if profile == read::ReadProfile::RenameReopen => {
            serial::line(format_args!(
                "BNIX_STORAGE_SERVICE outcome=rename-reopened bdf={bus:02x}:00.0 generation=13 slot=0 root_lba=15 previous_generation=12 previous_root=8 file_bytes=600 source_absent=1 destination=renamed readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            ));
            Some(value)
        }
        Ok((value, None)) if profile == read::ReadProfile::RangeReopen => {
            serial::line(format_args!(
                "BNIX_STORAGE_SERVICE outcome=reopened bdf={bus:02x}:00.0 generation=13 slot=0 root_lba=18 previous_generation=12 previous_root=8 file_bytes=600 range_bytes=10 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            ));
            Some(value)
        }
        Ok((value, None)) => {
            serial::line(format_args!(
                "BNIX_STORAGE_SERVICE outcome=ready bdf={bus:02x}:00.0 generation=12 directories=1 files=1 bytes=600 denied_reads=0 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            ));
            Some(value)
        }
        Err(reason) if started => {
            serial::line(format_args!(
                "BNIX_STORAGE_SERVICE outcome=failed reason={reason} callback_started=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            ));
            panic!("native storage callback failed: {reason}");
        }
        Err("not-readonly") => {
            serial::line(format_args!(
                "BNIX_STORAGE_SERVICE outcome=refused reason=not-readonly bme_enabled=0 queue_active=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            ));
            None
        }
        Err(reason) => {
            serial::line(format_args!(
                "BNIX_STORAGE_SERVICE outcome=refused reason={reason} status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            ));
            None
        }
    }
}

/// Admit only the explicit separate disposable writable profile. A refused
/// device/media before entering the workload permits normal archive boot.
/// Once the workload starts, any error is terminal for this boot attempt.
///
/// # Safety
/// Identical exclusive synthetic Q35 device, sole-BSP, configuration, DMA
/// and address-space ownership contract to `run_service`. The workload is
/// trusted kernel code and may never retain the scoped partition or frames.
#[cfg(feature = "storage-write-service")]
pub(crate) unsafe fn run_write_service<T>(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    boot: &Boot,
    boot_inventory: Option<&inventory::Inventory>,
    registry: &mut Registry<1>,
    operation: impl FnOnce(
        &mut StorageWritable<'_, '_>,
        &Tables,
        &mut FrameAllocator<'_>,
    ) -> Result<T, &'static str>,
) -> Result<Option<T>, &'static str> {
    let (profile, prefix) = match option_env!("BNIX_STORAGE_WRITE_SERVICE_PROFILE") {
        Some(WRITE_PROFILE) => (read::WriteProfile::Range, "BNIX_STORAGE_WRITE_SERVICE"),
        Some(RENAME_PROFILE) => (read::WriteProfile::Rename, "BNIX_STORAGE_RENAME_SERVICE"),
        Some(UNLINK_PROFILE) => (read::WriteProfile::Unlink, "BNIX_STORAGE_UNLINK_SERVICE"),
        Some(CREATE_PROFILE) => (read::WriteProfile::Create, "BNIX_STORAGE_CREATE_SERVICE"),
        Some(MKDIR_PROFILE) => (read::WriteProfile::Mkdir, "BNIX_STORAGE_MKDIR_SERVICE"),
        Some(RMDIR_PROFILE) => (read::WriteProfile::Rmdir, "BNIX_STORAGE_RMDIR_SERVICE"),
        Some(NATIVE_PROFILE) => (read::WriteProfile::Native, "BNIX_STORAGE_NATIVE_SERVICE"),
        Some(NESTED_PROFILE) => (read::WriteProfile::Nested, "BNIX_STORAGE_NESTED_SERVICE"),
        Some(NESTED_CREATE_PROFILE) => (
            read::WriteProfile::NestedCreate,
            "BNIX_STORAGE_NESTED_CREATE_SERVICE",
        ),
        Some(FIXED_RANGE_NESTED_PROFILE) => (
            read::WriteProfile::NestedFixedRange,
            "BNIX_STORAGE_NESTED_FIXED_RANGE_SERVICE",
        ),
        Some(LARGE_FIXED_RANGE_NESTED_PROFILE) => (
            read::WriteProfile::NestedLargeFixedRange,
            "BNIX_STORAGE_NESTED_LARGE_FIXED_RANGE_SERVICE",
        ),
        Some(DIRECTORY_NESTED_PROFILE) => (
            read::WriteProfile::NestedDirectory,
            "BNIX_STORAGE_NATIVE_NESTED_DIR_SERVICE",
        ),
        Some(GENERAL_NESTED_PROFILE) => (
            read::WriteProfile::NestedGeneral,
            "BNIX_STORAGE_NATIVE_NESTED_SERVICE",
        ),
        _ => {
            serial::line(format_args!(
                "BNIX_STORAGE_WRITE_SERVICE outcome=skipped reason=profile config_writes=0"
            ));
            return Ok(None);
        }
    };
    if option_env!("BNIX_STORAGE_SERVICE_PROFILE").is_some() {
        serial::line(format_args!(
            "{prefix} outcome=skipped reason=profile config_writes=0"
        ));
        return Ok(None);
    }
    if boot.cpus().len() != 1 {
        serial::line(format_args!(
            "{prefix} outcome=skipped reason=multiple-cpus config_writes=0"
        ));
        return Ok(None);
    }
    if !inventory::current_tcg_bsp(boot) {
        serial::line(format_args!(
            "{prefix} outcome=skipped reason=unsupported-platform config_writes=0"
        ));
        return Ok(None);
    }
    // SAFETY: The identical sole-BSP and explicit synthetic reservation gates
    // were verified. IRQ handlers never access this PCI device or selector.
    let (mut fixture, claim) = match unsafe { acquire_late_endpoint(boot_inventory, registry) } {
        Ok(fixture) => fixture,
        Err(failure) => {
            serial::line(format_args!(
                "{prefix} outcome=refused reason={} config_writes=0 selector_restored={}",
                failure.reason,
                u8::from(failure.selector_restored)
            ));
            return Ok(None);
        }
    };
    let bus = fixture.address.bus;
    let mut started = false;
    let outcome = read::run_write_storage(
        tables,
        frames,
        &mut fixture,
        profile,
        |volume, tables, frames| {
            started = true;
            operation(volume, tables, frames)
        },
    );
    assert!(
        fixture.io.restore_verified(),
        "writable storage PCI selector restore failed"
    );
    retire_device_claim(registry, claim, bus);
    match outcome {
        Ok((value, evidence))
            if matches!(
                profile,
                read::WriteProfile::Native
                    | read::WriteProfile::Nested
                    | read::WriteProfile::NestedCreate
                    | read::WriteProfile::NestedGeneral
                    | read::WriteProfile::NestedDirectory
                    | read::WriteProfile::NestedFixedRange
                    | read::WriteProfile::NestedLargeFixedRange
            ) =>
        {
            let native = evidence.native.expect("native publication evidence");
            let state = native.volume.state;
            serial::line(format_args!(
                "{prefix} outcome=ready bdf={bus:02x}:00.0 initial_generation={} generation={} slot={} previous_generation={} root_lba={} directories={} files={} file_bytes={} commits={} writes={} flushes={} readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1",
                native.initial_generation,
                state.current.generation,
                state.slot,
                state.previous.generation,
                state.current.root_lba,
                native.volume.directories,
                native.volume.files,
                native.volume.file_bytes,
                native.counts.commits,
                native.counts.writes,
                native.counts.flushes,
            ));
            Ok(Some(value))
        }
        Ok((value, evidence)) if profile == read::WriteProfile::Rmdir => {
            assert!(evidence.published && evidence.writes == 4 && evidence.flushes == 2);
            serial::line(format_args!(
                "{prefix} outcome=ready bdf={bus:02x}:00.0 generation=14 slot=1 root_lba=4 previous_generation=13 previous_root=17 directories=1 files=1 file_bytes=600 directory_absent=1 report_preserved=1 reused_free=1 writes=4 flushes=2 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            ));
            Ok(Some(value))
        }
        Ok((value, evidence)) if profile == read::WriteProfile::Create => {
            assert!(evidence.published && evidence.writes == 5 && evidence.flushes == 2);
            serial::line(format_args!(
                "{prefix} outcome=ready bdf={bus:02x}:00.0 generation=13 slot=0 root_lba=17 previous_generation=12 previous_root=8 directories=1 files=2 file_bytes=600 created=created inode=0x800000000000000d empty_bytes=0 report_preserved=1 writes=5 flushes=2 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            ));
            Ok(Some(value))
        }
        Ok((value, evidence)) if profile == read::WriteProfile::Mkdir => {
            assert!(evidence.published && evidence.writes == 5 && evidence.flushes == 2);
            serial::line(format_args!(
                "{prefix} outcome=ready bdf={bus:02x}:00.0 generation=13 slot=0 root_lba=17 previous_generation=12 previous_root=8 directories=2 files=1 file_bytes=600 directory=folder inode=0x800000000000000d child_leaves=0 report_preserved=1 writes=5 flushes=2 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            ));
            Ok(Some(value))
        }
        Ok((value, evidence)) if profile == read::WriteProfile::Unlink => {
            assert!(evidence.published && evidence.writes == 4 && evidence.flushes == 2);
            serial::line(format_args!(
                "{prefix} outcome=ready bdf={bus:02x}:00.0 generation=13 slot=0 root_lba=16 previous_generation=12 previous_root=8 files=0 file_bytes=0 source_absent=1 writes=4 flushes=2 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            ));
            Ok(Some(value))
        }
        Ok((value, evidence)) if profile == read::WriteProfile::Rename => {
            assert!(evidence.published && evidence.writes == 3 && evidence.flushes == 2);
            serial::line(format_args!(
                "{prefix} outcome=ready bdf={bus:02x}:00.0 generation=13 slot=0 root_lba=15 previous_generation=12 previous_root=8 file_bytes=600 source_absent=1 destination=renamed writes=3 flushes=2 readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            ));
            Ok(Some(value))
        }
        Ok((value, evidence)) => {
            let (generation, slot, root, previous) = if evidence.published {
                (13, 0, 18, 12)
            } else {
                (12, 1, 8, 7)
            };
            serial::line(format_args!(
                "{prefix} outcome=ready bdf={bus:02x}:00.0 generation={generation} slot={slot} root_lba={root} previous_generation={previous} file_bytes=600 writes={} flushes={} readonly=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1",
                evidence.writes, evidence.flushes
            ));
            Ok(Some(value))
        }
        Err(reason) if started => {
            serial::line(format_args!(
                "{prefix} outcome=failed reason={reason} callback_started=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            ));
            Err(reason)
        }
        Err(reason @ ("readonly" | "flush-unsupported" | "version-unsupported")) => {
            serial::line(format_args!(
                "{prefix} outcome=refused reason={reason} bme_enabled=0 queue_active=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            ));
            Ok(None)
        }
        Err(reason) => {
            serial::line(format_args!(
                "{prefix} outcome=refused reason={reason} status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
            ));
            Ok(None)
        }
    }
}
fn read_route(read: &mut impl FnMut(Bdf, u8) -> u32) -> Result<Route, &'static str> {
    if read(inventory::ROOT_HOST, 0) != inventory::Q35_ID
        || read(inventory::ROOT_HOST, 8) >> 16 != 0x0600
    {
        return Err("unsupported-host");
    }
    let identity = read(TARGET, 0);
    if identity as u16 == NO_VENDOR {
        return Err("bridge-absent");
    }
    if identity != ROOT_PORT
        || read(TARGET, 8) >> 16 != 0x0604
        || (read(TARGET, 0x0c) >> 16) & 0xff != 1
    {
        return Err("bridge-identity");
    }
    let mut snapshot = [0; 0x30];
    for (index, word) in snapshot.chunks_exact_mut(4).enumerate() {
        word.copy_from_slice(&read(TARGET, (index * 4) as u8).to_le_bytes());
    }
    let [primary, bus, subordinate, _] = snapshot[0x18..0x1c].try_into().unwrap();
    // Q35 bus-reserve=1 may program the secondary bus plus one reserved
    // bus. Admit this bounded span only after checking all routed functions.
    if primary != 0 || bus == 0 || subordinate < bus || subordinate - bus > 1 {
        return Err("bridge-route");
    }
    let windows = bridge::decode(&snapshot).map_err(|_| "bridge-windows")?;
    let (Some(memory), Some(prefetch)) = (windows.non_prefetchable, windows.prefetchable) else {
        return Err("bridge-windows");
    };
    let memory_range = memory.range();
    let prefetch_range = prefetch.range();
    if !windows.memory_decode_enabled
        || memory.width() != Width::Bits32
        || prefetch.width() != Width::Bits64
        || memory_range.end - memory_range.start != WINDOW_BYTES
        || prefetch_range.end - prefetch_range.start != WINDOW_BYTES
        || (memory_range.start < prefetch_range.end && prefetch_range.start < memory_range.end)
    {
        return Err("bridge-windows");
    }
    // The explicitly authorized model has only this root-bus forwarding
    // bridge. A second route would need independent aperture ownership.
    for device in 0..32 {
        for function in 0..8 {
            let address = Bdf {
                bus: 0,
                device,
                function,
            };
            if address == TARGET || read(address, 0) as u16 == NO_VENDOR {
                continue;
            }
            let class = read(address, 8) >> 16;
            if address.device == TARGET.device || class == 0x0604 {
                return Err("unexpected-bridge");
            }
        }
    }
    Ok(Route {
        bus,
        last_bus: subordinate,
        windows,
        command: u16::from_le_bytes(snapshot[4..6].try_into().unwrap()),
    })
}

fn check_routed_buses(
    read: &mut impl FnMut(Bdf, u8) -> u32,
    route: Route,
    attached: bool,
) -> Result<(), &'static str> {
    for bus in route.bus..=route.last_bus {
        for device in 0..32 {
            for function in 0..8 {
                let address = Bdf {
                    bus,
                    device,
                    function,
                };
                let identity = read(address, 0);
                if attached && bus == route.bus && device == 0 && function == 0 {
                    if identity != MODERN_BLOCK {
                        return Err("endpoint-identity");
                    }
                } else if identity as u16 != NO_VENDOR {
                    return Err(if attached {
                        "unexpected-sibling"
                    } else {
                        "cold-present"
                    });
                }
            }
        }
    }
    Ok(())
}
fn endpoint_snapshot(
    read: &mut impl FnMut(Bdf, u8) -> u32,
    address: Bdf,
) -> Result<[u8; 256], &'static str> {
    let mut snapshot = [0; 256];
    for (index, word) in snapshot.chunks_exact_mut(4).enumerate() {
        word.copy_from_slice(&read(address, (index * 4) as u8).to_le_bytes());
    }
    if u32::from_le_bytes(snapshot[..4].try_into().unwrap()) != MODERN_BLOCK
        || snapshot[14] != 0
        || snapshot[10..12] != [0, 1]
        || read(address, 0) != MODERN_BLOCK
        || snapshot[6] & 0x10 == 0
    {
        return Err("endpoint-identity");
    }
    if u16::from_le_bytes(snapshot[4..6].try_into().unwrap()) & 7 != 0 {
        return Err("endpoint-active");
    }
    if u32::from_le_bytes(snapshot[0x30..0x34].try_into().unwrap()) != 0 {
        return Err("endpoint-rom");
    }
    let assignments = bar::decode(&snapshot).map_err(|_| "endpoint-bars")?;
    if assignments
        .iter()
        .enumerate()
        .any(|(slot, assignment)| match assignment {
            Assignment::Continuation { .. } => false,
            Assignment::Unassigned => snapshot[0x10 + slot * 4] & 1 != 0,
            _ => true,
        })
    {
        return Err("endpoint-bars");
    }
    read::check_interrupts_disabled(&snapshot)?;
    Ok(snapshot)
}

fn restore<T>(io: Mechanism1, result: Result<T, &'static str>) -> Result<T, Refusal> {
    let restored = io.restore_verified();
    if !restored {
        return Err(Refusal {
            reason: "selector-restore",
            selector_restored: false,
        });
    }
    result.map_err(|reason| Refusal {
        reason,
        selector_restored: true,
    })
}

/// Register the already-validated exclusive synthetic reservation before
/// the returned fixture can size BARs or allocate device-visible frames.
fn claim_device(
    registry: &mut Registry<1>,
    address: Bdf,
    snapshot: &[u8; 256],
    route: Route,
) -> Result<Claim, &'static str> {
    let memory = route
        .windows
        .non_prefetchable
        .expect("validated bridge window")
        .range();
    let prefetch = route
        .windows
        .prefetchable
        .expect("validated bridge window")
        .range();
    let endpoint = Identity {
        address,
        vendor: u16::from_le_bytes([snapshot[0], snapshot[1]]),
        device: u16::from_le_bytes([snapshot[2], snapshot[3]]),
    };
    let resources = Resources {
        endpoint,
        route: Some(ExclusiveRoute {
            first: route.bus,
            last: route.last_bus,
        }),
        memory: [
            Some(MemoryRange {
                start: memory.start,
                end: memory.end,
            }),
            Some(MemoryRange {
                start: prefetch.start,
                end: prefetch.end,
            }),
            None,
            None,
            None,
            None,
        ],
    };
    let claim = registry
        .claim(resources)
        .map_err(|_| "device-registry-claim")?;
    serial::line(format_args!(
        "BNIX_STORAGE_DEVICE_CLAIM generation={} bdf={:02x}:{:02x}.{} vendor={:04x} device={:04x} first={:02x} last={:02x} memory_start={:016x} memory_end={:016x} prefetch_start={:016x} prefetch_end={:016x} active={}",
        claim.generation(),
        address.bus,
        address.device,
        address.function,
        endpoint.vendor,
        endpoint.device,
        route.bus,
        route.last_bus,
        memory.start,
        memory.end,
        prefetch.start,
        prefetch.end,
        registry.active_count(),
    ));
    Ok(claim)
}

/// The existing admitted-device operation has independently returned all
/// physical resources and the caller has verified selector restoration.
/// An uncertain physical teardown panics before reaching this function.
fn retire_device_claim(registry: &mut Registry<1>, claim: Claim, bus: u8) {
    let resources = registry
        .retire(claim)
        .expect("exact admitted PCI device claim");
    let address = resources.endpoint.address;
    assert_eq!(
        address,
        Bdf {
            bus,
            device: 0,
            function: 0
        }
    );
    assert_eq!(registry.active_count(), 0, "ordinary PCI claim leaked");
    serial::line(format_args!(
        "BNIX_STORAGE_DEVICE_RELEASE generation={} bdf={:02x}:{:02x}.{} selector_restored=1 active={}",
        claim.generation(),
        address.bus,
        address.device,
        address.function,
        registry.active_count(),
    ));
}

/// # Safety
/// The caller has verified the sole live BSP, masked IRQs, TCG platform and
/// exclusive externally reserved fixture lifetime. Each wait releases the
/// configuration guard before enabling the timer interrupt.
unsafe fn acquire_late_endpoint(
    boot_inventory: Option<&inventory::Inventory>,
    registry: &mut Registry<1>,
) -> Result<(HotplugFixture, Claim), Refusal> {
    // SAFETY: The caller established exclusive configuration-port ownership.
    let mut io = unsafe { Mechanism1::claim() };
    let mut read = |address, offset| io.read(address, offset);
    let route = read_route(&mut read).and_then(|route| {
        check_routed_buses(&mut read, route, false)?;
        let observed = boot_inventory.ok_or("boot-inventory-unavailable")?;
        if observed.observed_storage_on_route(route.bus, route.last_bus) {
            return Err("boot-storage-observed");
        }
        Ok(route)
    });
    let route = restore(io, route)?;
    let bus = route.bus;
    serial::line(format_args!(
        "BNIX_STORAGE_BOOT_REGISTRY first={bus:02x} last={:02x} observed_storage=0 verified=1",
        route.last_bus
    ));
    serial::line(format_args!(
        "BNIX_STORAGE_SERVICE_ROUTE primary=0 secondary={bus:02x} subordinate={:02x} empty=1",
        route.last_bus
    ));
    let address = Bdf {
        bus,
        device: 0,
        function: 0,
    };
    for (kind, window) in [
        ("memory", route.windows.non_prefetchable),
        ("prefetch", route.windows.prefetchable),
    ] {
        let range = window.expect("validated bridge window").range();
        serial::line(format_args!(
            "BNIX_PCI_HOTPLUG_WINDOW kind={kind} base={:016x} end={:016x}",
            range.start, range.end
        ));
    }
    let timer = PreemptionTimer::unmask();
    let start = timer.ticks();
    serial::line(format_args!(
        "BNIX_PCI_HOTPLUG_READY bridge=00:06.0 bus={bus:02x} target={bus:02x}:00.0"
    ));
    loop {
        // SAFETY: Each iteration owns the masked selector and releases it
        // before sleeping. No AP or other PCI consumer can race this path.
        let mut io = unsafe { Mechanism1::claim() };
        if io.read(address, 0) as u16 != NO_VENDOR {
            let mut read = |address, offset| io.read(address, offset);
            let result = read_route(&mut read).and_then(|current| {
                if current != route {
                    return Err("bridge-changed");
                }
                check_routed_buses(&mut read, route, true)?;
                let snapshot = endpoint_snapshot(&mut read, address)?;
                check_routed_buses(&mut read, route, true)?;
                Ok(snapshot)
            });
            drop(timer);
            return match result {
                Ok(snapshot) => match claim_device(registry, address, &snapshot, route) {
                    Ok(claim) => Ok((
                        HotplugFixture {
                            io,
                            address,
                            snapshot,
                            windows: Some(route.windows),
                        },
                        claim,
                    )),
                    Err(reason) => restore(io, Err(reason)),
                },
                Err(reason) => restore(io, Err(reason)),
            };
        }
        let timed_out = timer.ticks().wrapping_sub(start) >= WAIT_TICKS;
        if timed_out {
            let result = check_routed_buses(
                &mut |address, offset| io.read(address, offset),
                route,
                false,
            )
            .and(Err("target-absent"));
            return restore(io, result);
        }
        restore(io, Ok(()))?;
        timer.idle_until_tick();
    }
}
