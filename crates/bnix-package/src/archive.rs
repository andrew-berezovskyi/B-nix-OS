//! Read and encode provisional, uncompressed package archives in memory.

use crate::{
    MAX_BYTES, MAX_PACKAGE_BYTES, Manifest,
    payload::{self, StagedFile},
};

const MAGIC: &[u8; 8] = b"BNIXPKGA";
const VERSION: u8 = 1;
pub const HEADER_BYTES: usize = 13;
const MAX_ARCHIVE_BYTES: usize = HEADER_BYTES + MAX_BYTES + MAX_PACKAGE_BYTES as usize;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Size,
    TruncatedHeader,
    Header,
    Version,
    ManifestLength,
    TruncatedManifest,
    Manifest(crate::Error),
    PayloadLength,
    TruncatedPayload { index: usize },
    TrailingBytes,
    StageCapacity { needed: usize },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EncodeError<'a> {
    Manifest(crate::Error),
    Payload(payload::Error<'a>),
    Size,
    OutputCapacity { needed: usize },
}

/// Encode the exact original manifest and its canonically ordered staged files.
/// The caller supplies the trusted SHA-256 provider. On error the entire output
/// remains untouched. On success only the returned prefix contains the archive.
pub fn encode<'a>(
    original_manifest: &'a [u8],
    staged: &[StagedFile<'a>],
    output: &mut [u8],
    sha256: impl FnMut(&[u8]) -> [u8; 32],
) -> Result<usize, EncodeError<'a>> {
    let manifest = Manifest::parse(original_manifest).map_err(EncodeError::Manifest)?;
    let verified = payload::verify(&manifest, staged, sha256).map_err(EncodeError::Payload)?;
    let manifest_length = u32::try_from(original_manifest.len()).map_err(|_| EncodeError::Size)?;
    let length = verified
        .files()
        .try_fold(HEADER_BYTES + original_manifest.len(), |total, file| {
            total.checked_add(file.bytes().len())
        })
        .filter(|&length| length <= MAX_ARCHIVE_BYTES)
        .ok_or(EncodeError::Size)?;
    let frame = output
        .get_mut(..length)
        .ok_or(EncodeError::OutputCapacity { needed: length })?;

    let (header, remainder) = frame.split_at_mut(HEADER_BYTES);
    header[..8].copy_from_slice(MAGIC);
    header[8] = VERSION;
    header[9..].copy_from_slice(&manifest_length.to_le_bytes());
    let (manifest_bytes, mut remaining) = remainder.split_at_mut(original_manifest.len());
    manifest_bytes.copy_from_slice(original_manifest);
    for file in verified.files() {
        let (destination, tail) = remaining.split_at_mut(file.bytes().len());
        destination.copy_from_slice(file.bytes());
        remaining = tail;
    }
    Ok(length)
}

#[derive(Debug)]
pub struct Archive<'a> {
    original_manifest: &'a [u8],
    manifest: Manifest<'a>,
    payload: &'a [u8],
    file_count: usize,
}

impl<'a> Archive<'a> {
    /// Check the complete wire layout before exposing any payload slices.
    /// Structural validity does not authenticate the archive or its manifest.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        if bytes.len() > MAX_ARCHIVE_BYTES {
            return Err(Error::Size);
        }
        let (header, remainder) = bytes
            .split_at_checked(HEADER_BYTES)
            .ok_or(Error::TruncatedHeader)?;
        if &header[..8] != MAGIC {
            return Err(Error::Header);
        }
        if header[8] != VERSION {
            return Err(Error::Version);
        }
        let manifest_length = u32::from_le_bytes([header[9], header[10], header[11], header[12]]);
        let manifest_length =
            usize::try_from(manifest_length).map_err(|_| Error::ManifestLength)?;
        if !(1..=MAX_BYTES).contains(&manifest_length) {
            return Err(Error::ManifestLength);
        }

        let (original_manifest, payload) = remainder
            .split_at_checked(manifest_length)
            .ok_or(Error::TruncatedManifest)?;
        let manifest = Manifest::parse(original_manifest).map_err(Error::Manifest)?;

        let mut file_count = 0;
        let mut remaining = payload;
        for file in manifest.files() {
            let length = usize::try_from(file.bytes).map_err(|_| Error::PayloadLength)?;
            remaining = remaining
                .get(length..)
                .ok_or(Error::TruncatedPayload { index: file_count })?;
            file_count += 1;
        }
        if !remaining.is_empty() {
            return Err(Error::TrailingBytes);
        }
        Ok(Self {
            original_manifest,
            manifest,
            payload,
            file_count,
        })
    }

    pub const fn original_manifest(&self) -> &'a [u8] {
        self.original_manifest
    }

    pub const fn manifest(&self) -> &Manifest<'a> {
        &self.manifest
    }

    pub fn files(&self) -> impl Iterator<Item = StagedFile<'a>> + '_ {
        self.manifest.files().scan(self.payload, |remaining, file| {
            // Parsing checked each length and the exact remaining payload.
            let (bytes, rest) = remaining.split_at(file.bytes as usize);
            *remaining = rest;
            Some(StagedFile {
                path: file.path,
                bytes,
            })
        })
    }

    /// Use caller-owned scratch to pass an exact borrowed file list to
    /// `payload::verify`. Too little scratch leaves the output untouched.
    pub fn stage<'out>(
        &self,
        output: &'out mut [StagedFile<'a>],
    ) -> Result<&'out [StagedFile<'a>], Error> {
        let output = output
            .get_mut(..self.file_count)
            .ok_or(Error::StageCapacity {
                needed: self.file_count,
            })?;
        for (destination, file) in output.iter_mut().zip(self.files()) {
            *destination = file;
        }
        Ok(output)
    }
}

#[cfg(test)]
mod tests;
