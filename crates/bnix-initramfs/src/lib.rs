#![no_std]

//! B-nix boot archive v1. See docs/DECISIONS.md for the wire format.

pub const MAGIC: &[u8; 8] = b"BNIXRAM1";
pub const MAX_BYTES: usize = 4 * 1024 * 1024;
const MAX_FILES: usize = 128;
const MAX_PATH_BYTES: usize = 255;
const HEADER_BYTES: usize = MAGIC.len() + 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Size,
    Header,
    Checksum,
    Count,
    Truncated,
    Reserved,
    Path,
    Order,
    Trailing,
}

pub struct Archive<'a> {
    records: &'a [u8],
}

impl<'a> Archive<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        if !(HEADER_BYTES + 4..=MAX_BYTES).contains(&bytes.len()) {
            return Err(Error::Size);
        }
        let (body, checksum) = bytes.split_at(bytes.len() - 4);
        let (magic, count) = body[..HEADER_BYTES].split_at(MAGIC.len());
        if magic != MAGIC {
            return Err(Error::Header);
        }
        let count = u32::from_le_bytes(count.try_into().unwrap()) as usize;
        if !(1..=MAX_FILES).contains(&count) {
            return Err(Error::Count);
        }
        if crc32(body) != u32::from_le_bytes(checksum.try_into().unwrap()) {
            return Err(Error::Checksum);
        }
        let mut records = &body[HEADER_BYTES..];
        let mut paths = [&[][..]; MAX_FILES];
        for index in 0..count {
            let (path, _) = next_record(&mut records)?;
            if index > 0 && path <= paths[index - 1] {
                return Err(Error::Order);
            }
            if path.is_empty()
                || path.len() > MAX_PATH_BYTES
                || path.split(|&byte| byte == b'/').any(|part| {
                    part.is_empty()
                        || part == b"."
                        || part == b".."
                        || !part.iter().all(|byte| {
                            byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-')
                        })
                })
                || path.iter().enumerate().any(|(len, &byte)| {
                    byte == b'/' && paths[..index].binary_search(&&path[..len]).is_ok()
                })
            {
                return Err(Error::Path);
            }
            paths[index] = path;
        }
        if !records.is_empty() {
            return Err(Error::Trailing);
        }
        Ok(Self {
            records: &body[HEADER_BYTES..],
        })
    }

    /// Look up a canonical absolute path and borrow its immutable file bytes.
    pub fn file(&self, absolute_path: &str) -> Option<&'a [u8]> {
        let wanted = absolute_path.as_bytes().strip_prefix(b"/")?;
        let mut records = self.records;
        while !records.is_empty() {
            let (path, data) = next_record(&mut records).expect("validated immutable archive");
            match path.cmp(wanted) {
                core::cmp::Ordering::Less => (),
                core::cmp::Ordering::Equal => return Some(data),
                core::cmp::Ordering::Greater => break,
            }
        }
        None
    }
}

fn next_record<'a>(records: &mut &'a [u8]) -> Result<(&'a [u8], &'a [u8]), Error> {
    let (header, body) = records.split_at_checked(8).ok_or(Error::Truncated)?;
    let path_len = u16::from_le_bytes(header[..2].try_into().unwrap()) as usize;
    if header[2..4] != [0, 0] {
        return Err(Error::Reserved);
    }
    let file_len = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
    let (path, body) = body.split_at_checked(path_len).ok_or(Error::Truncated)?;
    let (file, tail) = body.split_at_checked(file_len).ok_or(Error::Truncated)?;
    *records = tail;
    Ok((path, file))
}

/// CRC-32/ISO-HDLC for detecting accidental archive corruption.
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

#[cfg(test)]
mod tests;
