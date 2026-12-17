//! Verify exact staged package bytes against a trusted manifest.

use crate::{File, FileKind, MAX_FILES, Manifest, path};

/// A logical package path and its complete staged bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StagedFile<'a> {
    pub path: &'a str,
    pub bytes: &'a [u8],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error<'a> {
    Limit,
    InvalidPath { path: &'a str },
    Order { path: &'a str },
    Missing { path: &'a str },
    Unexpected { path: &'a str },
    Length { path: &'a str },
    Digest { path: &'a str },
}

pub struct VerifiedPayload<'a> {
    manifest: &'a Manifest<'a>,
    staged: &'a [StagedFile<'a>],
}

/// Retains the exact bytes checked by the digest provider.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VerifiedFile<'a> {
    metadata: File<'a>,
    bytes: &'a [u8],
}

impl<'a> VerifiedFile<'a> {
    pub const fn path(self) -> &'a str {
        self.metadata.path
    }
    pub const fn kind(self) -> FileKind {
        self.metadata.kind
    }
    pub const fn bytes(self) -> &'a [u8] {
        self.bytes
    }
}

impl<'a> VerifiedPayload<'a> {
    pub const fn manifest(&self) -> &'a Manifest<'a> {
        self.manifest
    }

    pub fn files(&self) -> impl Iterator<Item = VerifiedFile<'a>> + '_ {
        self.manifest
            .files()
            .zip(self.staged)
            .map(|(metadata, staged)| VerifiedFile {
                metadata,
                bytes: staged.bytes,
            })
    }

    pub fn entry(&self) -> Option<VerifiedFile<'a>> {
        let entry = self.manifest.entry?;
        self.files()
            .find(|file| file.path() == entry && file.kind() == FileKind::Executable)
    }
}

/// Verify a strictly path-sorted staged snapshot with a trusted SHA-256 provider.
/// The caller authenticates the manifest and seals the staged bytes and their
/// backing storage for the full verification and use lifetime.
pub fn verify<'a, 'data: 'a>(
    manifest: &'a Manifest<'data>,
    staged: &'a [StagedFile<'data>],
    mut sha256: impl FnMut(&[u8]) -> [u8; 32],
) -> Result<VerifiedPayload<'a>, Error<'data>> {
    if staged.len() > MAX_FILES {
        return Err(Error::Limit);
    }
    let mut previous = "";
    for file in staged {
        if !path(file.path) {
            return Err(Error::InvalidPath { path: file.path });
        }
        if file.path <= previous {
            return Err(Error::Order { path: file.path });
        }
        previous = file.path;
    }

    let mut expected = manifest.files();
    for file in staged {
        let declared = expected
            .next()
            .ok_or(Error::Unexpected { path: file.path })?;
        if file.path < declared.path {
            return Err(Error::Unexpected { path: file.path });
        }
        if file.path > declared.path {
            return Err(Error::Missing {
                path: declared.path,
            });
        }
        if u64::try_from(file.bytes.len()).ok() != Some(declared.bytes) {
            return Err(Error::Length { path: file.path });
        }
    }
    if let Some(declared) = expected.next() {
        return Err(Error::Missing {
            path: declared.path,
        });
    }

    for (declared, file) in manifest.files().zip(staged) {
        if !matches_digest(&sha256(file.bytes), declared.sha256) {
            return Err(Error::Digest { path: file.path });
        }
    }
    Ok(VerifiedPayload { manifest, staged })
}

pub(crate) fn matches_digest(actual: &[u8; 32], expected: &str) -> bool {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    actual
        .iter()
        .flat_map(|byte| [HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 15)]])
        .eq(expected.bytes())
}

#[cfg(test)]
mod tests;
