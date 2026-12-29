//! Polling VirtIO block requests through an exclusive authorized q35 endpoint.

use bnix_memory::{FRAME_BYTES, FrameAllocator};
use bnix_virtio_pci::{
    Bar, Region, Transport,
    bar::{
        assignment::{self, Placement, Temporary},
        size_unassigned_memory,
    },
    block::{BarIo, BlockConfiguration},
    read::Reader,
};
use core::{num::NonZeroU16, ops::Range, ptr};

use crate::{
    arch::serial,
    memory::paging::{
        Tables,
        platform_dma::DmaFrame,
        platform_mmio::{HardwareMmioAuthority, HardwareMmioGroupAuthority},
    },
};

#[cfg(feature = "vm-test")]
use super::wait_hotplug;
use super::{HotplugFixture, SizingConfig};

#[path = "pci_read_blocks.rs"]
mod blocks;

#[cfg(feature = "vm-test")]
#[path = "pci_read_file.rs"]
mod file;
#[cfg(feature = "vm-test")]
pub(crate) use file::probe_hotplug_virtio_file_read;

#[cfg(feature = "vm-test")]
#[path = "pci_read_fat32.rs"]
mod fat32;
#[cfg(feature = "vm-test")]
pub(crate) use fat32::probe_hotplug_virtio_fat32;

#[cfg(feature = "vm-test")]
#[path = "pci_read_flush.rs"]
mod flush;
#[cfg(feature = "vm-test")]
pub(crate) use flush::probe_hotplug_virtio_flush;

#[cfg(feature = "vm-test")]
#[path = "pci_read_gpt.rs"]
mod gpt;
#[cfg(feature = "vm-test")]
pub(crate) use gpt::probe_hotplug_virtio_gpt;

#[cfg(feature = "vm-test")]
#[path = "pci_read_inventory.rs"]
mod inventory;
#[cfg(feature = "vm-test")]
pub(crate) use inventory::probe_hotplug_virtio_inventory;

#[cfg(feature = "vm-test")]
#[path = "pci_read_namespace_edit.rs"]
mod namespace_edit;
#[cfg(feature = "vm-test")]
pub(crate) use namespace_edit::probe_hotplug_virtio_namespace_edit;

#[path = "pci_read_queue.rs"]
mod queue;
#[cfg(feature = "vm-test")]
use queue::QUEUE_SIZE;
use queue::{BYTES, RequestQueue};

#[cfg(feature = "vm-test")]
#[path = "pci_read_root.rs"]
mod root;
#[cfg(feature = "vm-test")]
pub(crate) use root::probe_hotplug_virtio_root_recovery;

#[cfg(feature = "vm-test")]
#[path = "pci_read_root_commit.rs"]
mod root_commit;
#[cfg(feature = "vm-test")]
pub(crate) use root_commit::probe_hotplug_virtio_root_commit;

#[cfg(any(feature = "vm-test", feature = "storage-write-service"))]
#[path = "pci_write_blocks.rs"]
mod write_blocks;

#[cfg(feature = "vm-test")]
#[path = "pci_read_replacement.rs"]
mod replacement;
#[cfg(feature = "vm-test")]
pub(crate) use replacement::probe_hotplug_virtio_replacement;

#[cfg(feature = "vm-test")]
#[path = "pci_read_volume.rs"]
mod volume;
#[cfg(feature = "vm-test")]
pub(crate) use volume::probe_hotplug_virtio_volume;

#[cfg(feature = "vm-test")]
#[path = "pci_read_write.rs"]
mod write;
#[cfg(feature = "vm-test")]
pub(crate) use write::probe_hotplug_virtio_write;

#[cfg(feature = "vm-test")]
#[path = "pci_read_write_at.rs"]
mod write_at;
#[cfg(feature = "vm-test")]
pub(crate) use write_at::probe_hotplug_virtio_write_at;

#[cfg(feature = "vm-test")]
#[path = "pci_read_streaming.rs"]
mod streaming;
#[cfg(feature = "vm-test")]
pub(crate) use streaming::probe_hotplug_virtio_streaming;

#[cfg(feature = "vm-test")]
const LBA: u64 = 7;
#[cfg(feature = "vm-test")]
const SECTOR_FIXTURE_BLOCKS: u64 = 4096;
#[cfg(feature = "storage-service")]
#[path = "pci_read_service.rs"]
mod service;
#[cfg(feature = "storage-service")]
pub(crate) use service::StorageVolume;
#[cfg(feature = "storage-service")]
#[path = "pci_storage_fixture.rs"]
mod storage_fixture;
#[cfg(feature = "storage-service")]
#[path = "pci_storage_native.rs"]
pub(super) mod storage_native;
#[cfg(feature = "storage-service")]
#[path = "pci_storage_nested.rs"]
mod storage_nested;
#[cfg(feature = "storage-service")]
pub(super) use storage_fixture::ReadProfile;
#[cfg(feature = "storage-write-service")]
pub(super) use storage_fixture::WriteProfile;
#[cfg(feature = "storage-write-service")]
#[path = "pci_read_write_service.rs"]
mod write_service;
#[cfg(feature = "storage-write-service")]
pub(crate) use storage_native::FixedRangePolicy;
#[cfg(feature = "storage-write-service")]
pub(crate) use write_service::StorageWritable;
const RESET_ATTEMPTS: NonZeroU16 = NonZeroU16::new(64).unwrap();
#[cfg(feature = "vm-test")]
type Payload = [u8; BYTES];

struct Aperture<'a, 'lease, 'config> {
    pages: [u64; 3],
    lease: &'a mut Temporary<'lease, SizingConfig<'config>>,
}

// SAFETY: Every page belongs to the exclusive checked bridge window and BAR.
// The bound lease verifies exact MEM/BME-off readback; paging excludes aliases.
unsafe impl HardwareMmioAuthority for Aperture<'_, '_, '_> {
    fn physical_page(&self) -> u64 {
        self.pages[0]
    }

    fn check_decode_off(&mut self) -> Result<(), &'static str> {
        self.lease
            .check_decode_off()
            .map_err(|_| "PCI Command restore unverified")
    }
}

// SAFETY: The extra pages carry the same checked BAR provenance and lease.
unsafe impl HardwareMmioGroupAuthority for Aperture<'_, '_, '_> {
    fn other_physical_pages(&self) -> [u64; 2] {
        [self.pages[1], self.pages[2]]
    }
}

/// Read and validate LBA 7 of the disposable read-only fixture.
///
/// # Safety
/// Run on the sole BSP with the dedicated q35/OVMF root port and no IOMMU
/// remapping. The host inserts only the exclusive reset-state fixture after
/// READY and must not remove or reconfigure it before this probe returns.
#[cfg(feature = "vm-test")]
pub(crate) unsafe fn probe_hotplug_virtio_read(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
) {
    // SAFETY: The caller establishes the exclusive late-insertion contract.
    let (bus, payload) = unsafe { probe(tables, frames, read_sector) };
    let Some(payload) = payload else {
        serial::line(format_args!("BNIX_VIRTIO_READ target=absent bus={bus:02x}"));
        return;
    };
    assert!(
        payload
            .iter()
            .copied()
            .enumerate()
            .all(|(index, byte)| byte == (index as u8).wrapping_mul(31).wrapping_add(0x5a)),
        "VirtIO fixture sector differs"
    );
    serial::line(format_args!(
        "BNIX_VIRTIO_READ bdf={bus:02x}:00.0 vendor=1af4 device=1042 queue={QUEUE_SIZE} lba={LBA} bytes={BYTES} matches=1 readonly=1 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1",
    ));
}

/// Run one bounded workload on the scoped read-only queue.
///
/// # Safety
/// The same exclusive QEMU fixture contract as the public probes applies.
#[cfg(feature = "vm-test")]
unsafe fn probe<T>(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    operation: impl FnOnce(&mut Reader<'_, ReadBus<'_>>) -> Result<T, &'static str>,
) -> (u8, Option<T>) {
    // SAFETY: The caller establishes the exclusive QEMU device and DMA contract.
    unsafe {
        probe_device(tables, frames, Access::BusMaster, |adapter| {
            run_workload(adapter, operation)
        })
    }
}

/// A read-only workload may execute bounded native tasks in the scoped root.
/// Its return value cannot borrow the temporary mapping or allocator.
///
/// # Safety
/// The exclusive fixture contract applies. Retire each task before returning.
#[cfg(feature = "vm-test")]
unsafe fn probe_with_context<T>(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    operation: impl FnOnce(
        &mut Reader<'_, ReadBus<'_>>,
        &Tables,
        &mut FrameAllocator<'_>,
    ) -> Result<T, &'static str>,
) -> (u8, Option<T>) {
    // SAFETY: The caller establishes exclusive device and scoped task ownership.
    unsafe {
        probe_device_with_context(
            tables,
            frames,
            Access::BusMaster,
            |adapter, tables, frames| {
                run_workload(adapter, |reader| operation(reader, tables, frames))
            },
        )
    }
}

enum Access {
    #[cfg(feature = "vm-test")]
    MmioOnly,
    #[cfg(feature = "vm-test")]
    BusMaster,
    #[cfg(feature = "storage-service")]
    ReadOnlyStorage,
    #[cfg(feature = "storage-write-service")]
    ReadWriteStorage,
}

/// Run a workload with a checked endpoint Command state and shared teardown.
///
/// # Safety
/// The caller must guarantee the same exclusive, disposable QEMU fixture
/// and DMA contract as the official probe. MMIO-only workloads cannot DMA.
#[cfg(feature = "vm-test")]
unsafe fn probe_device<T>(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    access: Access,
    operation: impl FnOnce(&mut BlockConfiguration<ReadBus<'_>>) -> Result<T, &'static str>,
) -> (u8, Option<T>) {
    // SAFETY: The caller establishes the exclusive fixture contract.
    unsafe { probe_device_with_context(tables, frames, access, |adapter, _, _| operation(adapter)) }
}

#[cfg(feature = "vm-test")]
unsafe fn probe_device_with_context<T>(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    access: Access,
    operation: impl FnOnce(
        &mut BlockConfiguration<ReadBus<'_>>,
        &Tables,
        &mut FrameAllocator<'_>,
    ) -> Result<T, &'static str>,
) -> (u8, Option<T>) {
    // SAFETY: The caller establishes the exclusive late-insertion contract.
    let (bus, fixture) = unsafe { wait_hotplug(true) };
    let Some(mut fixture) = fixture else {
        return (bus, None);
    };
    let result = run_admitted_device(tables, frames, &mut fixture, access, operation);
    drop(fixture);
    let payload = result.unwrap_or_else(|error| panic!("VirtIO fixture failed: {error}"));
    (bus, Some(payload))
}

/// A checked endpoint already has unique late-insertion ownership. An ordinary
/// workload may refuse its media after verified teardown, while uncertain
/// reset/Command/BAR restoration still halts and quarantines DMA resources.
fn run_admitted_device<T>(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    fixture: &mut HotplugFixture,
    access: Access,
    operation: impl FnOnce(
        &mut BlockConfiguration<ReadBus<'_>>,
        &Tables,
        &mut FrameAllocator<'_>,
    ) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    let windows = fixture.windows.expect("validated PCI bridge windows");
    let initial_frames = frames.available();
    let mut config = SizingConfig {
        io: &mut fixture.io,
        address: fixture.address,
    };
    let sizes = size_unassigned_memory(&mut config, &fixture.snapshot)
        .unwrap_or_else(|error| panic!("VirtIO BAR sizing: {error:?}"));
    let mut dma = DmaFrame::allocate(tables, frames).expect("VirtIO DMA32 frame");
    let result = assignment::with_temporary(
        &mut config,
        &fixture.snapshot,
        sizes,
        windows,
        |lease, placements| {
            inspect(
                tables,
                frames,
                lease,
                placements,
                &fixture.snapshot,
                &mut dma,
                (access, operation),
            )
        },
    )
    .unwrap_or_else(|error| panic!("VirtIO BAR restore failed, DMA quarantined: {error:?}"))
    .unwrap_or_else(|error| panic!("VirtIO quiescence unverified, DMA quarantined: {error}"));
    // SAFETY: inspect confirmed device reset and exact MEM/BME-off readback
    // before unmapping. The outer lease also restored the BARs.
    unsafe { dma.release(frames) }.expect("VirtIO DMA frame release");
    assert_eq!(frames.available(), initial_frames, "VirtIO leaked frames");
    result
}

#[cfg(feature = "storage-service")]
pub(super) fn run_storage<T>(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    fixture: &mut HotplugFixture,
    profile: ReadProfile,
    operation: impl FnOnce(
        &mut StorageVolume<'_, '_, '_, '_, '_, '_>,
        &Tables,
        &mut FrameAllocator<'_>,
    ) -> Result<T, &'static str>,
) -> Result<(T, Option<storage_native::Evidence>), &'static str> {
    run_admitted_device(
        tables,
        frames,
        fixture,
        Access::ReadOnlyStorage,
        |adapter, tables, frames| {
            run_workload(adapter, |reader| {
                service::mount_and_read(reader, tables, frames, profile, operation)
            })
        },
    )
}
#[cfg(feature = "storage-write-service")]
pub(super) fn run_write_storage<T>(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    fixture: &mut HotplugFixture,
    profile: WriteProfile,
    operation: impl FnOnce(
        &mut StorageWritable<'_, '_>,
        &Tables,
        &mut FrameAllocator<'_>,
    ) -> Result<T, &'static str>,
) -> Result<(T, write_service::Evidence), &'static str> {
    run_admitted_device(
        tables,
        frames,
        fixture,
        Access::ReadWriteStorage,
        |adapter, tables, frames| {
            write_service::mount_and_write(adapter, tables, frames, profile, operation)
        },
    )
}

fn inspect<T>(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    lease: &mut Temporary<'_, SizingConfig<'_>>,
    placements: &[Option<Placement>; 6],
    snapshot: &[u8; 256],
    dma: &mut DmaFrame,
    workload: (
        Access,
        impl FnOnce(
            &mut BlockConfiguration<ReadBus<'_>>,
            &Tables,
            &mut FrameAllocator<'_>,
        ) -> Result<T, &'static str>,
    ),
) -> Result<Result<T, &'static str>, &'static str> {
    let bars = placements.map(|entry| match entry {
        Some(placement) => Bar::Memory {
            bytes: placement.end - placement.base,
        },
        None => Bar::Absent,
    });
    let transport =
        Transport::discover(snapshot, bars).map_err(|_| "invalid VirtIO capabilities")?;
    check_interrupts_disabled(snapshot)?;
    let common = RegionPage::new(transport.common, placements)?;
    let device = RegionPage::new(transport.device.ok_or("missing device region")?, placements)?;
    let notify = RegionPage::new(transport.notify.region(), placements)?;
    let mut authority = Aperture {
        pages: [common.physical, device.physical, notify.physical],
        lease,
    };
    let queue = RequestQueue::new(dma)?;
    let mut mapping = tables
        .map_platform_mmio_group(&mut authority, frames)
        .map_err(|_| "VirtIO grouped MMIO mapping refused")?;
    let [common_va, device_va, notify_va] = mapping.virtual_pages().expect("verified MMIO group");
    let adapter = BlockConfiguration::discover(
        snapshot,
        bars,
        ReadBus {
            common: common.mapped(common_va),
            device: device.mapped(device_va),
            notify: notify.mapped(notify_va),
            queue,
            #[cfg(any(feature = "vm-test", feature = "storage-write-service"))]
            flush_clock: None,
        },
        RESET_ATTEMPTS,
    );
    let result = match adapter {
        Err(_) => Err("checked VirtIO register layout refused"),
        Ok(mut adapter) => {
            let status = adapter.registers().common.device_status;
            let (authority, tables, frames) = mapping.workload_parts();
            let lease = &mut authority.lease;
            match lease.with_decode(|| adapter.bus_mut().read_u8(status.bar(), status.offset())) {
                Ok(Ok(0)) => {
                    let (access, operation) = workload;
                    let admission = match access {
                        #[cfg(feature = "storage-service")]
                        Access::ReadOnlyStorage => lease
                            .with_decode(|| storage_features(&mut adapter))
                            .map_err(|_| "storage readonly feature access failed")
                            .and_then(|result| result)
                            .map(|(low, high)| {
                                if low & BLOCK_READ_ONLY != 0 && high & VERSION_ONE != 0 {
                                    Ok(())
                                } else {
                                    Err("not-readonly")
                                }
                            }),
                        #[cfg(feature = "storage-write-service")]
                        Access::ReadWriteStorage => lease
                            .with_decode(|| storage_features(&mut adapter))
                            .map_err(|_| "storage writable feature access failed")
                            .and_then(|result| result)
                            .map(|(low, high)| {
                                if high & VERSION_ONE == 0 {
                                    Err("version-unsupported")
                                } else if low & BLOCK_READ_ONLY != 0 {
                                    Err("readonly")
                                } else if low & BLOCK_FLUSH == 0 {
                                    Err("flush-unsupported")
                                } else {
                                    let clock = crate::arch::flush_clock::Clock::calibrate()
                                        .map_err(|_| "flush-clock")?;
                                    adapter.bus_mut().flush_clock = Some(clock);
                                    Ok(())
                                }
                            }),
                        #[cfg(feature = "vm-test")]
                        _ => Ok(Ok(())),
                    };
                    match admission {
                        Ok(Err(reason)) => Ok(Err(reason)),
                        Err(error) => Err(error),
                        Ok(Ok(())) => {
                            let run = || {
                                let result = operation(&mut adapter, tables, frames);
                                adapter
                                    .reset(RESET_ATTEMPTS)
                                    .map_err(|_| "device reset unacknowledged")?;
                                Ok(result)
                            };
                            match access {
                                #[cfg(feature = "vm-test")]
                                Access::MmioOnly => lease.with_decode(run),
                                #[cfg(feature = "vm-test")]
                                Access::BusMaster => lease.with_bus_master(run),
                                #[cfg(feature = "storage-service")]
                                Access::ReadOnlyStorage => lease.with_bus_master(run),
                                #[cfg(feature = "storage-write-service")]
                                Access::ReadWriteStorage => lease.with_bus_master(run),
                            }
                            .map_err(|_| "active PCI command transaction failed")
                            .and_then(|value| value)
                        }
                    }
                }
                _ => Err("device failed inactive status preflight"),
            }
        }
    };
    mapping.revoke().map_err(|_| "MMIO revocation refused")?;
    result
}

// VirtIO 1.2: VIRTIO_BLK_F_RO is bit 5, VIRTIO_BLK_F_FLUSH is bit 9
// in bank zero, and VIRTIO_F_VERSION_1 is bit zero in bank one.
#[cfg(feature = "storage-service")]
const BLOCK_READ_ONLY: u32 = 1 << 5;
#[cfg(feature = "storage-service")]
const VERSION_ONE: u32 = 1;
#[cfg(feature = "storage-write-service")]
const BLOCK_FLUSH: u32 = 1 << 9;

#[cfg(feature = "storage-service")]
fn storage_features(
    adapter: &mut BlockConfiguration<ReadBus<'_>>,
) -> Result<(u32, u32), &'static str> {
    // Save and restore the reset-state selector under MEM-only decode.
    let registers = adapter.registers().common;
    let selector = registers.device_feature_select;
    let feature = registers.device_feature;
    let bus = adapter.bus_mut();
    let saved = bus.read_le32(selector.bar(), selector.offset())?;
    let features = (|| {
        bus.write_le32(selector.bar(), selector.offset(), 0)?;
        let low = bus.read_le32(feature.bar(), feature.offset())?;
        bus.write_le32(selector.bar(), selector.offset(), 1)?;
        let high = bus.read_le32(feature.bar(), feature.offset())?;
        Ok((low, high))
    })();
    bus.write_le32(selector.bar(), selector.offset(), saved)?;
    if bus.read_le32(selector.bar(), selector.offset())? != saved {
        return Err("storage feature selector restore failed");
    }
    features
}
fn run_workload<T>(
    adapter: &mut BlockConfiguration<ReadBus<'_>>,
    operation: impl FnOnce(&mut Reader<'_, ReadBus<'_>>) -> Result<T, &'static str>,
) -> Result<T, &'static str> {
    let layout = adapter.bus_mut().queue.layout();
    let polls = NonZeroU16::new(u16::MAX).unwrap();
    let mut reader =
        Reader::start_read_only(adapter, layout, RESET_ATTEMPTS, polls).map_err(|error| {
            serial::line(format_args!("VirtIO initialization: {error:?}"));
            "initialization failed"
        })?;

    operation(&mut reader)
}

#[cfg(feature = "vm-test")]
fn read_sector(reader: &mut Reader<'_, ReadBus<'_>>) -> Result<Payload, &'static str> {
    if reader.block_config().block_count() != SECTOR_FIXTURE_BLOCKS {
        return Err("unexpected sector fixture geometry");
    }
    let mut data = [0; BYTES];
    let bytes = reader.read(LBA..LBA + 1, &mut data).map_err(|error| {
        serial::line(format_args!("VirtIO transfer: {error:?}"));
        "sector transfer failed"
    })?;
    if bytes != BYTES {
        return Err("sector transfer length differs");
    }
    Ok(data)
}

// Check the entire conventional linked capability list even before BAR sizing.
pub(super) fn check_interrupts_disabled(snapshot: &[u8; 256]) -> Result<(), &'static str> {
    let mut capability = usize::from(snapshot[0x34]);
    let mut visited = [false; 64];
    while capability != 0 {
        if !(0x40..=0xfc).contains(&capability)
            || !capability.is_multiple_of(4)
            || visited[capability / 4]
        {
            return Err("invalid interrupt capability chain");
        }
        visited[capability / 4] = true;
        let [kind, next, lower, upper] = <[u8; 4]>::try_from(
            snapshot
                .get(capability..capability + 4)
                .ok_or("truncated interrupt capability")?,
        )
        .map_err(|_| "truncated PCI interrupt capability")?;
        let control = u16::from_le_bytes([lower, upper]);
        if (kind == 0x05 && control & 1 != 0) || (kind == 0x11 && control & (1 << 15) != 0) {
            return Err("MSI or MSI-X enabled on fixture");
        }
        capability = usize::from(next);
    }
    Ok(())
}

struct RegionPage {
    region: Region,
    physical: u64,
    offset: u64,
}

impl RegionPage {
    fn new(region: Region, placements: &[Option<Placement>; 6]) -> Result<Self, &'static str> {
        let bar = placements[usize::from(region.bar())].ok_or("VirtIO BAR is unowned")?;
        let range = region.offsets();
        let start = bar
            .base
            .checked_add(range.start)
            .ok_or("region start wraps")?;
        let end = bar.base.checked_add(range.end).ok_or("region end wraps")?;
        let physical = start & !(FRAME_BYTES - 1);
        let page_end = physical.checked_add(FRAME_BYTES).ok_or("page end wraps")?;
        if physical < bar.base || page_end > bar.end || end > page_end {
            return Err("VirtIO region does not fit its authorized page");
        }
        Ok(Self {
            region,
            physical,
            offset: physical - bar.base,
        })
    }

    fn mapped(self, virtual_page: u64) -> MappedRegion {
        MappedRegion {
            bar: self.region.bar(),
            registers: self.region.offsets(),
            offset: self.offset,
            virtual_page,
            kernel_root: crate::arch::paging::root(),
        }
    }
}

struct MappedRegion {
    bar: u8,
    registers: Range<u64>,
    offset: u64,
    virtual_page: u64,
    kernel_root: u64,
}

impl MappedRegion {
    fn address<T>(&self, bar: u8, offset: u64) -> Result<*mut T, &'static str> {
        // Scoped user slices may temporarily run with IF set in user roots.
        // Each actual register access must return to the owning masked BSP.
        if crate::arch::paging::root() != self.kernel_root
            || !crate::arch::paging::interrupts_disabled()
        {
            return Err("VirtIO MMIO requires the owning masked kernel root");
        }
        let width = size_of::<T>() as u64;
        let end = offset.checked_add(width).ok_or("register wraps")?;
        if bar != self.bar
            || !offset.is_multiple_of(width)
            || offset < self.registers.start
            || end > self.registers.end
        {
            return Err("register outside authorized VirtIO region");
        }
        Ok(ptr::with_exposed_provenance_mut(
            (self.virtual_page + (offset - self.offset)) as usize,
        ))
    }
}

struct ReadBus<'a> {
    common: MappedRegion,
    device: MappedRegion,
    notify: MappedRegion,
    queue: RequestQueue<'a>,
    #[cfg(any(feature = "vm-test", feature = "storage-write-service"))]
    flush_clock: Option<crate::arch::flush_clock::Clock>,
}

impl BarIo for ReadBus<'_> {
    type Error = &'static str;

    fn read_u8(&mut self, bar: u8, offset: u64) -> Result<u8, Self::Error> {
        let address = self.common.address::<u8>(bar, offset)?;
        // SAFETY: The scoped UC common page is live at this validated field.
        Ok(unsafe { address.read_volatile() })
    }

    fn read_le16(&mut self, bar: u8, offset: u64) -> Result<u16, Self::Error> {
        let address = self.common.address::<u16>(bar, offset)?;
        // SAFETY: The checked field is aligned inside the live UC page.
        Ok(u16::from_le(unsafe { address.read_volatile() }))
    }

    fn read_le32(&mut self, bar: u8, offset: u64) -> Result<u32, Self::Error> {
        let address = self
            .common
            .address::<u32>(bar, offset)
            .or_else(|_| self.device.address::<u32>(bar, offset))?;
        // SAFETY: Both checked regions have a live UC page.
        Ok(u32::from_le(unsafe { address.read_volatile() }))
    }

    fn write_u8(&mut self, bar: u8, offset: u64, value: u8) -> Result<(), Self::Error> {
        let address = self.common.address::<u8>(bar, offset)?;
        // SAFETY: The private bus writes the validated common status register.
        unsafe { address.write_volatile(value) };
        Ok(())
    }

    fn write_le16(&mut self, bar: u8, offset: u64, value: u16) -> Result<(), Self::Error> {
        let address = self
            .common
            .address::<u16>(bar, offset)
            .or_else(|_| self.notify.address::<u16>(bar, offset))?;
        // SAFETY: The register is aligned in a live UC page. Reader provides
        // a typed notification and publishes its available index beforehand.
        unsafe { address.write_volatile(value.to_le()) };
        Ok(())
    }

    fn write_le32(&mut self, bar: u8, offset: u64, value: u32) -> Result<(), Self::Error> {
        let address = self.common.address::<u32>(bar, offset)?;
        // SAFETY: The private bus writes aligned typed fields in the UC page.
        unsafe { address.write_volatile(value.to_le()) };
        Ok(())
    }
}
