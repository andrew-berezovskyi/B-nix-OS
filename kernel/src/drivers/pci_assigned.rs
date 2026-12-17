//! VM-only reversible measurement of already assigned VirtIO BARs.

use crate::arch::{paging::interrupts_disabled, serial};
use bnix_virtio_pci::{
    bar::{
        MemoryExtent, SizingIo, Width,
        assignment::{self, Placement},
        size_unassigned_memory,
    },
    bridge::{self, MemoryWindows},
};

use super::{Bdf, HotplugFixture, Mechanism1, NO_VENDOR, SizingConfig, TARGET, wait_hotplug};

const ROOT_PORT: u32 = 0x000c_1b36;
const MODERN_BLOCK: u32 = 0x1042_1af4;

/// Check assigned BAR ownership on one explicitly dedicated q35 fixture.
///
/// # Safety
/// The caller supplies the one-BSP VM, its exclusive direct root port and
/// an isolated synthetic read-only endpoint. The cold profile only reads
/// config. The host must leave topology fixed throughout the checked scope.
pub(crate) unsafe fn probe_assigned_bars(phase: &str) {
    assert!(
        interrupts_disabled(),
        "assigned BAR probe needs masked interrupts"
    );
    match phase {
        // SAFETY: Only the dedicated scope may wait for this late attachment.
        "temporary" => unsafe { measure_temporary() },
        // SAFETY: The dedicated cold profile owns only configuration reads.
        "cold" => unsafe { refuse_cold() },
        _ => panic!("unknown assigned BAR fixture phase"),
    }
}

unsafe fn measure_temporary() {
    // SAFETY: The caller supplies the exclusive late-added decoder-off device.
    let (bus, fixture) = unsafe { wait_hotplug(true) };
    let Some(mut fixture) = fixture else {
        serial::line(format_args!(
            "BNIX_PCI_ASSIGNED_SIZE target=absent bus={bus:02x} phase=temporary"
        ));
        return;
    };
    let measurement = measure_fixture(&mut fixture);
    assert!(
        fixture.io.restore_verified(),
        "PCI selector restore readback"
    );
    let measured = measurement.expect("assigned BAR fixture");
    let (memory32, memory64, bytes32, bytes64) = measured;
    assert_eq!(
        measured,
        (1, 1, 4096, 16384),
        "unexpected synthetic BAR layout"
    );
    serial::line(format_args!(
        "BNIX_PCI_ASSIGNED_SIZE bdf={bus:02x}:00.0 phase=temporary outcome=measured memory32={memory32} memory64={memory64} bytes32={bytes32} bytes64={bytes64} measured_restored=1 config_restored=1 command_writes=0 selector_restored=1"
    ));
}

type Measurement = (u8, u8, u64, u64);

fn measure_fixture(fixture: &mut HotplugFixture) -> Result<Measurement, &'static str> {
    let (address, bridge_snapshot) = direct_target(&mut fixture.io)?;
    if address != fixture.address || read_endpoint(&mut fixture.io, address)? != fixture.snapshot {
        return Err("assigned BAR endpoint moved");
    }
    verify_only_endpoint(&mut fixture.io, address, true)?;
    let windows =
        bridge::decode(&bridge_snapshot).map_err(|_| "assigned fixture bridge refused")?;
    if Some(windows) != fixture.windows {
        return Err("assigned BAR bridge changed at READY");
    }
    let measured = {
        let mut config = CountedSizing {
            config: SizingConfig {
                io: &mut fixture.io,
                address,
            },
            command_writes: 0,
        };
        let result = (|| {
            let sizes =
                size_unassigned_memory(&mut config, &fixture.snapshot).map_err(|error| {
                    serial::line(format_args!("Fresh fixture BAR sizing: {error:?}"));
                    "inactive fixture BAR sizing failed"
                })?;
            assignment::with_temporary(
                &mut config,
                &fixture.snapshot,
                sizes,
                windows,
                |lease, placements| {
                    let assigned = assigned_header(fixture.snapshot, placements);
                    let extents = lease.measure_assigned(&assigned).map_err(|error| {
                        serial::line(format_args!("Assigned fixture BAR sizing: {error:?}"));
                        "inactive assigned BAR sizing failed"
                    })?;
                    verify_extents(&extents, placements, windows)
                },
            )
            .map_err(|error| {
                serial::line(format_args!("Assigned fixture rollback: {error:?}"));
                "initial assigned configuration restoration unverified"
            })?
        })();
        if config.command_writes != 0 {
            return Err("assigned fixture unexpectedly wrote Command");
        }
        result
    };

    if read_endpoint(&mut fixture.io, address)? != fixture.snapshot
        || direct_target(&mut fixture.io)?.1 != bridge_snapshot
    {
        return Err("assigned BAR restoration differs from saved config");
    }
    verify_only_endpoint(&mut fixture.io, address, true)?;
    measured
}

unsafe fn refuse_cold() {
    // SAFETY: The caller owns the BSP selector pair with IF masked.
    let mut io = unsafe { Mechanism1::claim() };
    let outcome = cold_outcome(&mut io);
    assert!(io.restore_verified(), "PCI selector restore readback");
    let (bus, command) = outcome.expect("cold assigned BAR fixture");
    let Some(command) = command else {
        serial::line(format_args!(
            "BNIX_PCI_ASSIGNED_SIZE target=absent bus={bus:02x} phase=cold",
        ));
        return;
    };
    // Cold firmware may have driven this device. Clearing Command would
    // not establish quiescence or retire DMA left by a firmware driver.
    let reason = if command & 4 != 0 {
        "bus-master-enabled"
    } else if command & 3 != 0 {
        "decode-enabled"
    } else {
        "quiescence-unproven"
    };
    serial::line(format_args!(
        "BNIX_PCI_ASSIGNED_SIZE bdf={bus:02x}:00.0 phase=cold outcome=refused reason={reason} command={command:04x} config_restored=1 command_writes=0 bar_writes=0 selector_restored=1",
    ));
}

fn cold_outcome(io: &mut Mechanism1) -> Result<(u8, Option<u16>), &'static str> {
    let (address, bridge) = direct_target(io)?;
    let present = io.read(address, 0) as u16 != NO_VENDOR;
    verify_only_endpoint(io, address, present)?;
    if !present {
        return Ok((address.bus, None));
    }
    let snapshot = read_endpoint(io, address)?;
    if read_endpoint(io, address)? != snapshot || direct_target(io)?.1 != bridge {
        return Err("cold assigned BAR config changed under observation");
    }
    verify_only_endpoint(io, address, true)?;
    let command = u16::from_le_bytes(snapshot[4..6].try_into().unwrap());
    Ok((address.bus, Some(command)))
}

fn direct_target(io: &mut Mechanism1) -> Result<(Bdf, [u8; 0x30]), &'static str> {
    let mut header = [0; 0x30];
    for (slot, word) in header.chunks_exact_mut(4).enumerate() {
        word.copy_from_slice(&io.read(TARGET, (slot * 4) as u8).to_le_bytes());
    }
    if u32::from_le_bytes(header[..4].try_into().unwrap()) != ROOT_PORT
        || header[10..12] != [4, 6]
        || header[14] & 0x7f != 1
    {
        return Err("assigned BAR bridge identity or layout");
    }
    let [primary, secondary, subordinate] = header[0x18..0x1b].try_into().unwrap();
    if primary != 0 || secondary == 0 || secondary != subordinate {
        return Err("assigned BAR bus not exclusive");
    }
    Ok((
        Bdf {
            bus: secondary,
            device: 0,
            function: 0,
        },
        header,
    ))
}

fn verify_only_endpoint(
    io: &mut Mechanism1,
    target: Bdf,
    present: bool,
) -> Result<(), &'static str> {
    for device in 0..32 {
        for function in 0..8 {
            let address = Bdf {
                device,
                function,
                ..target
            };
            let id = io.read(address, 0);
            if address == target && present {
                if id != MODERN_BLOCK {
                    return Err("assigned BAR wrong fixture identity");
                }
            } else if id as u16 != NO_VENDOR {
                return Err("unexpected downstream function is present");
            }
        }
    }
    Ok(())
}

fn read_endpoint(io: &mut Mechanism1, address: Bdf) -> Result<[u8; 256], &'static str> {
    let mut config = [0; 256];
    for (slot, word) in config.chunks_exact_mut(4).enumerate() {
        word.copy_from_slice(&io.read(address, (slot * 4) as u8).to_le_bytes());
    }
    if u32::from_le_bytes(config[..4].try_into().unwrap()) != MODERN_BLOCK
        || config[10..12] != [0, 1]
        || config[14] != 0
        || config[6] & 0x10 == 0
    {
        return Err("assigned BAR endpoint identity or layout");
    }
    Ok(config)
}

fn assigned_header(mut header: [u8; 256], placements: &[Option<Placement>; 6]) -> [u8; 256] {
    for (slot, placement) in placements.iter().enumerate() {
        let Some(placement) = placement else { continue };
        let offset = 0x10 + 4 * slot;
        let low = ((placement.base as u32) | u32::from(header[offset] & 15)).to_le_bytes();
        header[offset..offset + 4].copy_from_slice(&low);
        if placement.width == Width::Bits64 {
            let high = ((placement.base >> 32) as u32).to_le_bytes();
            header[offset + 4..offset + 8].copy_from_slice(&high);
        }
    }
    header
}

fn verify_extents(
    extents: &[Option<MemoryExtent>; 6],
    placements: &[Option<Placement>; 6],
    windows: MemoryWindows,
) -> Result<Measurement, &'static str> {
    let mut counts = (0, 0, 0, 0);
    for (extent, placement) in extents.iter().zip(placements) {
        let (extent, placement) = match (extent, placement) {
            (Some(extent), Some(placement)) => (extent, placement),
            (None, None) => continue,
            _ => return Err("assigned BAR found a different BAR layout"),
        };
        if extent.assignment.width() != placement.width {
            return Err("assigned BAR measured width differs");
        }
        let window = if extent.assignment.prefetchable() {
            windows.prefetchable
        } else {
            windows.non_prefetchable
        }
        .ok_or("assigned BAR forwarding window missing")?;
        let measured = extent
            .assignment
            .checked_aperture(extent.bytes, window.range())
            .map_err(|_| "measured BAR outside forwarding window")?;
        if measured != (placement.base..placement.end) {
            return Err("measured BAR differs from assigned placement");
        }
        match placement.width {
            Width::Bits32 => {
                counts.0 += 1;
                counts.2 += extent.bytes;
            }
            Width::Bits64 => {
                counts.1 += 1;
                counts.3 += extent.bytes;
            }
        }
    }
    Ok(counts)
}

struct CountedSizing<'a> {
    config: SizingConfig<'a>,
    command_writes: usize,
}

impl SizingIo for CountedSizing<'_> {
    fn command(&mut self) -> u16 {
        self.config.command()
    }

    fn write_command(&mut self, value: u16) {
        self.command_writes += 1;
        self.config.write_command(value);
    }

    fn bar_word(&mut self, slot: u8) -> u32 {
        self.config.bar_word(slot)
    }

    fn write_bar_word(&mut self, slot: u8, value: u32) {
        self.config.write_bar_word(slot, value);
    }
}
