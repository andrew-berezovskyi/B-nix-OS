#![no_std]
#![forbid(unsafe_code)]

//! Portable discovery of modern, memory-BAR VirtIO PCI configuration regions.

use core::ops::Range;

pub mod bar;
pub mod binding;
pub mod block;
pub mod bridge;
pub mod common_probe;
pub mod read;
pub mod registers;

const CONFIG_BYTES: usize = 256;
const VIRTIO_VENDOR: u16 = 0x1af4;
const VENDOR_CAPABILITY: u8 = 9;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Bar {
    Absent,
    Io,
    Memory { bytes: u64 },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Header,
    Missing,
    Pointer,
    Cycle,
    Truncated,
    CapabilityOverlap,
    Bar,
    Region,
    RegionOverlap,
    Notify,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Region {
    bar: u8,
    offset: u64,
    bytes: u64,
}

impl Region {
    pub fn bar(self) -> u8 {
        self.bar
    }

    pub fn offsets(self) -> Range<u64> {
        self.offset..self.offset + self.bytes
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Notify {
    region: Region,
    multiplier: u32,
}

impl Notify {
    pub fn region(self) -> Region {
        self.region
    }

    /// Resolve one standard 16-bit notification. The transport must leave
    /// VIRTIO_F_NOTIFICATION_DATA unnegotiated when using this method.
    pub fn offset(self, queue_notify_off: u16) -> Result<u64, Error> {
        let relative = u64::from(queue_notify_off) * u64::from(self.multiplier);
        if relative + 2 > self.region.bytes {
            return Err(Error::Notify);
        }
        Ok(self.region.offset + relative)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Transport {
    pub common: Region,
    pub notify: Notify,
    pub isr: Region,
    pub device: Option<Region>,
}

impl Transport {
    /// Discover standard VirtIO MMIO capabilities of a PCI type-0 endpoint.
    /// BAR sizes must come from one stable, transport-owned resource snapshot.
    /// The driver selects the first memory capability of each supported type.
    pub fn discover(config: &[u8], bars: [Bar; 6]) -> Result<Self, Error> {
        let config = &config[..config.len().min(CONFIG_BYTES)];
        if config.len() < 64
            || u16::from_le_bytes([config[0], config[1]]) != VIRTIO_VENDOR
            || config[14] & 0x7f != 0
        {
            return Err(Error::Header);
        }
        if config[6] & 0x10 == 0 {
            return Err(Error::Missing);
        }

        let mut pointer = config[0x34];
        let mut visited = 0_u64;
        let mut claimed = [false; CONFIG_BYTES];
        let mut common = None;
        let mut notify = None;
        let mut isr = None;
        let mut device = None;
        while pointer != 0 {
            if pointer < 0x40 || !pointer.is_multiple_of(4) {
                return Err(Error::Pointer);
            }
            let bit = 1_u64 << (pointer / 4);
            if visited & bit != 0 {
                return Err(Error::Cycle);
            }
            visited |= bit;
            let start = usize::from(pointer);
            let base = config.get(start..start + 2).ok_or(Error::Truncated)?;
            pointer = base[1];
            if base[0] != VENDOR_CAPABILITY {
                claim(&mut claimed, start..start + 2)?;
                continue;
            }
            let len = usize::from(*config.get(start + 2).ok_or(Error::Truncated)?);
            if len < 16 {
                return Err(Error::Truncated);
            }
            let cap = config.get(start..start + len).ok_or(Error::Truncated)?;
            claim(&mut claimed, start..start + len)?;
            if cap[3] == 5 && len < 20 {
                return Err(Error::Truncated);
            }
            let (min_bytes, alignment) = match cap[3] {
                1 => (56, 4),
                2 if len >= 20 => (2, 2),
                2 => return Err(Error::Truncated),
                3 => (1, 1),
                4 => (1, 4),
                _ => continue,
            };
            let Some(region) = memory_region(cap, bars, min_bytes, alignment)? else {
                continue;
            };
            match cap[3] {
                1 => {
                    common.get_or_insert(region);
                }
                2 => {
                    let multiplier = le32(&cap[16..20]);
                    if multiplier != 0 && (multiplier < 2 || !multiplier.is_power_of_two()) {
                        return Err(Error::Notify);
                    }
                    notify.get_or_insert(Notify { region, multiplier });
                }
                3 => {
                    isr.get_or_insert(region);
                }
                4 => {
                    device.get_or_insert(region);
                }
                _ => unreachable!(),
            }
        }
        let common = common.ok_or(Error::Missing)?;
        let notify = notify.ok_or(Error::Missing)?;
        let isr = isr.ok_or(Error::Missing)?;
        let regions = [Some(common), Some(notify.region), Some(isr), device];
        for (index, region) in regions.iter().enumerate() {
            let Some(region) = region else { continue };
            for prior in regions[..index].iter().flatten() {
                if region.bar == prior.bar
                    && region.offset < prior.offset + prior.bytes
                    && prior.offset < region.offset + region.bytes
                {
                    return Err(Error::RegionOverlap);
                }
            }
        }
        Ok(Self {
            common,
            notify,
            isr,
            device,
        })
    }
}

fn memory_region(
    cap: &[u8],
    bars: [Bar; 6],
    min_bytes: u64,
    alignment: u64,
) -> Result<Option<Region>, Error> {
    let bar = cap[4];
    if usize::from(bar) >= bars.len() {
        return Ok(None);
    }
    let bytes_in_bar = match bars.get(usize::from(bar)) {
        Some(Bar::Memory { bytes }) => *bytes,
        Some(Bar::Io) => return Ok(None),
        _ => return Err(Error::Bar),
    };
    let offset = u64::from(le32(&cap[8..12]));
    let bytes = u64::from(le32(&cap[12..16]));
    if !offset.is_multiple_of(alignment) || bytes < min_bytes || offset + bytes > bytes_in_bar {
        return Err(Error::Region);
    }
    Ok(Some(Region { bar, offset, bytes }))
}

fn claim(claimed: &mut [bool; CONFIG_BYTES], range: Range<usize>) -> Result<(), Error> {
    let bytes = &mut claimed[range];
    if bytes.iter().any(|&claimed| claimed) {
        return Err(Error::CapabilityOverlap);
    }
    bytes.fill(true);
    Ok(())
}

fn le32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes.try_into().unwrap())
}

#[cfg(test)]
mod tests;
