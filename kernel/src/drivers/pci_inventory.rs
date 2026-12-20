//! Bounded read-only discovery of storage functions on supported q35 boots.

use super::{Bdf, MULTIFUNCTION, NO_VENDOR};

const MAX_BUSES: usize = 32;
const MAX_STORAGE: usize = 64;
const MAX_DEPTH: u8 = 8;
pub(super) const ROOT_HOST: Bdf = Bdf {
    bus: 0,
    device: 0,
    function: 0,
};
pub(super) const Q35_ID: u32 = 0x29c0_8086;
const CLASS_STORAGE: u8 = 1;
const CLASS_PCI_BRIDGE: u16 = 0x0604;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Identity {
    address: Bdf,
    vendor: u16,
    device: u16,
    subclass: u8,
    interface: u8,
    revision: u8,
    command: u16,
}

#[derive(Clone, Copy, Debug)]
struct Bus {
    number: u8,
    last: u8,
    parent: Option<u8>,
    depth: u8,
}

impl Bus {
    const ROOT: Self = Self {
        number: 0,
        last: u8::MAX,
        parent: None,
        depth: 0,
    };
}

#[derive(Debug, Eq, PartialEq)]
enum Error {
    UnsupportedHost,
    IdentityChanged,
    BridgeRoute,
    OverlappingRoutes,
    Depth,
    BusCapacity,
    StorageCapacity,
}

#[derive(Debug)]
pub(crate) struct Inventory {
    buses: usize,
    storage: [Option<Identity>; MAX_STORAGE],
    count: usize,
}

impl Inventory {
    /// A boot-observed storage function never becomes a fresh late device
    /// merely because a later read of its route finds it absent.
    #[cfg(any(test, feature = "storage-service"))]
    pub(super) fn observed_storage_on_route(&self, first: u8, last: u8) -> bool {
        self.storage[..self.count]
            .iter()
            .flatten()
            .any(|identity| (first..=last).contains(&identity.address.bus))
    }
}

struct Scan {
    buses: [Bus; MAX_BUSES],
    inventory: Inventory,
}

impl Scan {
    fn discover(mut read: impl FnMut(Bdf, u8) -> u32) -> Result<Inventory, Error> {
        if read(ROOT_HOST, 0) != Q35_ID || read(ROOT_HOST, 8) >> 16 != 0x0600 {
            return Err(Error::UnsupportedHost);
        }
        let mut scan = Self {
            buses: [Bus::ROOT; MAX_BUSES],
            inventory: Inventory {
                buses: 1,
                storage: [None; MAX_STORAGE],
                count: 0,
            },
        };
        let mut next = 0;
        while next < scan.inventory.buses {
            let bus = scan.buses[next];
            scan.bus(bus, &mut read)?;
            next += 1;
        }
        Ok(scan.inventory)
    }

    fn bus(&mut self, bus: Bus, read: &mut impl FnMut(Bdf, u8) -> u32) -> Result<(), Error> {
        for device in 0..32 {
            let address = Bdf {
                bus: bus.number,
                device,
                function: 0,
            };
            let mut functions = 1;
            for function in 0..8 {
                if function >= functions {
                    break;
                }
                let address = Bdf {
                    function,
                    ..address
                };
                let identity = read(address, 0);
                if identity as u16 == NO_VENDOR {
                    continue;
                }
                let header = (read(address, 0x0c) >> 16) as u8;
                if function == 0 && header & MULTIFUNCTION != 0 {
                    functions = 8;
                }
                let class = read(address, 8);
                match (header & !MULTIFUNCTION, (class >> 24) as u8) {
                    (0, CLASS_STORAGE) => {
                        let command = read(address, 4) as u16;
                        if read(address, 0) != identity {
                            return Err(Error::IdentityChanged);
                        }
                        self.record(address, identity, class, command)?;
                    }
                    (1, _) if (class >> 16) as u16 == CLASS_PCI_BRIDGE => {
                        self.bridge(bus, read(address, 0x18))?;
                    }
                    (_, _) if (class >> 16) as u16 == CLASS_PCI_BRIDGE => {
                        return Err(Error::BridgeRoute);
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn bridge(&mut self, parent: Bus, route: u32) -> Result<(), Error> {
        let [primary, secondary, last, _] = route.to_le_bytes();
        if secondary == 0 && last == 0 {
            return Ok(());
        }
        if primary != parent.number
            || secondary <= primary
            || last < secondary
            || last > parent.last
        {
            return Err(Error::BridgeRoute);
        }
        if parent.depth == MAX_DEPTH {
            return Err(Error::Depth);
        }
        let length = self.inventory.buses;
        // Child spans of a parent must be disjoint. Subordinate limits also
        // confine different branches to their already disjoint ancestry.
        if self.buses[..length].iter().any(|other| {
            other.parent == Some(primary) && secondary <= other.last && other.number <= last
        }) {
            return Err(Error::OverlappingRoutes);
        }
        *self.buses.get_mut(length).ok_or(Error::BusCapacity)? = Bus {
            number: secondary,
            last,
            parent: Some(primary),
            depth: parent.depth + 1,
        };
        self.inventory.buses += 1;
        Ok(())
    }

    fn record(
        &mut self,
        address: Bdf,
        identity: u32,
        class: u32,
        command: u16,
    ) -> Result<(), Error> {
        let index = self.inventory.count;
        *self
            .inventory
            .storage
            .get_mut(index)
            .ok_or(Error::StorageCapacity)? = Some(Identity {
            address,
            vendor: identity as u16,
            device: (identity >> 16) as u16,
            subclass: (class >> 16) as u8,
            interface: (class >> 8) as u8,
            revision: class as u8,
            command,
        });
        self.inventory.count += 1;
        Ok(())
    }
}

#[cfg(not(test))]
mod native {
    use core::arch::x86_64::__cpuid;

    use crate::{arch, boot::mp::Boot};

    use super::{Error, Inventory, Scan};
    use crate::drivers::pci::Mechanism1;

    /// Capture, report and retain an immutable PCI identity inventory on the
    /// verified q35 model.
    ///
    /// # Safety
    /// Call only on the kernel bootstrap path before releasing APs or
    /// enabling/configuring another PCI consumer. The caller retains
    /// configuration-port ownership until selector readback completes.
    pub(crate) unsafe fn report_storage(boot: &Boot) -> Option<Inventory> {
        // SAFETY: The caller supplies exclusive early PCI ownership.
        match unsafe { capture(boot) } {
            Ok(inventory) => {
                for identity in inventory.storage[..inventory.count].iter().flatten() {
                    let address = identity.address;
                    arch::serial::line(format_args!(
                        "BNIX_PCI_STORAGE bdf={:02x}:{:02x}.{} vendor={:04x} device={:04x} class=01 subclass={:02x} interface={:02x} revision={:02x} command={:04x} kernel_owned=0",
                        address.bus,
                        address.device,
                        address.function,
                        identity.vendor,
                        identity.device,
                        identity.subclass,
                        identity.interface,
                        identity.revision,
                        identity.command,
                    ));
                }
                arch::serial::line(format_args!(
                    "BNIX_PCI_INVENTORY outcome=ready buses={} storage={} config_writes=0 selector_restored=1",
                    inventory.buses, inventory.count,
                ));
                Some(inventory)
            }
            Err(failure) => {
                failure.report();
                None
            }
        }
    }

    enum Failure {
        BootOwnership,
        UnsupportedCpu,
        Selector,
        Topology(Error),
    }

    impl Failure {
        fn report(self) {
            let evidence = match self {
                Self::BootOwnership => "outcome=skipped reason=boot-ownership config_writes=0",
                Self::UnsupportedCpu => "outcome=skipped reason=unsupported-cpu config_writes=0",
                Self::Selector => {
                    "outcome=refused reason=selector-restore config_writes=0 selector_restored=0"
                }
                Self::Topology(Error::UnsupportedHost) => {
                    "outcome=skipped reason=unsupported-host config_writes=0 selector_restored=1"
                }
                Self::Topology(error) => {
                    let reason = match error {
                        Error::IdentityChanged => "identity-changed",
                        Error::BridgeRoute => "bridge-route",
                        Error::OverlappingRoutes => "overlapping-routes",
                        Error::Depth => "depth",
                        Error::BusCapacity => "bus-capacity",
                        Error::StorageCapacity => "storage-capacity",
                        Error::UnsupportedHost => unreachable!(),
                    };
                    arch::serial::line(format_args!(
                        "BNIX_PCI_INVENTORY outcome=refused reason={reason} config_writes=0 selector_restored=1",
                    ));
                    return;
                }
            };
            arch::serial::line(format_args!("BNIX_PCI_INVENTORY {evidence}"));
        }
    }

    fn check_platform(boot: &Boot) -> Result<(), Failure> {
        // SAFETY: The kernel already verified that the standard feature leaf exists.
        let cpu = unsafe { __cpuid(1) };
        if !arch::paging::interrupts_disabled() || cpu.ebx >> 24 != boot.cpus()[boot.bsp()] {
            return Err(Failure::BootOwnership);
        }
        if cpu.ecx & (1 << 31) == 0 {
            return Err(Failure::UnsupportedCpu);
        }
        // SAFETY: The preceding feature bit identifies hypervisor CPUID space.
        let hypervisor = unsafe { __cpuid(0x4000_0000) };
        let tcg = [*b"TCGT", *b"CGTC", *b"GTCG"].map(u32::from_le_bytes);
        if hypervisor.eax < 0x4000_0001 || [hypervisor.ebx, hypervisor.ecx, hypervisor.edx] != tcg {
            return Err(Failure::UnsupportedCpu);
        }

        Ok(())
    }

    #[cfg(feature = "storage-service")]
    pub(crate) fn current_tcg_bsp(boot: &Boot) -> bool {
        check_platform(boot).is_ok()
    }

    unsafe fn capture(boot: &Boot) -> Result<Inventory, Failure> {
        check_platform(boot)?;
        // SAFETY: The boot caller serializes sole-BSP port access for this
        // entire transaction, and IF and live identity were checked above.
        let mut config = unsafe { Mechanism1::claim() };
        let inventory = Scan::discover(|address, offset| config.read(address, offset));
        if !config.restore_verified() {
            return Err(Failure::Selector);
        }
        inventory.map_err(Failure::Topology)
    }
}

#[cfg(all(not(test), feature = "storage-service"))]
pub(super) use native::current_tcg_bsp;
#[cfg(not(test))]
pub(crate) use native::report_storage;

#[cfg(test)]
#[path = "pci_inventory/tests.rs"]
mod tests;
