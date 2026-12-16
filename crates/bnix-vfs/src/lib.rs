//! Process-local descriptors with independently checked read cursors.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(feature = "initramfs")]
pub mod initramfs;

/// A handle granted by a filesystem after lookup and access checks.
pub trait ReadFile {
    type Error;

    fn length(&mut self) -> Result<u64, Self::Error>;

    /// Return the number of initialized bytes in `output`, or an error.
    /// On error, callers must discard all bytes in `output`.
    fn read_at(&mut self, offset: u64, output: &mut [u8]) -> Result<usize, Self::Error>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Seek {
    Absolute(u64),
    Current(i64),
    End(i64),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error<E> {
    InvalidDescriptor,
    OffsetOutOfRange,
    InvalidTransfer,
    Filesystem(E),
}

struct OpenFile<F> {
    file: F,
    offset: u64,
}

/// Each process owns a separate table. Descriptor numbers are small indices
/// interpreted only within the calling process's table. A successful insert
/// transfers the handle to the table, and a full table returns it to the caller.
pub struct Descriptors<F, const CAPACITY: usize> {
    open: [Option<OpenFile<F>>; CAPACITY],
}

impl<F, const CAPACITY: usize> Descriptors<F, CAPACITY> {
    pub const fn new() -> Self {
        Self {
            open: [const { None }; CAPACITY],
        }
    }

    pub fn insert(&mut self, file: F) -> Result<usize, F> {
        let Some(index) = self.open.iter().position(Option::is_none) else {
            return Err(file);
        };
        self.open[index] = Some(OpenFile { file, offset: 0 });
        Ok(index)
    }

    /// Remove one entry and return its handle for filesystem-specific release.
    pub fn close(&mut self, descriptor: usize) -> Option<F> {
        self.open
            .get_mut(descriptor)?
            .take()
            .map(|entry| entry.file)
    }
}

impl<F: ReadFile, const CAPACITY: usize> Descriptors<F, CAPACITY> {
    /// Discard `output` on every error. A backend may have written a prefix
    /// before returning an error or an invalid transfer count.
    pub fn read(&mut self, descriptor: usize, output: &mut [u8]) -> Result<usize, Error<F::Error>> {
        let entry = self.entry(descriptor)?;
        if output.is_empty() {
            return Ok(0);
        }
        let length = entry.file.length().map_err(Error::Filesystem)?;
        let remaining = length.saturating_sub(entry.offset);
        let count = output
            .len()
            .min(usize::try_from(remaining).unwrap_or(usize::MAX));
        if count == 0 {
            return Ok(0);
        }
        let transferred = entry
            .file
            .read_at(entry.offset, &mut output[..count])
            .map_err(Error::Filesystem)?;
        if transferred > count {
            return Err(Error::InvalidTransfer);
        }
        // The requested region was clamped to `length`, so this cannot wrap.
        entry.offset += transferred as u64;
        Ok(transferred)
    }

    pub fn seek(&mut self, descriptor: usize, seek: Seek) -> Result<u64, Error<F::Error>> {
        let entry = self.entry(descriptor)?;
        let offset = match seek {
            Seek::Absolute(offset) => Some(offset),
            Seek::Current(delta) => entry.offset.checked_add_signed(delta),
            Seek::End(delta) => entry
                .file
                .length()
                .map_err(Error::Filesystem)?
                .checked_add_signed(delta),
        }
        .ok_or(Error::OffsetOutOfRange)?;
        entry.offset = offset;
        Ok(offset)
    }

    fn entry(&mut self, descriptor: usize) -> Result<&mut OpenFile<F>, Error<F::Error>> {
        self.open
            .get_mut(descriptor)
            .and_then(Option::as_mut)
            .ok_or(Error::InvalidDescriptor)
    }
}

impl<F, const CAPACITY: usize> Default for Descriptors<F, CAPACITY> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
