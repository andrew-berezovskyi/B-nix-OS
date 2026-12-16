//! Temporary placement for a fresh device under a dedicated bridge.

use super::{Assignment, BAR_COUNT, BAR_START, MemoryBarSize, SizingIo, Width, decode};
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
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Placement {
    pub base: u64,
    pub end: u64,
    pub width: Width,
}

/// Size metadata must be obtained from reversible sizing of this specific
/// freshly inserted function. The owner must have exclusive rights to the
/// bridge windows. This function verifies transient BAR assignments while
/// keeping the device's own decoding and bus mastering disabled. It restores
/// the original BAR image on success and on readback failure.
pub fn verify_temporary(
    io: &mut impl SizingIo,
    snapshot: &[u8],
    sizes: [Option<MemoryBarSize>; BAR_COUNT],
    windows: MemoryWindows,
) -> Result<[Option<Placement>; BAR_COUNT], Error> {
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
    let result = (|| {
        for (slot, placement) in plan.iter().enumerate() {
            let Some(placement) = placement else { continue };
            let low = (placement.base as u32) | (original[slot] & 15);
            io.write_bar_word(slot as u8, low);
            touched[slot] = true;
            if placement.width == Width::Bits64 {
                let high = (placement.base >> 32) as u32;
                io.write_bar_word(slot as u8 + 1, high);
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
        Ok(plan)
    })();
    // An ownership violation or anomalous hardware that changes Command
    // invalidates any safe write. Never touch a BAR while decode is active.
    if io.command() != command {
        return Err(Error::CommandChanged);
    }
    for (slot, word) in original.iter().enumerate().rev() {
        if touched[slot] {
            io.write_bar_word(slot as u8, *word);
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
