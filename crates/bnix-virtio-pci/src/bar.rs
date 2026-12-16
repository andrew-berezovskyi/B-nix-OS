//! Decode PCI type-0 BAR assignments without probing hardware for sizes.

use core::ops::Range;

const BAR_START: usize = 0x10;
const BAR_COUNT: usize = 6;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Header,
    ReservedIo,
    LegacyMemoryType,
    ReservedMemoryType,
    MissingUpperWord,
    Extent,
    AddressOverflow,
    OutsideWindow,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Width {
    Bits32,
    Bits64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MemoryAssignment {
    base: u64,
    width: Width,
    prefetchable: bool,
}

impl MemoryAssignment {
    pub fn base(self) -> u64 {
        self.base
    }

    pub fn width(self) -> Width {
        self.width
    }

    pub fn prefetchable(self) -> bool {
        self.prefetchable
    }

    /// Check a separately established BAR extent against an owned resource
    /// window. The caller must supply authoritative bytes and a window for
    /// this device and BAR. This does not establish MMIO mapping permission.
    pub fn checked_aperture(self, bytes: u64, window: Range<u64>) -> Result<Range<u64>, Error> {
        if bytes < 16 || !bytes.is_power_of_two() || !self.base.is_multiple_of(bytes) {
            return Err(Error::Extent);
        }
        let end = self.base.checked_add(bytes).ok_or(Error::AddressOverflow)?;
        if self.width == Width::Bits32 && end > 1 << 32 {
            return Err(Error::AddressOverflow);
        }
        if self.base < window.start || end > window.end {
            return Err(Error::OutsideWindow);
        }
        Ok(self.base..end)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Assignment {
    /// Zero address. Without a size probe, this may be unused or unassigned.
    Unassigned,
    Io {
        base: u32,
    },
    Memory(MemoryAssignment),
    /// The 64-bit BAR's upper word is never a separately selectable BAR.
    Continuation {
        low_slot: u8,
    },
}

/// Decode the six BAR dwords of a present type-0 function. The snapshot
/// contains firmware assignments only. Width and prefetchability do not
/// reveal resource size, ownership, or safe CPU cache policy.
pub fn decode(config: &[u8]) -> Result<[Assignment; BAR_COUNT], Error> {
    if config.len() < BAR_START + BAR_COUNT * 4
        || config[0..2] == [0xff, 0xff]
        || config[14] & 0x7f != 0
    {
        return Err(Error::Header);
    }
    let word = |slot: usize| {
        let offset = BAR_START + slot * 4;
        u32::from_le_bytes(config[offset..offset + 4].try_into().unwrap())
    };
    let mut assignments = [Assignment::Unassigned; BAR_COUNT];
    let mut slot = 0;
    while slot < BAR_COUNT {
        let low = word(slot);
        if low & 1 != 0 {
            if low & 2 != 0 {
                return Err(Error::ReservedIo);
            }
            let base = low & !3;
            if base != 0 {
                assignments[slot] = Assignment::Io { base };
            }
            slot += 1;
            continue;
        }

        let (base, width) = match (low >> 1) & 3 {
            0 => (u64::from(low & !15), Width::Bits32),
            1 => return Err(Error::LegacyMemoryType),
            2 if slot + 1 < BAR_COUNT => {
                assignments[slot + 1] = Assignment::Continuation {
                    low_slot: slot as u8,
                };
                let base = (u64::from(word(slot + 1)) << 32) | u64::from(low & !15);
                (base, Width::Bits64)
            }
            2 => return Err(Error::MissingUpperWord),
            _ => return Err(Error::ReservedMemoryType),
        };
        if base != 0 {
            assignments[slot] = Assignment::Memory(MemoryAssignment {
                base,
                width,
                prefetchable: low & 8 != 0,
            });
        }
        slot += if width == Width::Bits64 { 2 } else { 1 };
    }
    Ok(assignments)
}
