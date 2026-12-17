//! Validate one explicitly selected cold q35 storage candidate without device I/O.

use crate::{Bar, Region, Transport, bar, bridge};
use core::ops::Range;

const CONFIG_BYTES: usize = 256;
const BAR_COUNT: usize = 6;
const Q35_HOST: u32 = 0x29c0_8086;
const MODERN_BLOCK: u32 = 0x1042_1af4;
const QEMU_ROOT_PORT: u32 = 0x000c_1b36;
const PCI_DECODE_AND_MASTER: u8 = 7;
const PAGE: u64 = 4096;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Address {
    bus: u8,
    device: u8,
    function: u8,
}

impl Address {
    pub const fn new(bus: u8, device: u8, function: u8) -> Option<Self> {
        if device < 32 && function < 8 {
            Some(Self {
                bus,
                device,
                function,
            })
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Selection {
    pub bridge: Address,
    pub endpoint: Address,
}

/// The caller separately verifies the live QEMU TCG bootstrap context.
/// The host-header bytes provide an independent check of the expected model.
pub enum Host<'a> {
    Q35Tcg { segment: u16, config: &'a [u8] },
    Unsupported,
}

pub struct Function<'a> {
    pub address: Address,
    pub config: &'a [u8],
}

pub struct Downstream<'a> {
    pub bridge: Function<'a>,
    /// The complete list of present functions on the directly attached bus.
    pub functions: &'a [Address],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Resource {
    Unknown,
    /// Resource evidence identified this slot as unimplemented.
    Unused,
    Continuation {
        low_slot: u8,
    },
    Memory {
        pci_base: u64,
        cpu_base: u64,
        bytes: u64,
    },
}

/// The exclusive owner supplies resource facts from an independently
/// authenticated firmware handoff, in the same protected configuration epoch
/// as the function and bridge snapshots. Configuration bytes and boot intent
/// alone cannot establish these facts.
pub struct Resources {
    pub endpoint: Address,
    pub physical_bits: u8,
    pub bars: [Resource; BAR_COUNT],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageKind {
    Common,
    Device,
    Notify,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Error {
    SelectionMissing,
    SelectionChanged,
    Host,
    Header,
    Endpoint,
    BridgeIdentity,
    BridgeRoute,
    DownstreamNotExclusive,
    Bridge(bridge::Error),
    ForwardingDisabled,
    BridgeOverlap,
    ActiveCommand(u8),
    ExpansionRomEnabled,
    PhysicalWidth,
    Assignment(bar::Error),
    UnprovenBar(u8),
    IoBar(u8),
    ResourceMismatch(u8),
    Translation(u8),
    OutsidePhysicalWidth(u8),
    WindowMissing(u8),
    Extent(u8, bar::Error),
    BarOverlap,
    Transport(crate::Error),
    Registers(crate::registers::Error),
    DeviceMissing,
    Page(PageKind),
    PageAlias,
}

/// Checked consistency facts about snapshots, with no mapping authority.
/// Before live use a separately authorized, serialized kernel owner must
/// revalidate identity, route, ownership, command and BAR configuration. It
/// must then prove reset/quiescence, read-only negotiated features and safe
/// teardown through the hardware guard.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Candidate {
    transport: Transport,
    pages: [u64; 3],
}

impl Candidate {
    pub fn transport(self) -> Transport {
        self.transport
    }

    /// Physical pages in common, device, then notify order.
    pub fn pages(self) -> [u64; 3] {
        self.pages
    }
}

/// Reconcile captured endpoint identity, firmware resource extents and
/// capability windows under the narrow single-bridge q35 policy. The caller
/// must exclude concurrent firmware, config writers and topology changes
/// while collecting and using live snapshots. This function performs no I/O.
pub fn validate(
    selection: Option<Selection>,
    host: Host<'_>,
    downstream: Downstream<'_>,
    endpoint: Function<'_>,
    resources: &Resources,
) -> Result<Candidate, Error> {
    let selection = selection.ok_or(Error::SelectionMissing)?;
    check_host(host)?;
    if selection.bridge != downstream.bridge.address
        || selection.endpoint != endpoint.address
        || selection.endpoint != resources.endpoint
    {
        return Err(Error::SelectionChanged);
    }
    let config = endpoint.config.get(..CONFIG_BYTES).ok_or(Error::Header)?;
    if word(config, 0) != MODERN_BLOCK
        || config[10..12] != [0, 1]
        || config[14] != 0
        || endpoint.address.device != 0
        || endpoint.address.function != 0
    {
        return Err(Error::Endpoint);
    }
    let active = config[4] & PCI_DECODE_AND_MASTER;
    if active != 0 {
        return Err(Error::ActiveCommand(active));
    }
    if word(config, 0x30) & 1 != 0 {
        return Err(Error::ExpansionRomEnabled);
    }

    let windows = check_route(selection, downstream)?;
    let apertures = check_resources(config, windows, resources)?;
    let bars = apertures.each_ref().map(|aperture| match aperture {
        Some(range) => Bar::Memory {
            bytes: range.end - range.start,
        },
        None => Bar::Absent,
    });
    let transport = Transport::discover(config, bars).map_err(Error::Transport)?;
    let device = transport.device.ok_or(Error::DeviceMissing)?;
    let registers = crate::registers::Registers::new(transport).map_err(Error::Registers)?;
    registers
        .device
        .ok_or(Error::DeviceMissing)?
        .read_u64(0)
        .map_err(Error::Registers)?;
    let pages = [
        region_page(transport.common, &apertures).ok_or(Error::Page(PageKind::Common))?,
        region_page(device, &apertures).ok_or(Error::Page(PageKind::Device))?,
        region_page(transport.notify.region(), &apertures).ok_or(Error::Page(PageKind::Notify))?,
    ];
    if pages[0] == pages[1] || pages[0] == pages[2] || pages[1] == pages[2] {
        return Err(Error::PageAlias);
    }
    Ok(Candidate { transport, pages })
}

fn check_host(host: Host<'_>) -> Result<(), Error> {
    if let Host::Q35Tcg { segment: 0, config } = host {
        if config.len() >= 0x10
            && word(config, 0) == Q35_HOST
            && config[10..12] == [0, 6]
            && config[14] & 0x7f == 0
        {
            return Ok(());
        }
    }
    Err(Error::Host)
}

fn check_route(
    selection: Selection,
    downstream: Downstream<'_>,
) -> Result<bridge::MemoryWindows, Error> {
    let header = downstream.bridge.config.get(..0x30).ok_or(Error::Header)?;
    if word(header, 0) != QEMU_ROOT_PORT {
        return Err(Error::BridgeIdentity);
    }
    let [primary, secondary, subordinate] = header[0x18..0x1b].try_into().unwrap();
    if selection.bridge.bus != 0
        || primary != 0
        || secondary == 0
        || secondary != selection.endpoint.bus
        || subordinate != secondary
    {
        return Err(Error::BridgeRoute);
    }
    if downstream.functions != [selection.endpoint] {
        return Err(Error::DownstreamNotExclusive);
    }
    let windows = bridge::decode(header).map_err(Error::Bridge)?;
    if !windows.memory_decode_enabled {
        return Err(Error::ForwardingDisabled);
    }
    if let (Some(memory), Some(prefetch)) = (windows.non_prefetchable, windows.prefetchable) {
        if overlaps(&memory.range(), &prefetch.range()) {
            return Err(Error::BridgeOverlap);
        }
    }
    Ok(windows)
}

fn check_resources(
    config: &[u8],
    windows: bridge::MemoryWindows,
    resources: &Resources,
) -> Result<[Option<Range<u64>>; BAR_COUNT], Error> {
    if !(32..=52).contains(&resources.physical_bits) {
        return Err(Error::PhysicalWidth);
    }
    let max_physical = 1_u64 << resources.physical_bits;
    let assignments = bar::decode(config).map_err(Error::Assignment)?;
    let mut apertures: [Option<Range<u64>>; BAR_COUNT] = core::array::from_fn(|_| None);
    for (slot, (assignment, resource)) in assignments.into_iter().zip(resources.bars).enumerate() {
        let bar = slot as u8;
        let (memory, pci_base, cpu_base, bytes) = match (assignment, resource) {
            (bar::Assignment::Io { .. }, _) => return Err(Error::IoBar(bar)),
            (_, Resource::Unknown) => return Err(Error::UnprovenBar(bar)),
            (bar::Assignment::Unassigned, Resource::Unused)
                if word(config, 0x10 + slot * 4) == 0 =>
            {
                continue;
            }
            (
                bar::Assignment::Continuation { low_slot },
                Resource::Continuation { low_slot: expected },
            ) if low_slot == expected && apertures[usize::from(low_slot)].is_some() => continue,
            (
                bar::Assignment::Memory(memory),
                Resource::Memory {
                    pci_base,
                    cpu_base,
                    bytes,
                },
            ) => (memory, pci_base, cpu_base, bytes),
            _ => return Err(Error::ResourceMismatch(bar)),
        };
        if pci_base != cpu_base {
            return Err(Error::Translation(bar));
        }
        if memory.base() != pci_base {
            return Err(Error::ResourceMismatch(bar));
        }
        let window = if memory.prefetchable() {
            windows.prefetchable
        } else {
            windows.non_prefetchable
        }
        .ok_or(Error::WindowMissing(bar))?;
        let aperture = memory
            .checked_aperture(bytes, window.range())
            .map_err(|error| Error::Extent(bar, error))?;
        if aperture.end > max_physical {
            return Err(Error::OutsidePhysicalWidth(bar));
        }
        if apertures[..slot]
            .iter()
            .flatten()
            .any(|prior| overlaps(prior, &aperture))
        {
            return Err(Error::BarOverlap);
        }
        apertures[slot] = Some(aperture);
    }
    Ok(apertures)
}

fn region_page(region: Region, apertures: &[Option<Range<u64>>; BAR_COUNT]) -> Option<u64> {
    let extent = apertures[usize::from(region.bar())].as_ref()?;
    let offsets = region.offsets();
    let first = extent.start.checked_add(offsets.start)?;
    let last = extent.start.checked_add(offsets.end)?;
    let page = first & !(PAGE - 1);
    let page_end = page.checked_add(PAGE)?;
    (page >= extent.start && last <= page_end && page_end <= extent.end).then_some(page)
}

fn overlaps(first: &Range<u64>, second: &Range<u64>) -> bool {
    first.start < second.end && second.start < first.end
}

fn word(config: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(config[offset..offset + 4].try_into().unwrap())
}

#[cfg(test)]
mod tests;
