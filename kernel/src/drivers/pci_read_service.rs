//! Read-only mount of the explicitly provisioned synthetic storage profile.

use alloc::vec::Vec;
use bnix_gpt::block::{BlockDevice, Copies, partition::PartitionDevice};
use bnix_rootfs::{
    Checkpoint,
    file::Credentials,
    inventory,
    mounted::{Error, MountedVolume, OwnershipSummary, ReadScratch},
    publication_guard::Snapshot,
    recover,
    space::Extent,
    volume,
    volume_read::{self, Limits, PathScratch},
};
use bnix_vfs::Seek;
use bnix_virtio_pci::read::Reader;
use core::{
    cell::Cell,
    num::{NonZeroU32, NonZeroU64},
};

use super::{
    BYTES, ReadBus,
    blocks::{GptScratch, NativeBlocks},
    storage_fixture::{self, CreationFixture, ReadProfile},
    storage_native::{self, Inventory, Scope},
    storage_nested,
};

use crate::memory::paging::Tables;
use bnix_memory::FrameAllocator;

#[path = "pci_read_combined.rs"]
mod combined;

/// The returned workload never owns the underlying fixture device or mount.
pub(crate) type StorageVolume<'device, 'root, 'partition, 'blocks, 'configuration, 'dma> =
    MountedVolume<
        'device,
        'root,
        PartitionDevice<'partition, NativeBlocks<'blocks, 'configuration, 'dma>>,
        8,
        8,
    >;
const BLOCKS: u64 = 4096;
const INVENTORY_LAST: u64 = 2111;
const INVENTORY_BUDGET: u32 = 120;

const fn inventory_guid(kind: u8) -> [u8; 16] {
    [
        kind, 0, 0x3f, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
    ]
}
const OWNER: Credentials = Credentials {
    uid: 1001,
    gid: 2002,
};
const EMPTY_EXTENT: Extent = Extent { start: 0, end: 0 };
const VALIDATION_DENIED: NonZeroU64 = NonZeroU64::MIN;
const VALIDATION_OWNER: NonZeroU64 = NonZeroU64::new(2).unwrap();

const fn guid(kind: u8) -> [u8; 16] {
    [
        kind, 0, 0x38, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
    ]
}

fn open_scratch<'a>(
    extents: &'a mut [Extent],
    index: &'a mut [Option<bnix_rootfs::inode_index::Entry>],
    sector: &'a mut [u8],
    inode: &'a mut [u8],
) -> PathScratch<'a> {
    PathScratch {
        extents,
        index,
        sector,
        inode,
    }
}

fn limits() -> Limits {
    Limits {
        directory_blocks: NonZeroU32::MIN,
        index_blocks: NonZeroU32::MIN,
        data_transfer: NonZeroU32::MIN,
    }
}

// Construct the fixed descriptor inventory in a separate call. Its large
// temporaries leave the guarded BSP stack before native scheduling begins.
#[inline(never)]
fn prepare_mount<'device, 'root, D: BlockDevice>(
    device: &'device mut D,
    pair: Snapshot,
    root: &'root mut [u8],
) -> Result<Vec<MountedVolume<'device, 'root, D, 8, 8>>, &'static str> {
    let mut owner = Vec::new();
    owner
        .try_reserve_exact(1)
        .map_err(|_| "volume-owner-allocation")?;
    let mounted = MountedVolume::mount_snapshot(
        device,
        guid(3),
        pair,
        root,
        inventory::Scratch {
            nodes: &mut [inventory::Node::default(); 2],
            jobs: &mut [inventory::DirectoryJob::default(); 1],
            claims: &mut [EMPTY_EXTENT; 12],
            root: &mut [0; BYTES],
            leaf: &mut [0; BYTES],
            inode: &mut [0; BYTES],
        },
        4,
    )
    .map_err(|_| "volume-inventory")?;
    owner.push(mounted);
    Ok(owner)
}

/// Run within the existing exclusive read-only transport lease. The selected
/// disk, partition and volume IDs bind the approved fixture, not a general
/// device or filesystem name. No handle outlives the returned mounted owner.
pub(super) fn mount_and_read<T>(
    reader: &mut Reader<'_, ReadBus<'_>>,
    tables: &Tables,
    frames: &mut FrameAllocator<'_>,
    profile: ReadProfile,
    operation: impl FnOnce(
        &mut StorageVolume<'_, '_, '_, '_, '_, '_>,
        &Tables,
        &mut FrameAllocator<'_>,
    ) -> Result<T, &'static str>,
) -> Result<(T, Option<storage_native::Evidence>), &'static str> {
    let scope = match profile {
        ReadProfile::NativeReopen => Some(Scope::General),
        ReadProfile::NestedReopen => Some(Scope::Nested),
        ReadProfile::NestedCreateReopen => Some(Scope::NestedCreate),
        ReadProfile::NestedGeneralReopen => Some(Scope::NestedGeneral),
        ReadProfile::NestedDirectoryReopen => Some(Scope::NestedDirectory),
        ReadProfile::NestedFixedRangeReopen => Some(Scope::NestedFixedRange),
        ReadProfile::NestedLargeFixedRangeReopen => Some(Scope::NestedLargeFixedRange),
        _ => None,
    };
    let identity = |kind| {
        if profile == ReadProfile::Combined {
            storage_native::contract::guid(kind)
        } else if profile == ReadProfile::Inventory {
            inventory_guid(kind)
        } else {
            scope.map_or_else(|| guid(kind), |scope| scope.guid(kind))
        }
    };
    let last = if profile == ReadProfile::Combined {
        combined::LAST
    } else if profile == ReadProfile::Inventory {
        INVENTORY_LAST
    } else if let Some(scope) = scope {
        scope.partition_last()
    } else {
        255
    };
    let blocks = if profile == ReadProfile::Combined {
        combined::DISK_BLOCKS
    } else {
        scope.map_or(BLOCKS, Scope::disk_blocks)
    };
    let mut disk = NativeBlocks::new(reader, blocks).map_err(|_| "geometry")?;
    let mut gpt = GptScratch::new().map_err(|_| "gpt-scratch")?;
    let table = gpt.discover(&mut disk).map_err(|_| "gpt-invalid")?;
    if !matches!(table.copies, Copies::Matched)
        || table.header.disk_guid() != identity(0)
        || table.header.usable_lbas() != (34..=blocks - 34)
    {
        return Err("gpt-identity");
    }
    let mut entries = table.table.iter();
    let partition = entries.next().ok_or("partition-missing")?;
    if partition.slot != 1
        || partition.type_guid != identity(2)
        || partition.unique_guid != identity(1)
        || partition.lbas() != (64..=last)
        || partition.attributes != 0
        || entries.next().is_some()
    {
        return Err("partition-identity");
    }
    let reads = Cell::new(0_u64);
    let trace = |_| reads.set(reads.get() + 1);
    disk.trace_attempts(&trace);
    let mut partition =
        PartitionDevice::new(&mut disk, partition).map_err(|_| "partition-bounds")?;
    if profile == ReadProfile::Combined {
        return combined::mount(&mut partition, tables, frames, operation);
    }
    if profile == ReadProfile::Inventory {
        return mount_inventory(&mut partition, tables, frames, &reads, operation);
    }
    if let Some(scope) = scope {
        return mount_native(&mut partition, tables, frames, scope, operation);
    }
    let state = recover(&mut partition, &mut [0; BYTES]).map_err(|_| "checkpoint-recovery")?;
    let (slot, generation, root_lba, previous_generation, previous_root) = match profile {
        ReadProfile::Initial => (1, 12, 8, 7, 2),
        ReadProfile::RangeReopen => (0, 13, 18, 12, 8),
        ReadProfile::RenameReopen => (0, 13, 15, 12, 8),
        ReadProfile::UnlinkReopen => (0, 13, 16, 12, 8),
        ReadProfile::CreateReopen | ReadProfile::MkdirReopen => (0, 13, 17, 12, 8),
        ReadProfile::RmdirReopen => (1, 14, 4, 13, 17),
        ReadProfile::Combined
        | ReadProfile::Inventory
        | ReadProfile::NativeReopen
        | ReadProfile::NestedReopen
        | ReadProfile::NestedCreateReopen
        | ReadProfile::NestedGeneralReopen
        | ReadProfile::NestedDirectoryReopen
        | ReadProfile::NestedFixedRangeReopen
        | ReadProfile::NestedLargeFixedRangeReopen => {
            return Err("native-profile-dispatch");
        }
    };
    let previous = state.other.map_err(|_| "checkpoint-identity")?;
    if state.slot != slot
        || state.checkpoint.volume != guid(3)
        || state.checkpoint.generation.get() != generation
        || state.checkpoint.root_lba != root_lba
        || previous.volume != guid(3)
        || previous.generation.get() != previous_generation
        || previous.root_lba != previous_root
    {
        return Err("checkpoint-identity");
    }
    if profile != ReadProfile::Initial {
        let summary = inventory::scan(
            &mut partition,
            previous,
            Some(state.checkpoint),
            inventory::Scratch {
                nodes: &mut [inventory::Node::default(); 2],
                jobs: &mut [inventory::DirectoryJob::default(); 1],
                claims: &mut [EMPTY_EXTENT; 12],
                root: &mut [0; BYTES],
                leaf: &mut [0; BYTES],
                inode: &mut [0; BYTES],
            },
            4,
        )
        .map_err(|_| "previous-volume-inventory")?;
        let (directories, owned_blocks) = if profile == ReadProfile::RmdirReopen {
            (2, 10)
        } else {
            (1, 9)
        };
        if summary.directories != directories
            || summary.files != 1
            || summary.file_bytes != 600
            || summary.owned_blocks != owned_blocks
        {
            return Err("previous-volume-summary");
        }
    }
    if profile == ReadProfile::RenameReopen {
        storage_fixture::verify_predecessors(&mut partition)?;
        storage_fixture::verify_publication(&mut partition)?;
    }
    if profile == ReadProfile::UnlinkReopen {
        storage_fixture::verify_predecessors(&mut partition)
            .map_err(|_| "unlink-predecessor-bytes")?;
        storage_fixture::verify_unlink_publication(&mut partition)?;
    }
    if let Some(fixture) = profile.creation() {
        storage_fixture::verify_predecessors(&mut partition)
            .map_err(|_| "creation-predecessor-bytes")?;
        storage_fixture::verify_creation_publication(&mut partition, fixture)?;
    }
    if profile == ReadProfile::RmdirReopen {
        storage_fixture::verify_rmdir_retained(&mut partition)?;
        storage_fixture::verify_rmdir_publication(&mut partition)?;
    }
    let name = if profile == ReadProfile::RenameReopen {
        "renamed"
    } else {
        "report"
    };
    let mut root = [0; BYTES];
    let pair = Snapshot {
        slot: state.slot,
        current: state.checkpoint,
        previous,
    };
    let mut mount_owner = prepare_mount(&mut partition, pair, &mut root)?;
    let mounted = &mut mount_owner[0];
    let mut registered = [false; 2];
    if let Err(reason) = validate_shallow_mount(
        mounted,
        state.checkpoint,
        profile,
        name,
        &reads,
        &mut registered,
    ) {
        return release_rejected_mount(mounted, registered, reason);
    }
    assert_eq!(registered, [false; 2]);
    assert_eq!(mounted.ownership(), OwnershipSummary::default());
    run_read_callback(mounted, tables, frames, operation).map(|value| (value, None))
}

/// Retire exactly the validation callers actually registered before a
/// pre-callback rejection. Their descriptor tables own their remaining
/// handles. This release performs no storage read, write or flush.
#[inline(never)]
fn release_rejected_mount<T, D: BlockDevice>(
    mounted: &mut MountedVolume<'_, '_, D, 8, 8>,
    registered: [bool; 2],
    reason: &'static str,
) -> Result<T, &'static str> {
    let before = mounted.ownership();
    crate::arch::serial::line(format_args!(
        "BNIX_STORAGE_VOLUME_PREFLIGHT_FAILURE reason={reason} owners={} descriptors={}",
        before.registered_processes, before.open_descriptors,
    ));
    assert_eq!(
        before.registered_processes,
        registered.into_iter().filter(|&active| active).count(),
        "read-only validation caller ownership changed"
    );
    for (id, active) in [VALIDATION_DENIED, VALIDATION_OWNER]
        .into_iter()
        .zip(registered)
    {
        if active {
            assert!(
                mounted.remove(id).is_ok(),
                "retire admitted validation caller"
            );
        }
    }
    let checkpoint = mounted.checkpoint();
    let evidence = mounted
        .finish_release()
        .expect("release rejected read-only mount");
    assert_eq!(evidence.last_verified_checkpoint, checkpoint);
    assert!(!evidence.recovery_required);
    crate::arch::serial::line(format_args!(
        "BNIX_STORAGE_VOLUME_PREFLIGHT_RELEASE reason={reason} generation={} root_lba={} root_crc={:08x} recovery_required=0 retired_callers={} retired_descriptors={} owners=0 descriptors=0",
        checkpoint.generation,
        checkpoint.root_lba,
        checkpoint.root_checksum,
        before.registered_processes,
        before.open_descriptors,
    ));
    Err(reason)
}

/// Confirm explicit logical retirement even if native callback setup failed
/// before a Service was constructed. Already finished owners return the
/// same evidence without additional I/O.
#[inline(never)]
fn run_read_callback<T, D: BlockDevice>(
    mounted: &mut MountedVolume<'_, '_, D, 8, 8>,
    tables: &Tables,
    frames: &mut FrameAllocator<'_>,
    operation: impl FnOnce(
        &mut MountedVolume<'_, '_, D, 8, 8>,
        &Tables,
        &mut FrameAllocator<'_>,
    ) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    let result = operation(mounted, tables, frames);
    let checkpoint = mounted.checkpoint();
    let evidence = mounted.finish_release().unwrap_or_else(|failure| {
        panic!(
            "read-only mount release after callback {:?}: {failure:?}",
            result.as_ref().err()
        )
    });
    assert_eq!(evidence.last_verified_checkpoint, checkpoint);
    assert!(!evidence.recovery_required);
    if let Err(reason) = &result {
        crate::arch::serial::line(format_args!(
            "BNIX_STORAGE_READ_OWNER_FAILURE_RELEASE reason={reason} generation={} root_lba={} root_crc={:08x} recovery_required=0 owners=0 descriptors=0",
            checkpoint.generation, checkpoint.root_lba, checkpoint.root_checksum,
        ));
    }
    result
}

#[inline(never)]
fn validate_shallow_mount<D: BlockDevice>(
    mounted: &mut MountedVolume<'_, '_, D, 8, 8>,
    expected_checkpoint: Checkpoint,
    profile: ReadProfile,
    name: &str,
    reads: &Cell<u64>,
    registered: &mut [bool; 2],
) -> Result<(), &'static str> {
    let summary = mounted.summary();
    let (directories, files, bytes, owned_blocks) = if profile == ReadProfile::UnlinkReopen {
        (1, 0, 0, 6)
    } else if let Some(fixture) = profile.creation() {
        let (directories, files) = fixture.counts();
        (directories, files, 600, 10)
    } else {
        (1, 1, 600, 9)
    };
    if mounted.checkpoint() != expected_checkpoint
        || summary.directories != directories
        || summary.files != files
        || summary.file_bytes != bytes
        || summary.owned_blocks != owned_blocks
    {
        return Err("volume-summary");
    }
    let denied = VALIDATION_DENIED;
    let owner = VALIDATION_OWNER;
    mounted
        .register(
            denied,
            Credentials {
                uid: 1002,
                gid: 2003,
            },
        )
        .map_err(|_| "caller-registration")?;
    registered[0] = true;
    mounted
        .register(owner, OWNER)
        .map_err(|_| "caller-registration")?;
    registered[1] = true;
    let before = reads.get();
    if !matches!(
        mounted.open(
            denied,
            name,
            open_scratch(
                &mut [EMPTY_EXTENT; 1],
                &mut [None; 2],
                &mut [0; BYTES],
                &mut [0; BYTES]
            ),
            limits()
        ),
        Err(Error::Lookup(volume_read::Error::Denied))
    ) || reads.get() != before
    {
        return Err("volume-permission");
    }
    mounted.remove(denied).map_err(|_| "caller-removal")?;
    registered[0] = false;
    if profile == ReadProfile::UnlinkReopen {
        if !matches!(
            mounted.open(
                owner,
                "report",
                open_scratch(
                    &mut [EMPTY_EXTENT; 1],
                    &mut [None; 2],
                    &mut [0; BYTES],
                    &mut [0; BYTES]
                ),
                limits()
            ),
            Err(Error::Lookup(volume_read::Error::Missing))
        ) {
            return Err("unlink-source-visibility");
        }
        mounted.remove(owner).map_err(|_| "caller-removal")?;
        registered[1] = false;
        return Ok(());
    }
    if profile == ReadProfile::RenameReopen
        && !matches!(
            mounted.open(
                owner,
                "report",
                open_scratch(
                    &mut [EMPTY_EXTENT; 1],
                    &mut [None; 2],
                    &mut [0; BYTES],
                    &mut [0; BYTES]
                ),
                limits()
            ),
            Err(Error::Lookup(volume_read::Error::Missing))
        )
    {
        return Err("rename-source-visibility");
    }
    let descriptor = mounted
        .open(
            owner,
            name,
            open_scratch(
                &mut [EMPTY_EXTENT; 1],
                &mut [None; 2],
                &mut [0; BYTES],
                &mut [0; BYTES],
            ),
            limits(),
        )
        .map_err(|_| "file-open")?;
    let mut payload = [0; 600];
    if mounted
        .read(
            owner,
            descriptor,
            &mut payload,
            ReadScratch {
                inode: &mut [0; BYTES],
                sector: &mut [0; BYTES],
                limit: NonZeroU32::MIN,
            },
        )
        .ok()
        != Some(payload.len())
        || !payload.iter().enumerate().all(|(index, &byte)| {
            let expected = if profile == ReadProfile::RangeReopen && (509..519).contains(&index) {
                b"BNIX-RANGE"[index - 509]
            } else {
                (index as u8).wrapping_mul(17).wrapping_add(0x42)
            };
            byte == expected
        })
        || mounted.seek(owner, descriptor, Seek::Current(0)).ok() != Some(600)
    {
        return Err("file-payload");
    }
    let before_eof = reads.get();
    let mut eof = [0x23];
    if mounted
        .read(
            owner,
            descriptor,
            &mut eof,
            ReadScratch {
                inode: &mut [0; BYTES],
                sector: &mut [0; BYTES],
                limit: NonZeroU32::MIN,
            },
        )
        .ok()
        != Some(0)
        || eof != [0x23]
        || reads.get() != before_eof
    {
        return Err("file-eof");
    }
    if let Some(fixture) = profile.creation() {
        verify_created_mounted(mounted, owner, fixture)?;
    }
    if profile == ReadProfile::RmdirReopen {
        verify_removed_mounted(mounted, owner)?;
    }
    mounted.remove(owner).map_err(|_| "caller-removal")?;
    registered[1] = false;
    if !matches!(
        mounted.seek(owner, descriptor, Seek::Current(0)),
        Err(Error::UnknownProcess)
    ) {
        return Err("caller-retirement");
    }
    Ok(())
}

// Keep the small new-entry lookup/EOF scratch outside the active native
// callback's stack frame, just like the heap-owned mounted inventory.
#[inline(never)]
fn verify_created_mounted<D: BlockDevice>(
    mounted: &mut MountedVolume<'_, '_, D, 8, 8>,
    owner: NonZeroU64,
    fixture: CreationFixture,
) -> Result<(), &'static str> {
    let mut open = |name| {
        mounted.open(
            owner,
            name,
            open_scratch(
                &mut [EMPTY_EXTENT; 2],
                &mut [None; 2],
                &mut [0; BYTES],
                &mut [0; BYTES],
            ),
            limits(),
        )
    };
    if fixture == CreationFixture::Directory {
        if !matches!(
            open(fixture.name()),
            Err(Error::Lookup(volume_read::Error::NotFile))
        ) || !matches!(
            open("folder/missing"),
            Err(Error::Lookup(volume_read::Error::Missing))
        ) {
            return Err("creation-entry-visibility");
        }
        return Ok(());
    }
    let descriptor = open(fixture.name()).map_err(|_| "created-file-open")?;
    let mut eof = [0x23];
    if mounted
        .read(
            owner,
            descriptor,
            &mut eof,
            ReadScratch {
                inode: &mut [0; BYTES],
                sector: &mut [0; BYTES],
                limit: NonZeroU32::MIN,
            },
        )
        .ok()
        != Some(0)
        || eof != [0x23]
        || mounted.seek(owner, descriptor, Seek::Current(0)).ok() != Some(0)
    {
        return Err("created-file-eof");
    }
    mounted
        .close(owner, descriptor)
        .map_err(|_| "created-file-close")?;
    Ok(())
}

#[inline(never)]
fn verify_removed_mounted<D: BlockDevice>(
    mounted: &mut MountedVolume<'_, '_, D, 8, 8>,
    owner: NonZeroU64,
) -> Result<(), &'static str> {
    for path in ["folder", "folder/missing"] {
        if !matches!(
            mounted.open(
                owner,
                path,
                open_scratch(
                    &mut [EMPTY_EXTENT; 2],
                    &mut [None; 2],
                    &mut [0; BYTES],
                    &mut [0; BYTES]
                ),
                limits()
            ),
            Err(Error::Lookup(volume_read::Error::Missing))
        ) {
            return Err("rmdir-directory-visibility");
        }
    }
    Ok(())
}

fn reserve_native_owner<T>() -> Result<Vec<T>, &'static str> {
    let mut owner = Vec::new();
    owner
        .try_reserve_exact(1)
        .map_err(|_| "native-volume-allocation")?;
    Ok(owner)
}

fn prepare_native_mount<'device, 'root, D: BlockDevice>(
    device: &'device mut D,
    root: &'root mut [u8],
    inventory: &mut Inventory,
    identity: [u8; 16],
    state: Snapshot,
    budget: u32,
) -> Result<Vec<MountedVolume<'device, 'root, D, 8, 8>>, &'static str> {
    mount_reserved(
        reserve_native_owner()?,
        device,
        root,
        inventory,
        identity,
        state,
        budget,
    )
}

// Keep the large by-value mount temporary out of the caller's stack frame.
// The guard profile reserves its one owner before the protection maps.
#[inline(never)]
fn mount_reserved<'device, 'root, D: BlockDevice>(
    mut owner: Vec<MountedVolume<'device, 'root, D, 8, 8>>,
    device: &'device mut D,
    root: &'root mut [u8],
    inventory: &mut Inventory,
    identity: [u8; 16],
    state: Snapshot,
    budget: u32,
) -> Result<Vec<MountedVolume<'device, 'root, D, 8, 8>>, &'static str> {
    if !owner.is_empty() || owner.capacity() == 0 {
        return Err("native-volume-allocation");
    }
    let mounted =
        MountedVolume::mount_snapshot(device, identity, state, root, inventory.scratch(), budget)
            .map_err(|error| match error {
            bnix_rootfs::mounted::MountError::SnapshotChanged => "native-volume-snapshot",
            _ => "native-volume-inventory",
        })?;
    owner.push(mounted);
    Ok(owner)
}

#[inline(never)]
fn mount_native<T, D: BlockDevice>(
    device: &mut D,
    tables: &Tables,
    frames: &mut FrameAllocator<'_>,
    scope: Scope,
    operation: impl FnOnce(
        &mut MountedVolume<'_, '_, D, 8, 8>,
        &Tables,
        &mut FrameAllocator<'_>,
    ) -> Result<T, &'static str>,
) -> Result<(T, Option<storage_native::Evidence>), &'static str> {
    let state = storage_native::snapshot(device, scope)?;
    if state.current.generation.get() < 13
        || (scope == Scope::NestedDirectory && state.current.generation.get() != 14)
        || (matches!(
            scope,
            Scope::NestedFixedRange | Scope::NestedLargeFixedRange
        ) && state.current.generation.get() != 13)
    {
        return Err("native-reopen-generation");
    }
    let mut inventory = Inventory::new()?;
    inventory.scan(device, scope, state.previous, state.current)?;
    let summary = inventory.scan(device, scope, state.current, state.previous)?;
    if scope == Scope::NestedLargeFixedRange {
        storage_nested::verify_large_media(device, state)?;
    }
    let evidence = storage_native::Evidence::new(state, &summary);
    let mut root = [0; BYTES];
    let mut mount_owner = prepare_native_mount(
        device,
        &mut root,
        &mut inventory,
        scope.guid(3),
        state,
        scope.budget(),
    )?;
    let mounted = &mut mount_owner[0];
    if mounted.checkpoint() != state.current || *mounted.summary() != summary {
        return release_rejected_mount(mounted, [false; 2], "native-reopen-mount");
    }
    let result = run_read_callback(mounted, tables, frames, operation)?;
    Ok((result, Some(evidence)))
}

#[inline(never)]
fn mount_inventory<T, D: BlockDevice>(
    device: &mut D,
    tables: &Tables,
    frames: &mut FrameAllocator<'_>,
    reads: &Cell<u64>,
    operation: impl FnOnce(
        &mut MountedVolume<'_, '_, D, 8, 8>,
        &Tables,
        &mut FrameAllocator<'_>,
    ) -> Result<T, &'static str>,
) -> Result<(T, Option<storage_native::Evidence>), &'static str> {
    let recovered = recover(device, &mut [0; BYTES]).map_err(|_| "inventory-recovery")?;
    let previous = recovered.other.map_err(|_| "inventory-peer")?;
    let state = Snapshot {
        slot: recovered.slot,
        current: recovered.checkpoint,
        previous,
    };
    let identity = inventory_guid(3);
    if state.slot != 1
        || state.current.volume != identity
        || state.previous.volume != identity
        || state.current.generation.get() != 2
        || state.previous.generation.get() != 1
        || state.current.root_lba != 3
        || state.previous.root_lba != 2
    {
        return Err("inventory-checkpoint-identity");
    }
    let mut inventory = Inventory::readonly_inventory()?;
    // Independently scan both complete retained trees under the same
    // exclusive immutable device borrow.
    let mut selected = None;
    for (current, peer) in [
        (state.previous, state.current),
        (state.current, state.previous),
    ] {
        let summary = inventory::scan(
            device,
            current,
            Some(peer),
            inventory.scratch(),
            INVENTORY_BUDGET,
        )
        .map_err(|error| match error {
            inventory::Error::Overlap(_) => "inventory-overlap",
            _ => "inventory-invalid",
        })?;
        if summary.directories != 41
            || summary.files != 1000
            || summary.file_bytes != 2
            || summary.owned_blocks != 1166
        {
            return Err("inventory-summary");
        }
        let root = volume::Root::parse(
            device.geometry(),
            current.root_lba,
            inventory.scratch().root,
        )
        .map_err(|_| "inventory-root-format")?;
        let owner = volume::RootDirectory {
            inode: NonZeroU64::MIN,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o700,
        };
        if root.directory != owner
            || !root.directory_extents().eq([Extent { start: 4, end: 6 }])
            || !root.index_extents().eq([Extent {
                start: 64,
                end: 102,
            }])
        {
            return Err("inventory-root-shape");
        }
        selected = Some(summary);
    }
    let summary = selected.ok_or("inventory-summary")?;
    let mut root = [0; BYTES];
    let mut owner = prepare_native_mount(
        device,
        &mut root,
        &mut inventory,
        identity,
        state,
        INVENTORY_BUDGET,
    )?;
    let mounted = &mut owner[0];
    if mounted.checkpoint() != state.current || *mounted.summary() != summary {
        return release_rejected_mount(mounted, [false; 2], "inventory-reopen-mount");
    }

    let mut registered = false;
    if let Err(reason) = verify_inventory_denied(mounted, reads, &mut registered) {
        return release_rejected_mount(mounted, [registered, false], reason);
    }
    assert!(!registered);
    let result = run_read_callback(mounted, tables, frames, operation)?;
    Ok((result, Some(storage_native::Evidence::new(state, &summary))))
}

#[inline(never)]
fn verify_inventory_denied<D: BlockDevice>(
    mounted: &mut MountedVolume<'_, '_, D, 8, 8>,
    reads: &Cell<u64>,
    registered: &mut bool,
) -> Result<(), &'static str> {
    let caller = VALIDATION_DENIED;
    mounted
        .register(
            caller,
            Credentials {
                uid: 1002,
                gid: 2003,
            },
        )
        .map_err(|_| "inventory-caller")?;
    *registered = true;
    let before = reads.get();
    let result = mounted.open(
        caller,
        "dir-00/dir-00",
        open_scratch(
            &mut [EMPTY_EXTENT; 8],
            &mut [],
            &mut [0; BYTES],
            &mut [0; BYTES],
        ),
        limits(),
    );
    mounted
        .remove(caller)
        .map_err(|_| "inventory-caller-cleanup")?;
    *registered = false;
    if !matches!(result, Err(Error::Lookup(volume_read::Error::Denied))) || before != reads.get() {
        return Err("inventory-denied-read");
    }
    Ok(())
}
