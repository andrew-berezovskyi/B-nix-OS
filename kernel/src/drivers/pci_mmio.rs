//! VM-only VirtIO common configuration access through one checked UC page.

use bnix_memory::{FRAME_BYTES, FrameAllocator};
use bnix_virtio_pci::{
    Bar, Transport,
    bar::{
        assignment::{self, Placement, Temporary},
        size_unassigned_memory,
    },
    block::BarIo,
    common_probe::{self, Evidence},
    registers::Registers,
};
use core::{num::NonZeroU16, ptr};

use crate::{
    arch::serial,
    memory::paging::{Tables, platform_mmio::HardwareMmioAuthority},
};

use super::{SizingConfig, wait_hotplug};

const COMMON_BYTES: u64 = 56;

struct PlatformMmioAuthority<'a, 'lease, 'config> {
    physical_page: u64,
    lease: &'a mut Temporary<'lease, SizingConfig<'config>>,
}

// SAFETY: The private constructor below admits only the complete BAR-backed
// physical page in the independently decoded window of the exclusive QEMU
// fixture. The copied boot memory map and PAT checks are enforced by Tables.
// The token holds the same PCI transaction used for exact decode-off checks.
unsafe impl HardwareMmioAuthority for PlatformMmioAuthority<'_, '_, '_> {
    fn physical_page(&self) -> u64 {
        self.physical_page
    }

    fn check_decode_off(&mut self) -> Result<(), &'static str> {
        self.lease
            .check_decode_off()
            .map_err(|_| "PCI decode still active")
    }
}

/// Verify one real device without enabling a VirtIO queue or bus mastering.
///
/// # Safety
/// The caller must use the isolated, one-BSP QEMU profile with an exclusive
/// root port, no other owner or DMA, and the modern block fixture inserted
/// only after the guest readiness marker.
pub(crate) unsafe fn probe_hotplug_virtio_mmio(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
) {
    // SAFETY: The caller establishes the single-BSP late-insertion contract.
    let (bus, fixture) = unsafe { wait_hotplug(true) };
    let Some(mut fixture) = fixture else {
        serial::line(format_args!("BNIX_VIRTIO_MMIO target=absent bus={bus:02x}"));
        return;
    };
    let windows = fixture.windows.expect("validated PCI bridge windows");
    let mut config = SizingConfig {
        io: &mut fixture.io,
        address: fixture.address,
    };
    let sized = size_unassigned_memory(&mut config, &fixture.snapshot)
        .unwrap_or_else(|error| panic!("PCI MMIO BAR sizing: {error:?}"));
    let initial_frames = frames.available();
    let evidence = assignment::with_temporary(
        &mut config,
        &fixture.snapshot,
        sized,
        windows,
        |lease, placements| inspect(tables, frames, lease, placements, &fixture.snapshot),
    )
    .unwrap_or_else(|error| panic!("PCI MMIO BAR restore: {error:?}"))
    .unwrap_or_else(|error| panic!("VirtIO MMIO common probe: {error}"));
    drop(fixture);
    assert_eq!(
        frames.available(),
        initial_frames,
        "VirtIO MMIO table frames were not restored"
    );
    serial::line(format_args!(
        "BNIX_VIRTIO_MMIO bdf={bus:02x}:00.0 vendor=1af4 device=1042 queues={} size={} version1=1 status=0 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1",
        evidence.queues, evidence.queue_size,
    ));
}

fn inspect(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    lease: &mut Temporary<'_, SizingConfig<'_>>,
    placements: &[Option<Placement>; 6],
    snapshot: &[u8],
) -> Result<Evidence, &'static str> {
    let bars = placements.map(|entry| match entry {
        Some(placement) => Bar::Memory {
            bytes: placement.end - placement.base,
        },
        None => Bar::Absent,
    });
    let transport =
        Transport::discover(snapshot, bars).map_err(|_| "invalid VirtIO capabilities")?;
    let registers = Registers::new(transport).map_err(|_| "invalid VirtIO register offsets")?;
    let common = transport.common;
    let placement = placements[usize::from(common.bar())].ok_or("common BAR not owned")?;
    let range = common.offsets();
    let register_start = placement
        .base
        .checked_add(range.start)
        .ok_or("common start overflow")?;
    let register_end = register_start
        .checked_add(COMMON_BYTES)
        .ok_or("common end overflow")?;
    let page = register_start & !(FRAME_BYTES - 1);
    let page_end = page
        .checked_add(FRAME_BYTES)
        .ok_or("MMIO page end overflow")?;
    if page < placement.base || page_end > placement.end || register_end > page_end {
        return Err("common page exceeds assigned BAR");
    }

    let mut authority = PlatformMmioAuthority {
        physical_page: page,
        lease,
    };
    let mut mapping = tables
        .map_platform_mmio(&mut authority, frames)
        .map_err(|_| "UC MMIO mapping rejected")?;
    let virtual_page = mapping.virtual_page();
    let evidence = mapping.authority_mut().lease.with_decode(|| {
        let mut bus = CommonBus {
            bar: common.bar(),
            virtual_page,
            page_offset: page - placement.base,
            common_start: range.start,
            status_offset: registers.common.device_status.offset(),
            feature_selector: registers.common.device_feature_select.offset(),
        };
        common_probe::inspect(&mut bus, registers.common, NonZeroU16::new(64).unwrap())
    });
    // The mapper queries this same authority for exact MEM/BME-off readback.
    // On failure it quarantines the mapping and the caller halts the VM path.
    mapping
        .revoke()
        .map_err(|_| "MMIO mapping revocation refused")?;
    evidence
        .map_err(|_| "PCI MEM decode transaction failed")?
        .map_err(|_| "VirtIO common read/reset failed")
}

struct CommonBus {
    bar: u8,
    virtual_page: u64,
    page_offset: u64,
    common_start: u64,
    status_offset: u64,
    feature_selector: u64,
}

impl CommonBus {
    fn address<T>(&self, bar: u8, offset: u64) -> Result<*mut T, &'static str> {
        let bytes = size_of::<T>() as u64;
        let offset_end = offset.checked_add(bytes).ok_or("register overflow")?;
        if bar != self.bar
            || offset < self.common_start
            || offset_end > self.common_start + COMMON_BYTES
            || !offset.is_multiple_of(bytes)
        {
            return Err("register outside checked common region");
        }
        let relative = offset
            .checked_sub(self.page_offset)
            .ok_or("register below page")?;
        if relative + bytes > FRAME_BYTES {
            return Err("register exceeds checked MMIO page");
        }
        Ok(ptr::with_exposed_provenance_mut(
            (self.virtual_page + relative) as usize,
        ))
    }
}

impl BarIo for CommonBus {
    type Error = &'static str;

    fn read_u8(&mut self, bar: u8, offset: u64) -> Result<u8, Self::Error> {
        let address = self.address::<u8>(bar, offset)?;
        // SAFETY: A checked UC page remains live inside the scoped PCI
        // memory decode operation. The exact field is an 8-bit register.
        Ok(unsafe { ptr::read_volatile(address) })
    }

    fn read_le16(&mut self, bar: u8, offset: u64) -> Result<u16, Self::Error> {
        let address = self.address::<u16>(bar, offset)?;
        // SAFETY: The live UC mapping and checked alignment support this
        // exact 16-bit little-endian register access.
        Ok(u16::from_le(unsafe { ptr::read_volatile(address) }))
    }

    fn read_le32(&mut self, bar: u8, offset: u64) -> Result<u32, Self::Error> {
        let address = self.address::<u32>(bar, offset)?;
        // SAFETY: The live UC mapping and checked alignment support this
        // exact 32-bit little-endian register access.
        Ok(u32::from_le(unsafe { ptr::read_volatile(address) }))
    }

    fn write_u8(&mut self, bar: u8, offset: u64, value: u8) -> Result<(), Self::Error> {
        if offset != self.status_offset || value != 0 {
            return Err("only status reset is allowed");
        }
        let address = self.address::<u8>(bar, offset)?;
        // SAFETY: This is the device-status reset in the live checked region.
        unsafe { ptr::write_volatile(address, value) };
        Ok(())
    }

    fn write_le16(&mut self, _: u8, _: u64, _: u16) -> Result<(), Self::Error> {
        Err("16-bit writes are outside the common probe")
    }

    fn write_le32(&mut self, bar: u8, offset: u64, value: u32) -> Result<(), Self::Error> {
        if offset != self.feature_selector {
            return Err("only the device feature selector is writable");
        }
        let address = self.address::<u32>(bar, offset)?;
        // SAFETY: This is the feature selector in the live checked region.
        unsafe { ptr::write_volatile(address, value.to_le()) };
        Ok(())
    }
}
