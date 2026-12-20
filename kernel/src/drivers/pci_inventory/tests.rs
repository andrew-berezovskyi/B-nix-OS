use super::*;
use std::collections::BTreeMap;

type Key = (u8, u8, u8, u8);

struct Fabric {
    config: BTreeMap<Key, u32>,
    reads: Vec<Key>,
}

impl Fabric {
    fn q35() -> Self {
        let mut fabric = Self {
            config: BTreeMap::new(),
            reads: Vec::new(),
        };
        fabric.function(ROOT_HOST, Q35_ID, 0x0600_0000, 0);
        fabric
    }

    fn read(&mut self, address: Bdf, offset: u8) -> u32 {
        let key = (address.bus, address.device, address.function, offset);
        assert!(
            matches!(offset, 0 | 4 | 8 | 0x0c | 0x18),
            "unexpected configuration read"
        );
        self.reads.push(key);
        self.config.get(&key).copied().unwrap_or(u32::MAX)
    }

    fn function(&mut self, address: Bdf, identity: u32, class: u32, header: u8) {
        for (offset, value) in [
            (0, identity),
            (4, 0),
            (8, class),
            (0x0c, u32::from(header) << 16),
        ] {
            self.config.insert(
                (address.bus, address.device, address.function, offset),
                value,
            );
        }
    }

    fn bridge(&mut self, bus: u8, dev: u8, primary: u8, secondary: u8, last: u8) {
        self.function(addr(bus, dev, 0), 0x000c_1b36, 0x0604_0000, 1);
        let route = u32::from_le_bytes([primary, secondary, last, 0]);
        self.config.insert((bus, dev, 0, 0x18), route);
    }

    fn run(&mut self) -> Result<Inventory, Error> {
        Scan::discover(|address, offset| self.read(address, offset))
    }
}

fn addr(bus: u8, device: u8, function: u8) -> Bdf {
    Bdf {
        bus,
        device,
        function,
    }
}

#[test]
fn captures_root_multifunction_storage_and_nested_bus_storage() {
    let mut fabric = Fabric::q35();
    fabric.function(addr(0, 31, 0), 0x2918_8086, 0x0601_0001, MULTIFUNCTION);
    fabric.function(addr(0, 31, 2), 0x2922_8086, 0x0106_0102, 0);
    fabric.bridge(0, 6, 0, 1, 4);
    fabric.bridge(1, 5, 1, 3, 4);
    fabric.function(addr(3, 0, 0), 0x1048_1af4, 0x0100_0001, 0);
    fabric.config.insert((0, 31, 2, 4), 0x0010_0007);
    let inventory = fabric.run().unwrap();
    assert_eq!(inventory.buses, 3);
    assert_eq!(inventory.count, 2);
    assert_eq!(
        inventory.storage[..inventory.count],
        [
            Some(Identity {
                address: addr(0, 31, 2),
                vendor: 0x8086,
                device: 0x2922,
                subclass: 0x06,
                interface: 1,
                revision: 2,
                command: 7,
            }),
            Some(Identity {
                address: addr(3, 0, 0),
                vendor: 0x1af4,
                device: 0x1048,
                subclass: 0,
                interface: 0,
                revision: 1,
                command: 0,
            }),
        ]
    );
    assert!(
        fabric
            .reads
            .iter()
            .all(|&(bus, _, _, _)| matches!(bus, 0 | 1 | 3))
    );
    assert!(!fabric.reads.contains(&(3, 0, 1, 0)));
    assert!(!fabric.reads.contains(&(0, 5, 0, 8)));
}

#[test]
fn boot_storage_observation_survives_later_empty_route_reads() {
    let mut fabric = Fabric::q35();
    fabric.bridge(0, 6, 0, 1, 2);
    fabric.function(addr(1, 0, 0), 0x1042_1af4, 0x0100_0001, 0);
    let boot = fabric.run().unwrap();
    assert!(boot.observed_storage_on_route(1, 2));
    assert!(!boot.observed_storage_on_route(0, 0));
    fabric.config.retain(|&(bus, _, _, _), _| bus != 1);
    let later = fabric.run().unwrap();
    assert!(!later.observed_storage_on_route(1, 2));
    assert!(boot.observed_storage_on_route(1, 2));
}

#[test]
fn unknown_root_host_stops_before_exploring_the_bus() {
    let mut fabric = Fabric::q35();
    fabric.function(ROOT_HOST, 0x1237_8086, 0x0600_0000, 0);
    assert_eq!(fabric.run().unwrap_err(), Error::UnsupportedHost);
    assert_eq!(fabric.reads, [(0, 0, 0, 0)]);

    fabric.reads.clear();
    fabric.function(ROOT_HOST, Q35_ID, 0x0100_0000, 0);
    assert_eq!(fabric.run().unwrap_err(), Error::UnsupportedHost);
    assert_eq!(fabric.reads, [(0, 0, 0, 0), (0, 0, 0, 8)]);
}

#[test]
fn ignores_unconfigured_bridges_and_leaves_unknown_nonstorage_layouts_untouched() {
    let mut fabric = Fabric::q35();
    fabric.bridge(0, 6, 0, 0, 0);
    fabric.function(addr(0, 7, 0), 0x0100_0123, 0x0100_0000, 2);
    fabric.function(addr(0, 8, 0), 0x0101_0123, 0x0300_0000, 1);
    assert_eq!(fabric.run().unwrap().count, 0);
    assert!(fabric.reads.iter().all(|&(bus, _, _, _)| bus == 0));
    assert!(!fabric.reads.contains(&(0, 7, 0, 0x18)));
    assert!(!fabric.reads.contains(&(0, 8, 0, 0x18)));
}

#[test]
fn refuses_invalid_bridge_ranges_and_header_before_probing_the_child() {
    let mut fabric = Fabric::q35();
    for (primary, secondary, last) in [(3, 4, 4), (0, 0, 1), (0, 2, 1)] {
        fabric.bridge(0, 6, primary, secondary, last);
        assert_eq!(fabric.run().unwrap_err(), Error::BridgeRoute);
        assert!(fabric.reads.iter().all(|&(bus, _, _, _)| bus == 0));
        fabric.reads.clear();
    }
    fabric.function(addr(0, 6, 0), 0x000c_1b36, 0x0604_0000, 0);
    assert_eq!(fabric.run().unwrap_err(), Error::BridgeRoute);
    assert!(!fabric.reads.contains(&(0, 6, 0, 0x18)));

    for (secondary, last) in [(0, 1), (1, 1), (2, 5)] {
        let mut nested = Fabric::q35();
        nested.bridge(0, 6, 0, 1, 4);
        nested.bridge(1, 6, 1, secondary, last);
        assert_eq!(nested.run().unwrap_err(), Error::BridgeRoute);
        assert!(nested.reads.iter().all(|&(bus, _, _, _)| bus <= 1));
    }
}

#[test]
fn rejects_overlapping_or_duplicate_sibling_routes_before_visiting_either() {
    for (secondary, last) in [(1, 4), (4, 6), (2, 3)] {
        let mut fabric = Fabric::q35();
        fabric.bridge(0, 6, 0, 1, 4);
        fabric.bridge(0, 7, 0, secondary, last);
        assert_eq!(fabric.run().unwrap_err(), Error::OverlappingRoutes);
        assert!(fabric.reads.iter().all(|&(bus, _, _, _)| bus == 0));
    }
}

#[test]
fn enforces_depth_bus_and_storage_capacities_without_returning_partial_results() {
    let mut depth = Fabric::q35();
    for bus in 0..=MAX_DEPTH {
        depth.bridge(bus, 6, bus, bus + 1, MAX_DEPTH + 1);
    }
    assert_eq!(depth.run().unwrap_err(), Error::Depth);
    assert!(depth.reads.iter().all(|&(bus, _, _, _)| bus <= MAX_DEPTH));

    let mut buses = Fabric::q35();
    for device in 1..32 {
        let secondary = device * 2;
        buses.bridge(0, device, 0, secondary, secondary + 1);
    }
    buses.bridge(2, 6, 2, 3, 3);
    assert_eq!(buses.run().unwrap_err(), Error::BusCapacity);
    assert!(
        buses
            .reads
            .iter()
            .all(|&(bus, _, _, _)| matches!(bus, 0 | 2))
    );

    let mut storage = Fabric::q35();
    for device in 1..=9 {
        for function in 0..8 {
            storage.function(
                addr(0, device, function),
                0x1048_1af4,
                0x0100_0000,
                if function == 0 { MULTIFUNCTION } else { 0 },
            );
        }
    }
    assert_eq!(storage.run().unwrap_err(), Error::StorageCapacity);
}

#[test]
fn changing_identity_after_observation_refuses_inventory() {
    let mut fabric = Fabric::q35();
    let endpoint = addr(0, 6, 0);
    fabric.function(endpoint, 0x1048_1af4, 0x0100_0000, 0);
    let mut observed_command = false;
    let result = Scan::discover(|address, offset| {
        if address == endpoint && offset == 4 {
            observed_command = true;
        }
        if address == endpoint && offset == 0 && observed_command {
            return u32::MAX;
        }
        fabric.read(address, offset)
    });
    assert_eq!(result.unwrap_err(), Error::IdentityChanged);
}
