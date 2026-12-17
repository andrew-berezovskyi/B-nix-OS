//! Decode EFI copy inventory measured by the host prepared-media verifier.
//!
//! The fixed wire format carries installer fixture evidence. Trust in its
//! provenance and binding to immutable source bytes remain provider duties.

pub mod dispatch;

use core::num::NonZeroU64;

use crate::inventory::{Component, FileSpec};

const HEADER_BYTES: usize = 16;
const ENTRY_BYTES: usize = 48;
const MAX_ESP_BYTES: u64 = 64 * 1024 * 1024;
const HEADER: &[u8; HEADER_BYTES] = b"BNIXEFIV\x01\0\0\0\0\0\0\0";

/// Entry IDs are the one-based positions in this fixed EFI copy order.
pub const PATHS: [&str; 4] = [
    "EFI/BOOT/BOOTX64.EFI",
    "boot/limine/limine.conf",
    "boot/bnix-kernel",
    "boot/initramfs.bnix",
];
pub const REPORT_BYTES: usize = HEADER_BYTES + PATHS.len() * ENTRY_BYTES;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Size,
    Format,
    Order,
    Length,
}

pub fn decode(report: &[u8]) -> Result<[FileSpec; PATHS.len()], Error> {
    let bytes: &[u8; REPORT_BYTES] = report.try_into().map_err(|_| Error::Size)?;
    if &bytes[..HEADER_BYTES] != HEADER {
        return Err(Error::Format);
    }
    let mut files = [FileSpec {
        id: NonZeroU64::MIN,
        component: Component::Base,
        bytes: 0,
        sha256: [0; 32],
    }; PATHS.len()];
    let mut remaining = MAX_ESP_BYTES;
    for (index, entry) in bytes[HEADER_BYTES..].chunks_exact(ENTRY_BYTES).enumerate() {
        let id = u64::from_le_bytes(entry[..8].try_into().map_err(|_| Error::Size)?);
        let id = NonZeroU64::new(id).ok_or(Error::Order)?;
        if id.get() != index as u64 + 1 {
            return Err(Error::Order);
        }
        let length = u64::from_le_bytes(entry[8..16].try_into().map_err(|_| Error::Size)?);
        if length == 0 || length > remaining {
            return Err(Error::Length);
        }
        remaining -= length;
        files[index] = FileSpec {
            id,
            component: Component::Base,
            bytes: length,
            sha256: entry[16..].try_into().map_err(|_| Error::Size)?,
        };
    }
    Ok(files)
}

#[cfg(test)]
mod tests;
