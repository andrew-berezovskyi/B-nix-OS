//! Temporary placement for a fresh device under a dedicated bridge.

use super::{
    Assignment, BAR_COUNT, BAR_START, MemoryBarSize, MemoryExtent, SizingError, SizingIo, Width,
    decode, size_inactive_assigned,
};
use crate::bridge::MemoryWindows;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Layout,
    NoMemory,
    ActiveCommand,
    StaleSnapshot,
    BridgeDecode,
    WindowUnavailable { prefetchable: bool },
    OverlappingWindows,
    InvalidSize { slot: u8 },
    OutsideWindow { slot: u8 },
    Readback { slot: u8 },
    Restore { slot: u8 },
    CommandChanged,
    DecodeEnable,
    DecodeRestore,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Placement {
    pub base: u64,
    pub end: u64,
    pub width: Width,
}

const MEM_DECODE: u16 = 1 << 1;
const BUS_MASTER: u16 = 1 << 2;
const DISABLE_INTX: u16 = 1 << 10;

/// An exclusive, verified but initially inactive endpoint assignment. The
/// caller maps the authorized CPU aperture separately before opening decode.
pub struct Temporary<'a, I> {
    io: &'a mut I,
    command: u16,
    command_lost: bool,
}

impl<I: SizingIo> Temporary<'_, I> {
    pub fn check_decode_off(&mut self) -> Result<(), Error> {
        if self.command_lost || self.io.command() != self.command {
            self.command_lost = true;
            return Err(Error::CommandChanged);
        }
        Ok(())
    }

    /// Remeasure already assigned BARs inside this disabled lease. The
    /// header must be the exact expected temporary assignment. Unexpected
    /// Command activity invalidates the lease and prevents further BAR writes.
    pub fn measure_assigned(
        &mut self,
        header: &[u8],
    ) -> Result<[Option<MemoryExtent>; BAR_COUNT], SizingError> {
        self.check_decode_off()
            .map_err(|_| SizingError::CommandChanged)?;
        let result = size_inactive_assigned(self.io, header);
        if matches!(
            result,
            Err(SizingError::CommandChanged
                | SizingError::BusMasterEnabled
                | SizingError::DecodeEnabled)
        ) {
            self.command_lost = true;
        }
        result
    }

    /// Enable only PCI memory decoding during the operation and restore
    /// exact Command before returning, including an error result from the
    /// callback. A restore error must prevent teardown from reclaiming any
    /// device-related state without independent quiescence confirmation.
    pub fn with_decode<T>(&mut self, operation: impl FnOnce() -> T) -> Result<T, Error> {
        self.with_command(MEM_DECODE, operation)
    }

    /// Open memory decode and bus mastering for a polling-only DMA owner.
    /// Before calling this method the owner must hold all potentially visible
    /// DMA memory. Before returning from the operation it must acknowledge a
    /// device reset or quarantine that memory. Reuse also requires exact
    /// Command restoration. The caller must separately rule out enabled MSI.
    pub fn with_bus_master<T>(&mut self, operation: impl FnOnce() -> T) -> Result<T, Error> {
        self.with_command(MEM_DECODE | BUS_MASTER | DISABLE_INTX, operation)
    }

    fn with_command<T>(&mut self, flags: u16, operation: impl FnOnce() -> T) -> Result<T, Error> {
        self.check_decode_off()?;
        let enabled = self.command | flags;
        self.io.write_command(enabled);
        let actual = self.io.command();
        if actual == self.command {
            return Err(Error::DecodeEnable);
        }
        if actual != enabled {
            return Err(Error::CommandChanged);
        }
        let result = operation();
        let actual = self.io.command();
        if actual != self.command && actual != enabled {
            return Err(Error::CommandChanged);
        }
        self.io.write_command(self.command);
        if self.io.command() != self.command {
            return Err(Error::DecodeRestore);
        }
        Ok(result)
    }
}

/// Verify transient assignments without enabling endpoint decoding.
pub fn verify_temporary(
    io: &mut impl SizingIo,
    snapshot: &[u8],
    sizes: [Option<MemoryBarSize>; BAR_COUNT],
    windows: MemoryWindows,
) -> Result<[Option<Placement>; BAR_COUNT], Error> {
    with_temporary(io, snapshot, sizes, windows, |_, placements| *placements)
}

/// Size metadata must be obtained from reversible sizing of this specific
/// freshly inserted function. The owner must have exclusive rights to its
/// bridge windows. The callback sees verified BARs with decoding disabled.
/// Returning an error value from the callback still restores the BAR image.
pub fn with_temporary<I: SizingIo, T>(
    io: &mut I,
    snapshot: &[u8],
    sizes: [Option<MemoryBarSize>; BAR_COUNT],
    windows: MemoryWindows,
    operation: impl FnOnce(&mut Temporary<'_, I>, &[Option<Placement>; BAR_COUNT]) -> T,
) -> Result<T, Error> {
    let original = snapshot_words(snapshot)?;
    let command = io.command();
    if command & 7 != 0 {
        return Err(Error::ActiveCommand);
    }
    for (slot, word) in original.iter().enumerate() {
        if io.bar_word(slot as u8) != *word {
            return Err(Error::StaleSnapshot);
        }
    }
    let plan = plan(snapshot, original, sizes, windows)?;
    let mut touched = [false; BAR_COUNT];
    let mut command_lost = false;
    let result = (|| {
        for (slot, placement) in plan.iter().enumerate() {
            let Some(placement) = placement else { continue };
            let low = (placement.base as u32) | (original[slot] & 15);
            write_disabled(io, command, slot as u8, low)?;
            touched[slot] = true;
            if placement.width == Width::Bits64 {
                let high = (placement.base >> 32) as u32;
                write_disabled(io, command, slot as u8 + 1, high)?;
                touched[slot + 1] = true;
                if io.bar_word(slot as u8 + 1) != high {
                    return Err(Error::Readback {
                        slot: slot as u8 + 1,
                    });
                }
            }
            if io.bar_word(slot as u8) != low {
                return Err(Error::Readback { slot: slot as u8 });
            }
        }
        let mut temporary = Temporary {
            io,
            command,
            command_lost: false,
        };
        let outcome = operation(&mut temporary, &plan);
        command_lost = temporary.command_lost;
        Ok(outcome)
    })();
    // An ownership violation or anomalous hardware that changes Command
    // invalidates any safe write. Never touch a BAR while decode is active.
    if command_lost || io.command() != command {
        return Err(Error::CommandChanged);
    }
    for (slot, word) in original.iter().enumerate().rev() {
        if touched[slot] {
            write_disabled(io, command, slot as u8, *word)?;
        }
    }
    for (slot, word) in original.into_iter().enumerate() {
        if io.bar_word(slot as u8) != word {
            return Err(Error::Restore { slot: slot as u8 });
        }
    }
    if io.command() != command {
        return Err(Error::CommandChanged);
    }
    result
}

fn write_disabled(io: &mut impl SizingIo, command: u16, slot: u8, value: u32) -> Result<(), Error> {
    if io.command() != command {
        return Err(Error::CommandChanged);
    }
    io.write_bar_word(slot, value);
    Ok(())
}

fn snapshot_words(snapshot: &[u8]) -> Result<[u32; BAR_COUNT], Error> {
    let assignments = decode(snapshot).map_err(|_| Error::Layout)?;
    if assignments
        .iter()
        .any(|entry| matches!(entry, Assignment::Memory(_) | Assignment::Io { .. }))
    {
        return Err(Error::Layout);
    }
    Ok(core::array::from_fn(|slot| {
        let start = BAR_START + slot * 4;
        u32::from_le_bytes(snapshot[start..start + 4].try_into().unwrap())
    }))
}

fn plan(
    snapshot: &[u8],
    original: [u32; BAR_COUNT],
    mut sizes: [Option<MemoryBarSize>; BAR_COUNT],
    windows: MemoryWindows,
) -> Result<[Option<Placement>; BAR_COUNT], Error> {
    if !windows.memory_decode_enabled {
        return Err(Error::BridgeDecode);
    }
    if sizes.iter().all(Option::is_none) {
        return Err(Error::NoMemory);
    }
    if let (Some(memory), Some(prefetch)) = (windows.non_prefetchable, windows.prefetchable) {
        let memory = memory.range();
        let prefetch = prefetch.range();
        if memory.start < prefetch.end && prefetch.start < memory.end {
            return Err(Error::OverlappingWindows);
        }
    }
    let assignments = decode(snapshot).map_err(|_| Error::Layout)?;
    let mut cursors = [0; 2];
    let mut plan = [None; BAR_COUNT];
    // Place larger BARs first. Each window has an independent cursor.
    while let Some((slot, size)) = sizes
        .iter()
        .enumerate()
        .filter_map(|(index, size)| size.map(|size| (index, size)))
        .max_by_key(|(_, size)| size.bytes)
    {
        sizes[slot] = None;
        let expected_type = if size.width == Width::Bits32 { 0 } else { 4 };
        if assignments[slot] != Assignment::Unassigned
            || original[slot] & 7 != expected_type
            || (original[slot] & 8 != 0) != size.prefetchable
            || size.bytes < 16
            || !size.bytes.is_power_of_two()
        {
            return Err(Error::InvalidSize { slot: slot as u8 });
        }
        let window = if size.prefetchable {
            windows.prefetchable
        } else {
            windows.non_prefetchable
        }
        .ok_or(Error::WindowUnavailable {
            prefetchable: size.prefetchable,
        })?;
        let cursor = &mut cursors[usize::from(size.prefetchable)];
        let alignment_mask = size.bytes - 1;
        let base = window
            .range()
            .start
            .max(*cursor)
            .max(1)
            .checked_add(alignment_mask)
            .ok_or(Error::OutsideWindow { slot: slot as u8 })?
            & !alignment_mask;
        let end = base
            .checked_add(size.bytes)
            .ok_or(Error::OutsideWindow { slot: slot as u8 })?;
        if !window.contains(base..end) || (size.width == Width::Bits32 && end > 1 << 32) {
            return Err(Error::OutsideWindow { slot: slot as u8 });
        }
        *cursor = end;
        plan[slot] = Some(Placement {
            base,
            end,
            width: size.width,
        });
    }
    Ok(plan)
}
