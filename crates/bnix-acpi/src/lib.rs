#![no_std]
#![forbid(unsafe_code)]

//! Bounded ACPI firmware table decoding. Callers control physical mappings.

mod madt;

pub use madt::{InterruptController, MAX_MADT_RECORDS, Madt, routing};

pub const MAX_RSDP_BYTES: usize = 4096;
pub const SDT_HEADER_BYTES: usize = 36;
pub const MAX_SDT_BYTES: usize = 1024 * 1024;
pub const MAX_ROOT_ENTRIES: usize = 256;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Truncated,
    Signature,
    Length,
    Checksum,
    Revision,
    Address,
    Duplicate,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Root {
    Rsdt(u32),
    Xsdt(u64),
}

/// Decode a boot-provided RSDP and prefer a nonzero XSDT address.
pub fn root_pointer(bytes: &[u8]) -> Result<Root, Error> {
    let legacy = bytes.get(..20).ok_or(Error::Truncated)?;
    if &legacy[..8] != b"RSD PTR " {
        return Err(Error::Signature);
    }
    checksum(legacy)?;
    let rsdt = read_u32(&legacy[16..20]);
    match legacy[15] {
        0 => {}
        1 => return Err(Error::Revision),
        _ => {
            let header = bytes.get(..36).ok_or(Error::Truncated)?;
            let length = read_u32(&header[20..24]) as usize;
            if !(36..=MAX_RSDP_BYTES).contains(&length) {
                return Err(Error::Length);
            }
            let extended = bytes.get(..length).ok_or(Error::Truncated)?;
            checksum(extended)?;
            let xsdt = read_u64(&extended[24..32]);
            if xsdt != 0 {
                return Ok(Root::Xsdt(xsdt));
            }
        }
    }
    if rsdt == 0 {
        return Err(Error::Address);
    }
    Ok(Root::Rsdt(rsdt))
}

/// Bound the declared table size before mapping or copying its body.
pub fn sdt_length(header: &[u8]) -> Result<usize, Error> {
    let header = header.get(..SDT_HEADER_BYTES).ok_or(Error::Truncated)?;
    let length = read_u32(&header[4..8]) as usize;
    if !(SDT_HEADER_BYTES..=MAX_SDT_BYTES).contains(&length) {
        return Err(Error::Length);
    }
    Ok(length)
}

#[derive(Clone, Copy, Debug)]
pub struct Table<'a> {
    bytes: &'a [u8],
}

impl<'a> Table<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        let length = sdt_length(bytes)?;
        let bytes = bytes.get(..length).ok_or(Error::Truncated)?;
        checksum(bytes)?;
        Ok(Self { bytes })
    }

    pub fn signature(self) -> [u8; 4] {
        self.bytes[..4].try_into().unwrap()
    }

    pub fn body(self) -> &'a [u8] {
        &self.bytes[SDT_HEADER_BYTES..]
    }

    pub fn root_entries(self, root: Root) -> Result<impl Iterator<Item = u64> + 'a, Error> {
        let (signature, width) = match root {
            Root::Rsdt(_) => (*b"RSDT", 4),
            Root::Xsdt(_) => (*b"XSDT", 8),
        };
        if self.signature() != signature {
            return Err(Error::Signature);
        }
        let body = self.body();
        if !body.len().is_multiple_of(width) || body.len() / width > MAX_ROOT_ENTRIES {
            return Err(Error::Length);
        }
        let entries = body.chunks_exact(width).map(move |bytes| {
            if width == 4 {
                u64::from(read_u32(bytes))
            } else {
                read_u64(bytes)
            }
        });
        if entries.clone().any(|address| address == 0) {
            return Err(Error::Address);
        }
        Ok(entries)
    }
}

fn checksum(bytes: &[u8]) -> Result<(), Error> {
    if bytes.iter().copied().fold(0u8, u8::wrapping_add) != 0 {
        return Err(Error::Checksum);
    }
    Ok(())
}

fn read_u32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes.try_into().unwrap())
}

fn read_u64(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes.try_into().unwrap())
}

#[cfg(test)]
mod tests;
