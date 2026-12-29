//! x86 PCI configuration reads and exclusive synthetic storage attachment.

#[path = "pci_inventory.rs"]
mod inventory;
#[cfg(not(test))]
pub(crate) use inventory::report_storage;

#[cfg(any(test, feature = "storage-service"))]
#[path = "pci_registry.rs"]
mod registry;
#[cfg(feature = "storage-service")]
pub(crate) use registry::Registry;

#[cfg(not(test))]
use core::arch::asm;

#[cfg(all(not(test), feature = "vm-test"))]
#[path = "pci_mmio.rs"]
mod mmio;
#[cfg(all(not(test), feature = "vm-test"))]
pub(crate) use mmio::probe_hotplug_virtio_mmio;

#[cfg(all(not(test), any(feature = "vm-test", feature = "storage-service")))]
#[path = "pci_read.rs"]
mod read;
#[cfg(all(not(test), feature = "vm-test"))]
pub(crate) use read::{
    probe_hotplug_virtio_fat32, probe_hotplug_virtio_file_read, probe_hotplug_virtio_flush,
    probe_hotplug_virtio_gpt, probe_hotplug_virtio_inventory, probe_hotplug_virtio_namespace_edit,
    probe_hotplug_virtio_read, probe_hotplug_virtio_replacement, probe_hotplug_virtio_root_commit,
    probe_hotplug_virtio_root_recovery, probe_hotplug_virtio_streaming,
    probe_hotplug_virtio_volume, probe_hotplug_virtio_write, probe_hotplug_virtio_write_at,
};
#[cfg(feature = "storage-service")]
#[path = "pci_storage.rs"]
mod storage;
#[cfg(feature = "storage-service")]
pub(crate) use read::StorageVolume;
#[cfg(feature = "storage-write-service")]
pub(crate) use read::{FixedRangePolicy, StorageWritable};
#[cfg(all(feature = "storage-service", not(feature = "vm-test")))]
pub(crate) use storage::combined_lookup;
#[cfg(feature = "storage-service")]
pub(crate) use storage::run_service;
#[cfg(feature = "storage-write-service")]
pub(crate) use storage::run_write_service;
const ENABLE: u32 = 1 << 31;
const NO_VENDOR: u16 = 0xffff;
const MULTIFUNCTION: u8 = 1 << 7;
#[cfg(any(test, feature = "vm-test"))]
const CAPABILITY_LIST: u32 = 1 << 20;
#[cfg(any(test, feature = "vm-test", feature = "storage-service"))]
const TARGET: Bdf = Bdf {
    bus: 0,
    device: 6,
    function: 0,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Bdf {
    bus: u8,
    device: u8,
    function: u8,
}

impl Bdf {
    fn selector(self, offset: u8) -> Option<u32> {
        if self.device >= 32 || self.function >= 8 || !offset.is_multiple_of(4) {
            return None;
        }
        Some(
            ENABLE
                | (u32::from(self.bus) << 16)
                | (u32::from(self.device) << 11)
                | (u32::from(self.function) << 8)
                | u32::from(offset),
        )
    }
}

#[cfg(any(test, feature = "vm-test"))]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Endpoint {
    vendor: u16,
    device: u16,
    header: u8,
    capabilities: bool,
}

/// Visit every present function reachable directly on the root bus.
#[cfg(any(test, feature = "vm-test"))]
fn scan_root(mut read: impl FnMut(Bdf, u8) -> u32) -> Option<Endpoint> {
    let mut target = None;
    for device in 0..32 {
        let first = Bdf {
            bus: 0,
            device,
            function: 0,
        };
        let identity = read(first, 0);
        if identity as u16 == NO_VENDOR {
            continue;
        }
        let header = (read(first, 0x0c) >> 16) as u8;
        if first == TARGET {
            target = Some(Endpoint {
                vendor: identity as u16,
                device: (identity >> 16) as u16,
                header: header & !MULTIFUNCTION,
                capabilities: read(first, 4) & CAPABILITY_LIST != 0,
            });
        }
        if header & MULTIFUNCTION != 0 {
            for function in 1..8 {
                let address = Bdf { function, ..first };
                let identity = read(address, 0);
                if identity as u16 != NO_VENDOR {
                    // Read each present function's header without relying on
                    // the characteristics of another function in the slot.
                    let _ = read(address, 0x0c);
                }
            }
        }
    }
    target
}

#[cfg(not(test))]
struct Mechanism1 {
    prior_selector: u32,
}

#[cfg(not(test))]
impl Mechanism1 {
    const ADDRESS: u16 = 0xcf8;
    const DATA: u16 = 0xcfc;

    /// Claim the selector/data port pair on the only running CPU.
    ///
    /// # Safety
    /// The sole BSP retains exclusive configuration ownership for the entire
    /// guard lifetime. Every port transaction and the final restore require
    /// IF clear. Timer IRQs may run between transactions only because no
    /// interrupt, exception or other live code accesses PCI configuration.
    unsafe fn claim() -> Self {
        Self::require_masked();
        // SAFETY: The caller ensures exclusive ownership at CPL0 with IF clear.
        let prior_selector = unsafe { Self::in32(Self::ADDRESS) };
        Self { prior_selector }
    }

    fn read(&mut self, address: Bdf, offset: u8) -> u32 {
        Self::require_masked();
        let selector = address
            .selector(offset)
            .expect("valid PCI BDF and dword offset");
        let value: u32;
        // SAFETY: This guard provides exclusive ownership at CPL0. Both
        // fixed ports are selected for one ordered dword read. Only the
        // selector is written; no device configuration register is changed.
        unsafe {
            asm!(
                "out dx, eax",
                "mov dx, {data}",
                "in eax, dx",
                data = const Self::DATA,
                inout("dx") Self::ADDRESS => _,
                inout("eax") selector => value,
                options(nomem, nostack, preserves_flags),
            );
        }
        value
    }

    /// Restore and then verify the entire saved selector while the caller
    /// still holds exclusion from other users of the port pair.
    fn restore_verified(self) -> bool {
        Self::require_masked();
        let expected = self.prior_selector;
        drop(self);
        // SAFETY: This transaction still runs under the claim's BSP/IRQ
        // exclusion. No other code may use CONFIG_ADDRESS before readback.
        let observed = unsafe { Self::in32(Self::ADDRESS) };
        observed == expected
    }

    fn require_masked() {
        assert!(
            crate::arch::paging::interrupts_disabled(),
            "PCI configuration transaction requires masked interrupts"
        );
    }

    unsafe fn in32(port: u16) -> u32 {
        let value;
        // SAFETY: The caller provides an owned PCI port and executes at CPL0.
        unsafe {
            asm!("in eax, dx", in("dx") port, out("eax") value, options(nomem, nostack, preserves_flags))
        };
        value
    }
}

#[cfg(not(test))]
impl Drop for Mechanism1 {
    fn drop(&mut self) {
        Self::require_masked();
        // SAFETY: The guard still owns CONFIG_ADDRESS and runs on the sole BSP
        // at CPL0. Restore the previous selector without writing CONFIG_DATA.
        unsafe {
            asm!(
                "out dx, eax",
                in("dx") Self::ADDRESS,
                in("eax") self.prior_selector,
                options(nomem, nostack, preserves_flags),
            );
        }
    }
}

/// Run only in the one-vCPU PCI VM profile after the common boot checks.
#[cfg(all(not(test), feature = "vm-test"))]
pub(crate) fn probe() {
    let rflags: u64;
    // SAFETY: The probe executes at CPL0 with a valid kernel stack.
    unsafe { asm!("pushfq", "pop {}", out(reg) rflags, options(preserves_flags)) };
    assert_eq!(rflags & (1 << 9), 0, "PCI probe requires masked interrupts");
    // SAFETY: Only the BSP is configured. IF is clear, and no other live
    // driver or exception path uses the selector/data port pair.
    let mut config = unsafe { Mechanism1::claim() };
    let endpoint = scan_root(|address, offset| config.read(address, offset));
    drop(config);
    match endpoint {
        Some(endpoint) => crate::arch::serial::line(format_args!(
            "BNIX_PCI_BOOTSTRAP bdf=00:06.0 vendor={:04x} device={:04x} header={:02x} caps={}",
            endpoint.vendor,
            endpoint.device,
            endpoint.header,
            u8::from(endpoint.capabilities)
        )),
        None => crate::arch::serial::line(format_args!("BNIX_PCI_BOOTSTRAP target=absent")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_mechanism_one_addresses_and_rejects_unaligned_offsets() {
        assert_eq!(TARGET.selector(0x0c), Some(0x8000_300c));
        assert_eq!(
            Bdf {
                bus: 0xab,
                device: 31,
                function: 7
            }
            .selector(0xfc),
            Some(0x80ab_fffc)
        );
        assert_eq!(TARGET.selector(0xff), None);
        assert_eq!(
            Bdf {
                device: 32,
                ..TARGET
            }
            .selector(0),
            None
        );
        assert_eq!(
            Bdf {
                function: 8,
                ..TARGET
            }
            .selector(0),
            None
        );
    }

    #[test]
    fn recognizes_present_target_and_expands_only_multifunction_slots() {
        let mut reads = vec![];
        let result = scan_root(|bdf, offset| {
            reads.push((bdf.device, bdf.function, offset));
            match (bdf.device, bdf.function, offset) {
                (6, 0, 0) => 0x1042_1af4,
                (6, 0, 0x0c) => 0,
                (6, 0, 4) => CAPABILITY_LIST,
                (31, 0, 0) => 0x2918_8086,
                (31, 0, 0x0c) => u32::from(MULTIFUNCTION) << 16,
                (31, 2, 0) => 0x2922_8086,
                (31, 2, 0x0c) => 0,
                _ => u32::MAX,
            }
        });
        assert_eq!(
            result,
            Some(Endpoint {
                vendor: 0x1af4,
                device: 0x1042,
                header: 0,
                capabilities: true
            })
        );
        assert_eq!(reads.len(), 43);
        assert!(
            !reads
                .iter()
                .any(|&(device, function, _)| device == 6 && function != 0)
        );
        assert!(reads.contains(&(31, 2, 0x0c)));
    }

    #[test]
    fn reports_absence_without_reading_nonexistent_headers() {
        let mut count = 0;
        assert_eq!(
            scan_root(|_, offset| {
                assert_eq!(offset, 0);
                count += 1;
                u32::MAX
            }),
            None
        );
        assert_eq!(count, 32);
    }
}

#[cfg(all(not(test), any(feature = "vm-test", feature = "storage-service")))]
struct SizingConfig<'a> {
    io: &'a mut Mechanism1,
    address: Bdf,
}

#[cfg(all(not(test), any(feature = "vm-test", feature = "storage-service")))]
impl bnix_virtio_pci::bar::SizingIo for SizingConfig<'_> {
    fn command(&mut self) -> u16 {
        self.io.read(self.address, 4) as u16
    }

    fn write_command(&mut self, value: u16) {
        Mechanism1::require_masked();
        let selector = self.address.selector(4).expect("fixture command selector");
        // SAFETY: The fixture guard exclusively owns the fixed PCI ports at
        // CPL0. This is a 16-bit write to Command, leaving W1C Status intact.
        unsafe {
            asm!(
                "out dx, eax",
                "mov dx, {data}",
                "mov ax, {value:x}",
                "out dx, ax",
                data = const Mechanism1::DATA,
                value = in(reg) value,
                inout("dx") Mechanism1::ADDRESS => _,
                inout("eax") selector => _,
                options(nomem, nostack, preserves_flags),
            );
        }
    }

    fn bar_word(&mut self, slot: u8) -> u32 {
        assert!(slot < 6);
        self.io.read(self.address, 0x10 + 4 * slot)
    }

    fn write_bar_word(&mut self, slot: u8, value: u32) {
        Mechanism1::require_masked();
        assert!(slot < 6);
        let selector = self
            .address
            .selector(0x10 + 4 * slot)
            .expect("fixture BAR selector");
        // SAFETY: Only the exact fixture's six BAR dwords are targeted. The
        // guard still owns the ports. The sizing transaction established
        // disabled address decoding and no bus mastering before this write.
        unsafe {
            asm!(
                "out dx, eax",
                "mov dx, {data}",
                "mov eax, {value:e}",
                "out dx, eax",
                data = const Mechanism1::DATA,
                value = in(reg) value,
                inout("dx") Mechanism1::ADDRESS => _,
                inout("eax") selector => _,
                options(nomem, nostack, preserves_flags),
            );
        }
    }
}

/// Verify sizing on a modern VirtIO block fixture inserted after firmware.
///
/// # Safety
/// Run only on the dedicated single-BSP q35 VM after the common boot checks,
/// with IRQs masked and an exclusive, empty root port at 00:06.0. The host
/// inserts the unclaimed fixture only after the readiness marker.
#[cfg(all(not(test), feature = "vm-test"))]
pub(crate) unsafe fn probe_hotplug_bar_sizing() {
    // SAFETY: The caller establishes the dedicated hotplug fixture contract.
    unsafe { probe_hotplug_bar(false) };
}

/// Verify and restore temporary BAR assignment on the same isolated fixture.
///
/// # Safety
/// The caller supplies the dedicated one-vCPU late-insertion profile and
/// confirms that its firmware-assigned bridge windows belong solely to this
/// empty port and injected endpoint. This probe is not a hardware allocator.
#[cfg(all(not(test), feature = "vm-test"))]
pub(crate) unsafe fn probe_hotplug_bar_assignment() {
    // SAFETY: The caller establishes the dedicated hotplug fixture contract
    // and ownership of this port's two forwarding windows.
    unsafe { probe_hotplug_bar(true) };
}

#[cfg(all(not(test), feature = "vm-test"))]
unsafe fn probe_hotplug_bar(assign: bool) {
    use crate::arch::serial;
    use bnix_virtio_pci::bar::{Width, assignment, size_unassigned_memory};

    // SAFETY: The caller owns the isolated late-insertion fixture.
    let (bus, fixture) = unsafe { wait_hotplug(assign) };
    let Some(mut fixture) = fixture else {
        if assign {
            serial::line(format_args!(
                "BNIX_PCI_HOTPLUG_ASSIGNED target=absent bus={bus:02x}"
            ));
        } else {
            serial::line(format_args!(
                "BNIX_PCI_HOTPLUG_SIZED target=absent bus={bus:02x}"
            ));
        }
        return;
    };
    let mut config = SizingConfig {
        io: &mut fixture.io,
        address: fixture.address,
    };
    let sized = size_unassigned_memory(&mut config, &fixture.snapshot)
        .unwrap_or_else(|error| panic!("PCI hotplug BAR sizing: {error:?}"));
    if let Some(windows) = fixture.windows {
        let placements =
            assignment::verify_temporary(&mut config, &fixture.snapshot, sized, windows);
        drop(fixture);
        print_hotplug_assignment(bus, placements);
        return;
    }
    drop(fixture);
    let mut memory32 = 0;
    let mut memory64 = 0;
    for (slot, extent) in sized.iter().enumerate() {
        let Some(extent) = extent else { continue };
        let width = match extent.width {
            Width::Bits32 => {
                memory32 += 1;
                32
            }
            Width::Bits64 => {
                memory64 += 1;
                64
            }
        };
        serial::line(format_args!(
            "BNIX_PCI_HOTPLUG_BAR slot={slot} width={width} bytes={}",
            extent.bytes
        ));
    }
    assert!(
        memory32 > 0 && memory64 > 0,
        "expected both memory BAR widths"
    );
    serial::line(format_args!(
        "BNIX_PCI_HOTPLUG_SIZED bdf={bus:02x}:00.0 memory32={memory32} memory64={memory64} restored=1 unassigned=1"
    ));
}

#[cfg(all(not(test), any(feature = "vm-test", feature = "storage-service")))]
struct HotplugFixture {
    io: Mechanism1,
    address: Bdf,
    snapshot: [u8; 256],
    windows: Option<bnix_virtio_pci::bridge::MemoryWindows>,
}

/// # Safety
/// Same exclusive one-BSP late-QMP fixture contract as the public probes.
#[cfg(all(not(test), feature = "vm-test"))]
unsafe fn wait_hotplug(assign: bool) -> (u8, Option<HotplugFixture>) {
    use crate::arch::{paging::interrupts_disabled, serial, timer::PreemptionTimer};
    use bnix_virtio_pci::bridge;
    const ROOT_PORT: u32 = 0x000c_1b36;
    const MODERN_BLOCK: u32 = 0x1042_1af4;
    const WAIT_TICKS: u64 = 1_000;

    assert!(
        interrupts_disabled(),
        "PCI hotplug probe requires masked interrupts"
    );
    // SAFETY: The caller owns the PCI ports on the only running CPU and IF
    // remains masked until this guard is dropped.
    let mut io = unsafe { Mechanism1::claim() };
    assert_eq!(
        io.read(TARGET, 0),
        ROOT_PORT,
        "unexpected PCI hotplug root port"
    );
    assert_eq!(io.read(TARGET, 8) >> 16, 0x0604, "invalid PCI bridge class");
    assert_eq!(
        (io.read(TARGET, 0x0c) >> 16) & 0x7f,
        1,
        "invalid PCI bridge header"
    );
    let [primary, bus, subordinate, _] = io.read(TARGET, 0x18).to_le_bytes();
    assert!(
        primary == 0 && bus != 0 && bus <= subordinate,
        "invalid PCI bridge buses"
    );
    let address = Bdf {
        bus,
        device: 0,
        function: 0,
    };
    assert_eq!(
        io.read(address, 0) as u16,
        NO_VENDOR,
        "fixture was already present at READY"
    );
    let windows = assign.then(|| {
        let mut snapshot = [0; 0x30];
        for (index, dword) in snapshot.chunks_exact_mut(4).enumerate() {
            dword.copy_from_slice(&io.read(TARGET, (index * 4) as u8).to_le_bytes());
        }
        bridge::decode(&snapshot).expect("valid root-port memory windows")
    });
    drop(io);

    if let Some(windows) = windows {
        for (kind, window) in [
            ("memory", windows.non_prefetchable),
            ("prefetch", windows.prefetchable),
        ] {
            if let Some(window) = window {
                let range = window.range();
                serial::line(format_args!(
                    "BNIX_PCI_HOTPLUG_WINDOW kind={kind} base={:016x} end={:016x}",
                    range.start, range.end
                ));
            }
        }
    }
    let timer = PreemptionTimer::unmask();
    let start = timer.ticks();
    serial::line(format_args!(
        "BNIX_PCI_HOTPLUG_READY bridge=00:06.0 bus={bus:02x} target={bus:02x}:00.0"
    ));
    loop {
        // SAFETY: The only running CPU claims the configuration ports with
        // IF masked. The previous guard was dropped before waiting for IRQ0.
        let mut io = unsafe { Mechanism1::claim() };
        let identity = io.read(address, 0);
        if identity as u16 != NO_VENDOR {
            assert_eq!(identity, MODERN_BLOCK, "unexpected PCI hotplug endpoint");
            let mut snapshot = [0; 256];
            for (index, dword) in snapshot.chunks_exact_mut(4).enumerate() {
                dword.copy_from_slice(&io.read(address, (index * 4) as u8).to_le_bytes());
            }
            assert_ne!(
                snapshot[6] & 0x10,
                0,
                "PCI hotplug endpoint requires capability list"
            );
            drop(timer);
            return (
                bus,
                Some(HotplugFixture {
                    io,
                    address,
                    snapshot,
                    windows,
                }),
            );
        }
        drop(io);
        if timer.ticks().wrapping_sub(start) >= WAIT_TICKS {
            break;
        }
        timer.idle_until_tick();
    }
    drop(timer);
    (bus, None)
}

#[cfg(all(not(test), feature = "vm-test"))]
fn print_hotplug_assignment(
    bus: u8,
    placements: Result<
        [Option<bnix_virtio_pci::bar::assignment::Placement>; 6],
        bnix_virtio_pci::bar::assignment::Error,
    >,
) {
    use crate::arch::serial;
    use bnix_virtio_pci::bar::{Width, assignment};

    if matches!(placements, Err(assignment::Error::WindowUnavailable { .. })) {
        serial::line(format_args!(
            "BNIX_PCI_HOTPLUG_ASSIGNED bdf={bus:02x}:00.0 rejected=window restored=1 decode=0"
        ));
        return;
    }
    let placements =
        placements.unwrap_or_else(|error| panic!("PCI hotplug BAR assignment: {error:?}"));
    let mut bars = 0;
    for (slot, placement) in placements.iter().enumerate() {
        let Some(placement) = placement else { continue };
        let width = match placement.width {
            Width::Bits32 => 32,
            Width::Bits64 => 64,
        };
        bars += 1;
        serial::line(format_args!(
            "BNIX_PCI_HOTPLUG_ASSIGN slot={slot} width={width} base={:016x} end={:016x}",
            placement.base, placement.end
        ));
    }
    serial::line(format_args!(
        "BNIX_PCI_HOTPLUG_ASSIGNED bdf={bus:02x}:00.0 bars={bars} restored=1 decode=0"
    ));
}
