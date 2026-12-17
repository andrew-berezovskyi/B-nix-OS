//! Decode PCI type-0 BAR assignments without probing hardware for sizes.

use core::ops::Range;

pub mod assignment;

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

// Command contains PCI I/O decode, memory decode, and bus mastering.
const DECODE_AND_MASTER: u16 = 7;
const BUS_MASTER: u16 = 4;

/// Configuration access for one exclusive, quiescent fixture endpoint.
/// The owner provides a stable snapshot of this same function and must
/// ensure that BAR sizing cannot interfere with firmware or another driver.
pub trait SizingIo {
    fn command(&mut self) -> u16;

    /// Implement as a 16-bit command-register access, separate from status.
    fn write_command(&mut self, value: u16);

    fn bar_word(&mut self, slot: u8) -> u32;

    fn write_bar_word(&mut self, slot: u8, value: u32);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SizingError {
    Layout(Error),
    NoAssignedMemory,
    AlreadyAssigned,
    DecodeEnabled,
    AssignedIo,
    CommandChanged,
    BusMasterEnabled,
    StaleSnapshot,
    DisableFailed,
    InvalidMask { slot: u8 },
    InvalidExtent { slot: u8, error: Error },
    BarRestore { slot: u8 },
    CommandRestore,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MemoryExtent {
    pub assignment: MemoryAssignment,
    pub bytes: u64,
}

/// Temporarily size assigned memory BARs with decode disabled. Restore and
/// read back the exact BAR image before allowing the old command again.
/// A BAR restore failure leaves decode disabled for operator recovery.
/// Endpoints that already have bus mastering enabled require a separate
/// quiescence protocol and are refused before any write.
pub fn size_memory(
    io: &mut impl SizingIo,
    config: &[u8],
) -> Result<[Option<MemoryExtent>; BAR_COUNT], SizingError> {
    size_candidates(io, config, false)
}

/// Measure already assigned memory BARs on an independently quiesced
/// exclusive endpoint. The caller establishes that decode and mastering
/// cannot race this transaction. Command is checked against the saved header
/// before and during the operation and is never written here.
///
/// A measurement failure does not authorize access. CommandChanged and
/// BarRestore mean restoration could not be verified. Further BAR writes
/// require independent device recovery by the exclusive owner.
pub fn size_inactive_assigned(
    io: &mut impl SizingIo,
    config: &[u8],
) -> Result<[Option<MemoryExtent>; BAR_COUNT], SizingError> {
    let assignments = decode(config).map_err(SizingError::Layout)?;
    let saved = u16::from_le_bytes(config[4..6].try_into().unwrap());
    let observed = io.command();
    if observed & BUS_MASTER != 0 {
        return Err(SizingError::BusMasterEnabled);
    }
    if observed & DECODE_AND_MASTER != 0 {
        return Err(SizingError::DecodeEnabled);
    }
    if observed != saved {
        return Err(SizingError::CommandChanged);
    }
    if assignments
        .iter()
        .any(|item| matches!(item, Assignment::Io { .. }))
    {
        return Err(SizingError::AssignedIo);
    }
    if !has_assigned_memory(&assignments) {
        return Err(SizingError::NoAssignedMemory);
    }
    let originals = checked_words(io, config)?;
    measure_while_inactive(io, assignments, originals, false, saved)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MemoryBarSize {
    pub width: Width,
    pub prefetchable: bool,
    pub bytes: u64,
}

/// Size an exclusive freshly hot-added function with no firmware assignment
/// or active decoding. Return size and width with no implied physical base.
pub fn size_unassigned_memory(
    io: &mut impl SizingIo,
    config: &[u8],
) -> Result<[Option<MemoryBarSize>; BAR_COUNT], SizingError> {
    size_candidates(io, config, true).map(|bars| {
        bars.map(|bar| {
            bar.map(|extent| MemoryBarSize {
                width: extent.assignment.width,
                bytes: extent.bytes,
                prefetchable: extent.assignment.prefetchable,
            })
        })
    })
}

fn size_candidates(
    io: &mut impl SizingIo,
    config: &[u8],
    fresh: bool,
) -> Result<[Option<MemoryExtent>; BAR_COUNT], SizingError> {
    let assignments = decode(config).map_err(SizingError::Layout)?;
    if fresh {
        if assignments
            .iter()
            .any(|entry| matches!(entry, Assignment::Memory(_) | Assignment::Io { .. }))
        {
            return Err(SizingError::AlreadyAssigned);
        }
    } else if !has_assigned_memory(&assignments) {
        return Err(SizingError::NoAssignedMemory);
    }
    let original_words = checked_words(io, config)?;

    let command = io.command();
    if command & BUS_MASTER != 0 {
        return Err(SizingError::BusMasterEnabled);
    }
    if fresh {
        if command & DECODE_AND_MASTER != 0 {
            return Err(SizingError::DecodeEnabled);
        }
        return measure_while_inactive(io, assignments, original_words, true, command);
    }
    let disabled = command & !DECODE_AND_MASTER;
    io.write_command(disabled);
    if io.command() != disabled {
        restore_command(io, command, disabled)?;
        return Err(SizingError::DisableFailed);
    }

    let result = measure_candidates(io, assignments, &original_words, fresh, |_| Ok(()));
    if matches!(result, Err(SizingError::BarRestore { .. })) {
        return result;
    }
    verify_words(io, original_words)?;
    restore_command(io, command, disabled)?;
    result
}

fn measure_while_inactive(
    io: &mut impl SizingIo,
    assignments: [Assignment; BAR_COUNT],
    originals: [u32; BAR_COUNT],
    fresh: bool,
    saved: u16,
) -> Result<[Option<MemoryExtent>; BAR_COUNT], SizingError> {
    let check = |io: &mut _| verify_command(io, saved);
    let result = measure_candidates(io, assignments, &originals, fresh, check);
    if matches!(
        result,
        Err(SizingError::CommandChanged | SizingError::BarRestore { .. })
    ) {
        return result;
    }
    verify_command(io, saved)?;
    verify_words(io, originals)?;
    verify_command(io, saved)?;
    result
}

fn has_assigned_memory(assignments: &[Assignment; BAR_COUNT]) -> bool {
    assignments
        .iter()
        .any(|entry| matches!(entry, Assignment::Memory(_)))
}

fn checked_words(io: &mut impl SizingIo, config: &[u8]) -> Result<[u32; BAR_COUNT], SizingError> {
    let mut originals = [0; BAR_COUNT];
    for (slot, value) in originals.iter_mut().enumerate() {
        let offset = BAR_START + slot * 4;
        *value = u32::from_le_bytes(config[offset..offset + 4].try_into().unwrap());
        if io.bar_word(slot as u8) != *value {
            return Err(SizingError::StaleSnapshot);
        }
    }
    Ok(originals)
}

fn verify_command(io: &mut impl SizingIo, saved: u16) -> Result<(), SizingError> {
    if io.command() != saved {
        return Err(SizingError::CommandChanged);
    }
    Ok(())
}

fn verify_words(io: &mut impl SizingIo, originals: [u32; BAR_COUNT]) -> Result<(), SizingError> {
    for (slot, original) in originals.into_iter().enumerate() {
        if io.bar_word(slot as u8) != original {
            return Err(SizingError::BarRestore { slot: slot as u8 });
        }
    }
    Ok(())
}

fn measure_candidates<I: SizingIo>(
    io: &mut I,
    assignments: [Assignment; BAR_COUNT],
    original_words: &[u32; BAR_COUNT],
    fresh: bool,
    mut before_write: impl FnMut(&mut I) -> Result<(), SizingError>,
) -> Result<[Option<MemoryExtent>; BAR_COUNT], SizingError> {
    let mut extents = [None; BAR_COUNT];
    for (slot, assignment) in assignments.into_iter().enumerate() {
        let low = original_words[slot];
        let assignment = match assignment {
            Assignment::Memory(assignment) => assignment,
            Assignment::Unassigned if fresh && low & 1 == 0 => MemoryAssignment {
                base: 0,
                width: if low & 4 == 0 {
                    Width::Bits32
                } else {
                    Width::Bits64
                },
                prefetchable: low & 8 != 0,
            },
            _ => continue,
        };
        let slot = slot as u8;
        let (mask_lo, mask_hi) = probe_words(
            io,
            slot,
            assignment.width,
            original_words,
            &mut before_write,
        )?;
        // A zero unimplemented memory BAR reads zero through the sizing
        // mask. This cannot authorize a resource or imply a 4 GiB BAR.
        if fresh && assignment.width == Width::Bits32 && low == 0 && mask_lo == 0 {
            continue;
        }
        let bytes = mask_bytes(
            mask_lo,
            mask_hi,
            assignment.width,
            original_words[usize::from(slot)],
        )
        .ok_or(SizingError::InvalidMask { slot })?;
        assignment
            .checked_aperture(bytes, 0..u64::MAX)
            .map_err(|error| SizingError::InvalidExtent { slot, error })?;
        extents[usize::from(slot)] = Some(MemoryExtent { assignment, bytes });
    }
    Ok(extents)
}

fn probe_words<I: SizingIo>(
    io: &mut I,
    slot: u8,
    width: Width,
    original_words: &[u32; BAR_COUNT],
    mut before_write: impl FnMut(&mut I) -> Result<(), SizingError>,
) -> Result<(u32, u32), SizingError> {
    before_write(io)?;
    io.write_bar_word(slot, u32::MAX);
    if width == Width::Bits64 {
        before_write(io)?;
        io.write_bar_word(slot + 1, u32::MAX);
    }
    let low = io.bar_word(slot);
    let high = if width == Width::Bits64 {
        io.bar_word(slot + 1)
    } else {
        0
    };
    // Restore both halves before any readback or re-enabling decode.
    if width == Width::Bits64 {
        before_write(io)?;
        io.write_bar_word(slot + 1, original_words[usize::from(slot + 1)]);
    }
    before_write(io)?;
    io.write_bar_word(slot, original_words[usize::from(slot)]);
    if io.bar_word(slot) != original_words[usize::from(slot)] {
        return Err(SizingError::BarRestore { slot });
    }
    if width == Width::Bits64 && io.bar_word(slot + 1) != original_words[usize::from(slot + 1)] {
        return Err(SizingError::BarRestore { slot: slot + 1 });
    }
    Ok((low, high))
}

fn mask_bytes(low: u32, high: u32, width: Width, original: u32) -> Option<u64> {
    if low & 15 != original & 15 {
        return None;
    }
    let low = low & !15;
    let bytes = match width {
        Width::Bits32 if low != 0 => u64::from((!low).wrapping_add(1)),
        Width::Bits32 => return None,
        Width::Bits64 => (!(u64::from(high) << 32 | u64::from(low))).checked_add(1)?,
    };
    (bytes >= 16 && bytes.is_power_of_two()).then_some(bytes)
}

fn restore_command(
    io: &mut impl SizingIo,
    original: u16,
    disabled: u16,
) -> Result<(), SizingError> {
    io.write_command(original);
    if io.command() == original {
        return Ok(());
    }
    io.write_command(disabled);
    Err(SizingError::CommandRestore)
}

#[cfg(test)]
#[path = "bar/inactive_tests.rs"]
mod inactive_tests;
