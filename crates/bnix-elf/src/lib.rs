#![no_std]

//! Validates the static executable subset of ELF64 used by B-nix.

use core::ops::Range;

pub const PAGE: u64 = 4096;
const ELF_HEADER: usize = 64;
const PROGRAM_HEADER: usize = 56;
const MAX_HEADERS: usize = 64;
const MAX_PAGES: u64 = 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Header,
    HeaderTable,
    Unsupported,
    FileRange,
    Address,
    Alignment,
    Permissions,
    Overlap,
    Entry,
    Limit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Segment<'file> {
    pub start: u64,
    pub memory_bytes: u64,
    pub bytes: &'file [u8],
    pub writable: bool,
    pub executable: bool,
}

impl Segment<'_> {
    pub fn pages(self) -> Range<u64> {
        let start = self.start & !(PAGE - 1);
        let end = (self.start + self.memory_bytes).next_multiple_of(PAGE);
        start..end
    }
}

pub struct Image<'file> {
    entry: u64,
    segments: [Option<Segment<'file>>; MAX_HEADERS],
}

impl<'file> Image<'file> {
    /// Validate the whole image before the loader allocates any process frame.
    /// `user_end` is the aligned exclusive limit below the stack reservation.
    pub fn parse(file: &'file [u8], user_end: u64) -> Result<Self, Error> {
        let header = file.get(..ELF_HEADER).ok_or(Error::Header)?;
        if header[..7] != *b"\x7fELF\x02\x01\x01"
            || u16_at(header, 16) != 2
            || u16_at(header, 18) != 62
            || u32_at(header, 20) != 1
            || u16_at(header, 52) as usize != ELF_HEADER
        {
            return Err(Error::Header);
        }
        let sections = u16_at(header, 60);
        let section_offset = u64_at(header, 40);
        let section_names = u16_at(header, 62);
        if section_offset == 0 {
            if sections != 0 || section_names != 0 {
                return Err(Error::HeaderTable);
            }
        } else {
            if sections == 0 || section_names >= sections || u16_at(header, 58) != 64 {
                return Err(Error::HeaderTable);
            }
            table(file, section_offset, usize::from(sections) * 64)?;
        }
        let count = usize::from(u16_at(header, 56));
        if count == 0 || count > MAX_HEADERS || usize::from(u16_at(header, 54)) != PROGRAM_HEADER {
            return Err(Error::HeaderTable);
        }
        let programs = table(file, u64_at(header, 32), count * PROGRAM_HEADER)?;
        let mut image = Self {
            entry: u64_at(header, 24),
            segments: [None; MAX_HEADERS],
        };
        let mut pages = 0;
        let mut executable_entry = false;
        for (index, program) in programs.chunks_exact(PROGRAM_HEADER).enumerate() {
            let Some(segment) = load_segment(file, program, user_end)? else {
                continue;
            };
            let range = segment.pages();
            if image.segments().any(|old| {
                let earlier = old.pages();
                range.start < earlier.end && earlier.start < range.end
            }) {
                return Err(Error::Overlap);
            }
            pages += (range.end - range.start) / PAGE;
            if pages > MAX_PAGES {
                return Err(Error::Limit);
            }
            executable_entry |= segment.executable
                && (segment.start..segment.start + segment.bytes.len() as u64)
                    .contains(&image.entry);
            image.segments[index] = Some(segment);
        }
        if !executable_entry {
            return Err(Error::Entry);
        }
        Ok(image)
    }

    pub fn entry(&self) -> u64 {
        self.entry
    }

    pub fn segments(&self) -> impl Iterator<Item = Segment<'file>> + '_ {
        self.segments.iter().flatten().copied()
    }
}

fn table(file: &[u8], offset: u64, size: usize) -> Result<&[u8], Error> {
    let offset = usize::try_from(offset).map_err(|_| Error::HeaderTable)?;
    if offset < ELF_HEADER {
        return Err(Error::HeaderTable);
    }
    file.get(offset..offset.checked_add(size).ok_or(Error::HeaderTable)?)
        .ok_or(Error::HeaderTable)
}

fn load_segment<'file>(
    file: &'file [u8],
    header: &[u8],
    user_end: u64,
) -> Result<Option<Segment<'file>>, Error> {
    let flags = u32_at(header, 4);
    match u32_at(header, 0) {
        1 => {}
        0 | 4 | 6 => return Ok(None), // NULL, NOTE, PHDR are unused by this ABI.
        0x6474_e551 if flags & 1 == 0 => return Ok(None), // GNU_STACK, NX only.
        0x6474_e551 => return Err(Error::Permissions),
        _ => return Err(Error::Unsupported),
    }
    let offset = u64_at(header, 8);
    let start = u64_at(header, 16);
    let file_bytes = u64_at(header, 32);
    let memory_bytes = u64_at(header, 40);
    let align = u64_at(header, 48);
    if file_bytes > memory_bytes {
        return Err(Error::FileRange);
    }
    if memory_bytes == 0 {
        return Ok(None);
    }
    let end = start.checked_add(memory_bytes).ok_or(Error::Address)?;
    if start < PAGE || end > user_end || !user_end.is_multiple_of(PAGE) || user_end > 1 << 47 {
        return Err(Error::Address);
    }
    if offset % PAGE != start % PAGE
        || (align > 1 && (!align.is_power_of_two() || offset % align != start % align))
    {
        return Err(Error::Alignment);
    }
    if !matches!(flags, 4..=6) {
        return Err(Error::Permissions);
    }
    let file_end = offset.checked_add(file_bytes).ok_or(Error::FileRange)?;
    let first = usize::try_from(offset).map_err(|_| Error::FileRange)?;
    let last = usize::try_from(file_end).map_err(|_| Error::FileRange)?;
    let bytes = file.get(first..last).ok_or(Error::FileRange)?;
    Ok(Some(Segment {
        start,
        memory_bytes,
        bytes,
        writable: flags & 2 != 0,
        executable: flags & 1 != 0,
    }))
}

fn u16_at(header: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes(header[offset..offset + 2].try_into().unwrap())
}

fn u32_at(header: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(header[offset..offset + 4].try_into().unwrap())
}

fn u64_at(header: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(header[offset..offset + 8].try_into().unwrap())
}

#[cfg(test)]
mod tests;
