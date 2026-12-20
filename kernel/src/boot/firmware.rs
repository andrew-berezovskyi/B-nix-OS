//! Authority for reading ACPI reclaimable RAM under the independent root.

use bnix_memory::FRAME_BYTES;
use core::ops::Range;

use super::MemoryMap;

const ACPI_RECLAIMABLE: u64 = 2;
const MAX_RANGES: usize = 32;
const MAX_BYTES: u64 = 4 * 1024 * 1024;

pub(crate) struct Ranges {
    ranges: [(u64, u64); MAX_RANGES],
    count: usize,
}

impl Ranges {
    /// Copy the validated loader memory-map authority before it is unmapped.
    /// Only explicitly reclaimable ACPI RAM is eligible. Ambiguous or
    /// non-page-aligned ranges are rejected instead of mapping adjacent RAM.
    pub(super) fn inspect(map: MemoryMap, rsdp: u64) -> Result<Self, &'static str> {
        let mut result = Self {
            ranges: [(0, 0); MAX_RANGES],
            count: 0,
        };
        let mut bytes = 0_u64;
        for index in 0..map.count as usize {
            let region = map.region(index)?;
            if region.kind != ACPI_RECLAIMABLE {
                continue;
            }
            let end = region.base + region.length;
            if region.base == 0
                || !region.base.is_multiple_of(FRAME_BYTES)
                || !end.is_multiple_of(FRAME_BYTES)
            {
                return Err("ACPI region has unaligned extent");
            }
            for other_index in 0..map.count as usize {
                if other_index == index {
                    continue;
                }
                let other = map.region(other_index)?;
                if region.base < other.base + other.length && other.base < end {
                    return Err("ACPI region overlaps another memory range");
                }
            }
            bytes = bytes
                .checked_add(region.length)
                .ok_or("ACPI range size overflow")?;
            if bytes > MAX_BYTES {
                return Err("ACPI mapping budget exceeded");
            }
            *result
                .ranges
                .get_mut(result.count)
                .ok_or("too many ACPI ranges")? = (region.base, end);
            result.count += 1;
        }
        if !result.contains(rsdp, 36) {
            return Err("RSDP outside reclaimable ACPI RAM");
        }
        Ok(result)
    }

    pub(crate) fn contains(&self, start: u64, length: usize) -> bool {
        let Some(end) = start.checked_add(length as u64) else {
            return false;
        };
        length != 0
            && self.ranges[..self.count]
                .iter()
                .any(|&(base, limit)| base <= start && end <= limit)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = Range<u64>> + '_ {
        self.ranges[..self.count]
            .iter()
            .map(|&(base, end)| base..end)
    }
}
