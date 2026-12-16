#![no_std]
#![forbid(unsafe_code)]

//! Bootstrap physical frame allocator with a compact bitmap across usable ranges.

use core::alloc::Layout;

pub mod heap;

pub const FRAME_BYTES: u64 = 4096;
const WORD_BITS: usize = u64::BITS as usize;

#[derive(Clone, Copy)]
pub struct Region {
    pub base: u64,
    pub length: u64,
    pub usable: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Extent {
    first: u64,
    end: u64,
    index: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitError {
    InvalidMap,
    OverlappingUsable,
    MetadataTooLarge,
    NoMetadataSpace,
    NoFreeFrames,
    WrongStorageSize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreeError {
    Unaligned,
    Unmanaged,
    AlreadyFree,
}

#[derive(Clone, Copy)]
pub struct Metadata {
    pub base: u64,
    pub bytes: u64,
    pub extent_slots: usize,
    pub bitmap_words: usize,
    pub bitmap_offset: usize,
}

pub struct Plan<I> {
    regions: I,
    metadata: Metadata,
}

impl<I: Iterator<Item = Region> + Clone> Plan<I> {
    pub fn new(regions: I) -> Result<Self, InitError> {
        let mut previous_base = 0;
        let mut previous_max_end = 0;
        let mut previous_usable_end = 0;
        let mut extent_slots = 0;
        let mut frames = 0_u64;

        for region in regions.clone() {
            let end = region
                .base
                .checked_add(region.length)
                .ok_or(InitError::InvalidMap)?;
            if region.length == 0 || region.base < previous_base {
                return Err(InitError::InvalidMap);
            }
            if region.usable {
                if !region.base.is_multiple_of(FRAME_BYTES) || !end.is_multiple_of(FRAME_BYTES) {
                    return Err(InitError::InvalidMap);
                }
                if region.base < previous_max_end {
                    return Err(InitError::OverlappingUsable);
                }
                previous_usable_end = end;
                let start = region.base.max(FRAME_BYTES);
                if end > start {
                    extent_slots += 1;
                    frames = frames
                        .checked_add((end - start) / FRAME_BYTES)
                        .ok_or(InitError::MetadataTooLarge)?;
                }
            } else if region.base < previous_usable_end {
                return Err(InitError::OverlappingUsable);
            }
            previous_base = region.base;
            previous_max_end = previous_max_end.max(end);
        }
        if frames == 0 {
            return Err(InitError::NoFreeFrames);
        }

        let frame_count = usize::try_from(frames).map_err(|_| InitError::MetadataTooLarge)?;
        let bitmap_words = frame_count.div_ceil(WORD_BITS);
        let extents =
            Layout::array::<Extent>(extent_slots).map_err(|_| InitError::MetadataTooLarge)?;
        let bitmap = Layout::array::<u64>(bitmap_words).map_err(|_| InitError::MetadataTooLarge)?;
        let (layout, bitmap_offset) = extents
            .extend(bitmap)
            .map_err(|_| InitError::MetadataTooLarge)?;
        let metadata_pages = (layout.size() as u64).div_ceil(FRAME_BYTES);
        if metadata_pages >= frames {
            return Err(InitError::NoFreeFrames);
        }
        let bytes = metadata_pages * FRAME_BYTES;
        let base = regions
            .clone()
            .filter(|region| region.usable)
            .find_map(|region| {
                let start = region.base.max(FRAME_BYTES);
                let end = region.base.checked_add(region.length)?;
                (end.checked_sub(start)? >= bytes).then_some(start)
            })
            .ok_or(InitError::NoMetadataSpace)?;
        Ok(Self {
            regions,
            metadata: Metadata {
                base,
                bytes,
                extent_slots,
                bitmap_words,
                bitmap_offset,
            },
        })
    }

    pub fn metadata(&self) -> Metadata {
        self.metadata
    }

    pub fn initialize<'a>(
        self,
        extent_storage: &'a mut [Extent],
        bitmap: &'a mut [u64],
    ) -> Result<FrameAllocator<'a>, InitError> {
        let metadata = self.metadata;
        if extent_storage.len() != metadata.extent_slots || bitmap.len() != metadata.bitmap_words {
            return Err(InitError::WrongStorageSize);
        }
        let mut used_extents = 0;
        let mut capacity = 0;
        for region in self.regions.filter(|region| region.usable) {
            let mut start = region.base.max(FRAME_BYTES);
            let end = region
                .base
                .checked_add(region.length)
                .ok_or(InitError::InvalidMap)?;
            if start == metadata.base {
                start += metadata.bytes;
            }
            if start >= end {
                continue;
            }
            let extent = extent_storage
                .get_mut(used_extents)
                .ok_or(InitError::InvalidMap)?;
            *extent = Extent {
                first: start,
                end,
                index: capacity,
            };
            used_extents += 1;
            capacity += ((end - start) / FRAME_BYTES) as usize;
        }
        if capacity == 0 || capacity.div_ceil(WORD_BITS) > bitmap.len() {
            return Err(InitError::InvalidMap);
        }
        let bitmap = &mut bitmap[..capacity.div_ceil(WORD_BITS)];
        bitmap.fill(0);
        if capacity % WORD_BITS != 0 {
            bitmap[capacity / WORD_BITS] = u64::MAX << (capacity % WORD_BITS);
        }
        Ok(FrameAllocator {
            extents: &extent_storage[..used_extents],
            bitmap,
            capacity,
            available: capacity,
            first_word: 0,
        })
    }
}

pub struct FrameAllocator<'a> {
    extents: &'a [Extent],
    bitmap: &'a mut [u64],
    capacity: usize,
    available: usize,
    first_word: usize,
}

impl FrameAllocator<'_> {
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn available(&self) -> usize {
        self.available
    }

    pub fn allocate(&mut self) -> Option<u64> {
        let (frame, word) = self.allocate_from(self.first_word * WORD_BITS)?;
        // All preceding words were full. A free operation can move the hint back.
        self.first_word = word;
        Some(frame)
    }

    /// Finds an aligned free frame whose base is at least the given byte address.
    pub fn allocate_at_or_above(&mut self, minimum: u64) -> Option<u64> {
        let minimum = minimum.div_ceil(FRAME_BYTES).checked_mul(FRAME_BYTES)?;
        let extent = self
            .extents
            .get(self.extents.partition_point(|range| range.end <= minimum))?;
        let start = extent.index + (minimum.saturating_sub(extent.first) / FRAME_BYTES) as usize;
        self.allocate_from(start).map(|(frame, _)| frame)
    }

    /// The owner must retire all mappings and references before returning a frame.
    pub fn free(&mut self, frame: u64) -> Result<(), FreeError> {
        let (word, bit) = self.slot(frame)?;
        if self.bitmap[word] & bit == 0 {
            return Err(FreeError::AlreadyFree);
        }
        self.bitmap[word] &= !bit;
        self.first_word = self.first_word.min(word);
        self.available += 1;
        Ok(())
    }

    fn allocate_from(&mut self, start: usize) -> Option<(u64, usize)> {
        if self.available == 0 || start >= self.capacity {
            return None;
        }
        let first_word = start / WORD_BITS;
        let mut mask = u64::MAX << (start % WORD_BITS);
        for (word, bits) in self.bitmap.iter_mut().enumerate().skip(first_word) {
            let free_bits = !*bits & mask;
            if free_bits != 0 {
                let bit = free_bits.trailing_zeros() as usize;
                *bits |= 1 << bit;
                self.available -= 1;
                let index = word * WORD_BITS + bit;
                let extent =
                    &self.extents[self.extents.partition_point(|range| range.index <= index) - 1];
                return Some((
                    extent.first + (index - extent.index) as u64 * FRAME_BYTES,
                    word,
                ));
            }
            mask = u64::MAX;
        }
        None
    }

    fn slot(&self, frame: u64) -> Result<(usize, u64), FreeError> {
        if !frame.is_multiple_of(FRAME_BYTES) {
            return Err(FreeError::Unaligned);
        }
        let extent = self
            .extents
            .get(self.extents.partition_point(|range| range.end <= frame))
            .filter(|range| range.first <= frame)
            .ok_or(FreeError::Unmanaged)?;
        let index = extent.index + ((frame - extent.first) / FRAME_BYTES) as usize;
        Ok((index / WORD_BITS, 1 << (index % WORD_BITS)))
    }
}

#[cfg(test)]
mod tests;
