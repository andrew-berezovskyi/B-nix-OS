//! Decode firmware-assigned type-1 PCI bridge memory windows.

use core::ops::Range;

const GRANULE_BYTES: u64 = 1 << 20;
const MEMORY_ENABLE: u16 = 1 << 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Header,
    MemoryEncoding,
    PrefetchEncoding,
    AddressOverflow,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Width {
    Bits32,
    Bits64,
}

/// One programmed bridge forwarding window with an exclusive end.
/// It describes routing, not ownership or authority to map CPU addresses.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Window {
    start: u64,
    end: u64,
    width: Width,
}

impl Window {
    pub fn range(self) -> Range<u64> {
        self.start..self.end
    }

    pub fn width(self) -> Width {
        self.width
    }

    pub fn contains(self, range: Range<u64>) -> bool {
        self.start <= range.start && range.start < range.end && range.end <= self.end
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MemoryWindows {
    pub non_prefetchable: Option<Window>,
    pub prefetchable: Option<Window>,
    pub memory_decode_enabled: bool,
}

/// Read the standard type-1 header and convert the hardware's inclusive
/// limit to a checked exclusive endpoint. Reversed granules encode a closed
/// window. Command.Memory Space controls forwarding independently of the
/// programmed windows. The caller still owns resource and mapping policy.
pub fn decode(config: &[u8]) -> Result<MemoryWindows, Error> {
    if config.len() < 0x30
        || config[..2] == [0xff, 0xff]
        || config[14] & 0x7f != 1
        || config[10..12] != [4, 6]
    {
        return Err(Error::Header);
    }
    let command = u16::from_le_bytes(config[4..6].try_into().unwrap());
    let memory_base = u16::from_le_bytes(config[0x20..0x22].try_into().unwrap());
    let memory_limit = u16::from_le_bytes(config[0x22..0x24].try_into().unwrap());
    if (memory_base | memory_limit) & 15 != 0 {
        return Err(Error::MemoryEncoding);
    }
    let prefetch_base = u16::from_le_bytes(config[0x24..0x26].try_into().unwrap());
    let prefetch_limit = u16::from_le_bytes(config[0x26..0x28].try_into().unwrap());
    let (upper_base, upper_limit, prefetch_width) = match (prefetch_base & 15, prefetch_limit & 15)
    {
        (0, 0) => (0, 0, Width::Bits32),
        (1, 1) => (
            u32::from_le_bytes(config[0x28..0x2c].try_into().unwrap()),
            u32::from_le_bytes(config[0x2c..0x30].try_into().unwrap()),
            Width::Bits64,
        ),
        _ => return Err(Error::PrefetchEncoding),
    };
    Ok(MemoryWindows {
        non_prefetchable: window(memory_base, memory_limit, 0, 0, Width::Bits32)?,
        prefetchable: window(
            prefetch_base,
            prefetch_limit,
            upper_base,
            upper_limit,
            prefetch_width,
        )?,
        memory_decode_enabled: command & MEMORY_ENABLE != 0,
    })
}

fn window(
    base: u16,
    limit: u16,
    upper_base: u32,
    upper_limit: u32,
    width: Width,
) -> Result<Option<Window>, Error> {
    let start = (u64::from(upper_base) << 32) | (u64::from(base & !15) << 16);
    let last = (u64::from(upper_limit) << 32) | (u64::from(limit & !15) << 16);
    if start > last {
        return Ok(None);
    }
    let end = last
        .checked_add(GRANULE_BYTES)
        .ok_or(Error::AddressOverflow)?;
    Ok(Some(Window { start, end, width }))
}
