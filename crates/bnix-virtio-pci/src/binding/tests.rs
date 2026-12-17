use super::*;

const BRIDGE: Address = Address::new(0, 6, 0).unwrap();
const ENDPOINT: Address = Address::new(1, 0, 0).unwrap();
const SIBLING: Address = Address::new(1, 0, 1).unwrap();
const SELECTED: Selection = Selection {
    bridge: BRIDGE,
    endpoint: ENDPOINT,
};
const LOW: u64 = 0x8000_0000;
const HIGH: u64 = 0x1_2000_0000;

struct Fixture {
    host: [u8; CONFIG_BYTES],
    bridge: [u8; CONFIG_BYTES],
    endpoint: [u8; CONFIG_BYTES],
    resources: Resources,
}

fn memory(base: u64, bytes: u64) -> Resource {
    Resource::Memory {
        pci_base: base,
        cpu_base: base,
        bytes,
    }
}

fn put16(config: &mut [u8], offset: usize, value: u16) {
    config[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn put32(config: &mut [u8], offset: usize, value: u32) {
    config[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn capability(config: &mut [u8], address: usize, kind: u8, next: u8, start: u32, bytes: u32) {
    let length = if kind == 2 { 20 } else { 16 };
    config[address..address + 5].copy_from_slice(&[9, next, length, kind, 4]);
    put32(config, address + 8, start);
    put32(config, address + 12, bytes);
    if kind == 2 {
        put32(config, address + 16, 4);
    }
}

impl Fixture {
    fn new() -> Self {
        let mut host = [0; CONFIG_BYTES];
        put32(&mut host, 0, Q35_HOST);
        host[11] = 6;

        let mut bridge = [0; CONFIG_BYTES];
        put32(&mut bridge, 0, 0x000c_1b36);
        bridge[4] = 2;
        bridge[10..12].copy_from_slice(&[4, 6]);
        bridge[14] = 1;
        bridge[0x18..0x1b].copy_from_slice(&[0, 1, 1]);
        put16(&mut bridge, 0x20, 0x8000);
        put16(&mut bridge, 0x22, 0x80f0);
        put16(&mut bridge, 0x24, 0x2001);
        put16(&mut bridge, 0x26, 0x2001);
        put32(&mut bridge, 0x28, 1);
        put32(&mut bridge, 0x2c, 1);

        let mut endpoint = [0; CONFIG_BYTES];
        put32(&mut endpoint, 0, MODERN_BLOCK);
        endpoint[6] = 0x10;
        endpoint[11] = 1;
        endpoint[0x34] = 0x40;
        put32(&mut endpoint, 0x10, LOW as u32);
        put32(&mut endpoint, 0x20, HIGH as u32 | 12);
        put32(&mut endpoint, 0x24, (HIGH >> 32) as u32);
        capability(&mut endpoint, 0x40, 1, 0x50, 0, 56);
        capability(&mut endpoint, 0x50, 2, 0x64, 0x1000, 16);
        capability(&mut endpoint, 0x64, 3, 0x74, 0x3000, 1);
        capability(&mut endpoint, 0x74, 4, 0, 0x2000, 64);

        let mut bars = [Resource::Unused; BAR_COUNT];
        bars[0] = memory(LOW, PAGE);
        bars[4] = memory(HIGH, 4 * PAGE);
        bars[5] = Resource::Continuation { low_slot: 4 };
        Self {
            host,
            bridge,
            endpoint,
            resources: Resources {
                endpoint: ENDPOINT,
                physical_bits: 48,
                bars,
            },
        }
    }

    fn validate(
        &self,
        selection: Option<Selection>,
        host: Host<'_>,
        functions: &[Address],
        bridge: &[u8],
        endpoint: &[u8],
    ) -> Result<Candidate, Error> {
        validate(
            selection,
            host,
            Downstream {
                bridge: Function {
                    address: BRIDGE,
                    config: bridge,
                },
                functions,
            },
            Function {
                address: ENDPOINT,
                config: endpoint,
            },
            &self.resources,
        )
    }

    fn run(&self) -> Result<Candidate, Error> {
        self.validate(
            Some(SELECTED),
            Host::Q35Tcg {
                segment: 0,
                config: &self.host,
            },
            &[ENDPOINT],
            &self.bridge,
            &self.endpoint,
        )
    }
}

#[test]
fn validates_disjoint_full_pages_in_a_verified_64_bit_forwarding_window() {
    let fixture = Fixture::new();
    let candidate = fixture.run().unwrap();
    assert_eq!(candidate.pages(), [HIGH, HIGH + 2 * PAGE, HIGH + PAGE]);
    assert_eq!(candidate.transport().common.bar(), 4);
    assert_eq!(candidate.transport().device.unwrap().bar(), 4);
    assert_eq!(candidate.transport().notify.offset(2), Ok(PAGE + 8));
}

#[test]
fn requires_explicit_selection_and_fresh_complete_direct_downstream_snapshot() {
    let fixture = Fixture::new();
    let host = || Host::Q35Tcg {
        segment: 0,
        config: &fixture.host,
    };
    let check = |selection, functions| {
        fixture.validate(
            selection,
            host(),
            functions,
            &fixture.bridge,
            &fixture.endpoint,
        )
    };
    assert_eq!(check(None, &[ENDPOINT]), Err(Error::SelectionMissing));
    let changed = Selection {
        endpoint: SIBLING,
        ..SELECTED
    };
    assert_eq!(
        check(Some(changed), &[ENDPOINT]),
        Err(Error::SelectionChanged)
    );
    assert_eq!(
        check(Some(SELECTED), &[]),
        Err(Error::DownstreamNotExclusive)
    );
    assert_eq!(
        check(Some(SELECTED), &[ENDPOINT, SIBLING]),
        Err(Error::DownstreamNotExclusive)
    );
    assert_eq!(
        check(Some(SELECTED), &[ENDPOINT, ENDPOINT]),
        Err(Error::DownstreamNotExclusive)
    );
    assert!(check(Some(SELECTED), &[ENDPOINT]).is_ok());

    let mut changed_resources = Fixture::new();
    changed_resources.resources.endpoint = SIBLING;
    assert_eq!(changed_resources.run(), Err(Error::SelectionChanged));
}

#[test]
fn rejects_unknown_host_modes_translations_and_cpu_address_overflow() {
    let mut fixture = Fixture::new();
    for host in [
        Host::Unsupported,
        Host::Q35Tcg {
            segment: 1,
            config: &fixture.host,
        },
        Host::Q35Tcg {
            segment: 0,
            config: &fixture.host[..11],
        },
    ] {
        assert_eq!(
            fixture.validate(
                Some(SELECTED),
                host,
                &[ENDPOINT],
                &fixture.bridge,
                &fixture.endpoint
            ),
            Err(Error::Host)
        );
    }
    let vendor = fixture.host[0];
    fixture.host[0] ^= 1;
    assert_eq!(fixture.run(), Err(Error::Host));
    fixture.host[0] = vendor;

    fixture.resources.bars[4] = Resource::Memory {
        pci_base: HIGH,
        cpu_base: HIGH + 4 * PAGE,
        bytes: 4 * PAGE,
    };
    assert_eq!(fixture.run(), Err(Error::Translation(4)));
    fixture.resources.bars[4] = memory(HIGH, 4 * PAGE);
    fixture.resources.physical_bits = 32;
    assert_eq!(fixture.run(), Err(Error::OutsidePhysicalWidth(4)));
    fixture.resources.physical_bits = 64;
    assert_eq!(fixture.run(), Err(Error::PhysicalWidth));
}

#[test]
fn refuses_live_endpoint_decoding_bus_mastering_or_expansion_rom() {
    let mut fixture = Fixture::new();
    for bit in [1, 2, 4, 7] {
        fixture.endpoint[4] = bit;
        assert_eq!(fixture.run(), Err(Error::ActiveCommand(bit)));
    }
    fixture.endpoint[4] = 0;
    fixture.endpoint[0x30] = 1;
    assert_eq!(fixture.run(), Err(Error::ExpansionRomEnabled));
    fixture.endpoint[0x30] = 0;
    put32(&mut fixture.endpoint, 0, 0x1048_1af4);
    assert_eq!(fixture.run(), Err(Error::Endpoint));
}

#[test]
fn requires_enabled_single_bridge_routing_with_disjoint_forwarding_windows() {
    let mut fixture = Fixture::new();
    put32(&mut fixture.bridge, 0, 0x0001_1b36);
    assert_eq!(fixture.run(), Err(Error::BridgeIdentity));
    put32(&mut fixture.bridge, 0, QEMU_ROOT_PORT);
    fixture.bridge[0x1a] = 2;
    assert_eq!(fixture.run(), Err(Error::BridgeRoute));
    fixture.bridge[0x1a] = 1;
    fixture.bridge[4] = 0;
    assert_eq!(fixture.run(), Err(Error::ForwardingDisabled));
    fixture.bridge[4] = 2;
    put16(&mut fixture.bridge, 0x24, 0x8000);
    put16(&mut fixture.bridge, 0x26, 0x80f0);
    assert_eq!(fixture.run(), Err(Error::BridgeOverlap));
    put16(&mut fixture.bridge, 0x24, 0x80f0);
    put16(&mut fixture.bridge, 0x26, 0x8000);
    assert_eq!(fixture.run(), Err(Error::WindowMissing(4)));
}

#[test]
fn requires_exact_evidence_for_all_bar_slots_and_rejects_overlap_or_window_escape() {
    let mut fixture = Fixture::new();
    fixture.resources.bars[1] = Resource::Unknown;
    assert_eq!(fixture.run(), Err(Error::UnprovenBar(1)));
    fixture.resources.bars[1] = Resource::Unused;
    put32(&mut fixture.endpoint, 0x14, 0x1001);
    assert_eq!(fixture.run(), Err(Error::IoBar(1)));
    put32(&mut fixture.endpoint, 0x14, 1);
    assert_eq!(fixture.run(), Err(Error::ResourceMismatch(1)));
    put32(&mut fixture.endpoint, 0x14, 0);
    fixture.resources.bars[5] = Resource::Continuation { low_slot: 3 };
    assert_eq!(fixture.run(), Err(Error::ResourceMismatch(5)));
    fixture.resources.bars[5] = Resource::Continuation { low_slot: 4 };
    fixture.resources.bars[0] = memory(LOW + PAGE, PAGE);
    assert_eq!(fixture.run(), Err(Error::ResourceMismatch(0)));
    fixture.resources.bars[0] = memory(LOW, 3 * PAGE);
    assert_eq!(fixture.run(), Err(Error::Extent(0, bar::Error::Extent)));

    fixture.resources.bars[0] = memory(LOW, PAGE);
    put32(&mut fixture.endpoint, 0x14, LOW as u32);
    fixture.resources.bars[1] = memory(LOW, PAGE);
    assert_eq!(fixture.run(), Err(Error::BarOverlap));

    put32(&mut fixture.endpoint, 0x14, (LOW + 0x0100_0000) as u32);
    fixture.resources.bars[1] = memory(LOW + 0x0100_0000, PAGE);
    assert_eq!(
        fixture.run(),
        Err(Error::Extent(1, bar::Error::OutsideWindow))
    );
}

#[test]
fn refuses_truncated_snapshots_truncated_block_registers_and_aliased_mmio_pages() {
    let mut fixture = Fixture::new();
    assert_eq!(
        fixture.validate(
            Some(SELECTED),
            Host::Q35Tcg {
                segment: 0,
                config: &fixture.host
            },
            &[ENDPOINT],
            &fixture.bridge[..0x2f],
            &fixture.endpoint
        ),
        Err(Error::Header)
    );
    assert_eq!(
        fixture.validate(
            Some(SELECTED),
            Host::Q35Tcg {
                segment: 0,
                config: &fixture.host
            },
            &[ENDPOINT],
            &fixture.bridge,
            &fixture.endpoint[..0xff]
        ),
        Err(Error::Header)
    );
    put32(&mut fixture.endpoint, 0x74 + 12, 4);
    assert!(matches!(fixture.run(), Err(Error::Registers(_))));
    put32(&mut fixture.endpoint, 0x74 + 12, 64);

    put32(&mut fixture.endpoint, 0x50 + 8, 0x100);
    assert_eq!(fixture.run(), Err(Error::PageAlias));
    put32(&mut fixture.endpoint, 0x50 + 8, 0x1100);
    put32(&mut fixture.endpoint, 0x40 + 8, 0xfe0);
    assert_eq!(fixture.run(), Err(Error::Page(PageKind::Common)));

    fixture.endpoint[0x44] = 0;
    put32(&mut fixture.endpoint, 0x40 + 8, 0);
    put32(&mut fixture.endpoint, 0x10, LOW as u32 + 0x100);
    fixture.resources.bars[0] = memory(LOW + 0x100, 0x100);
    assert_eq!(fixture.run(), Err(Error::Page(PageKind::Common)));
}
