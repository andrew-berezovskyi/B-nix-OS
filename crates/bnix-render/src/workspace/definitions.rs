//! Canonical workspace definitions for a fresh, empty compositor session.

use super::{MAX_WORKSPACE_NAME_BYTES, MAX_WORKSPACES, Workspaces};

const MAGIC: [u8; 4] = *b"BNWS";
const VERSION: u8 = 1;
const HEADER_LEN: usize = 8;

/// Maximum record size for eight workspace names of 64 UTF-8 bytes each.
pub const MAX_WORKSPACE_DEFINITIONS_BYTES: usize =
    HEADER_LEN + MAX_WORKSPACES * (1 + MAX_WORKSPACE_NAME_BYTES);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DefinitionsError {
    OutputTooSmall,
    Truncated,
    Magic,
    Version,
    Reserved,
    Count,
    ActiveOrdinal,
    Name,
    TrailingBytes,
}

impl Workspaces {
    /// Write the canonical v1 record and return its length.
    ///
    /// The header is the four bytes BNWS, a version byte of 1, workspace
    /// count, zero-based active ordinal, and a zero reserved byte. Each
    /// workspace contributes one byte of name length and its exact UTF-8
    /// bytes, in display order. Length zero delegates naming to the caller.
    /// Session IDs, windows, focus and app state are outside the record.
    ///
    /// A short destination is left untouched. An oversized destination
    /// retains all bytes after the returned length.
    pub fn encode_definitions(&self, destination: &mut [u8]) -> Result<usize, DefinitionsError> {
        let workspaces = &self.workspaces[..self.count];
        let required = HEADER_LEN
            + workspaces
                .iter()
                .map(|workspace| 1 + workspace.name_len)
                .sum::<usize>();
        if destination.len() < required {
            return Err(DefinitionsError::OutputTooSmall);
        }
        destination[..4].copy_from_slice(&MAGIC);
        destination[4..HEADER_LEN].copy_from_slice(&[
            VERSION,
            self.count as u8,
            self.active as u8,
            0,
        ]);
        let mut offset = HEADER_LEN;
        for workspace in workspaces {
            destination[offset] = workspace.name_len as u8;
            offset += 1;
            let end = offset + workspace.name_len;
            destination[offset..end].copy_from_slice(&workspace.name[..workspace.name_len]);
            offset = end;
        }
        Ok(required)
    }

    /// Load one exact record in a new empty session. IDs are assigned locally
    /// in the restored order. A failed load returns no session.
    pub fn from_definitions(record: &[u8]) -> Result<Self, DefinitionsError> {
        let (header, mut payload) = record
            .split_first_chunk::<HEADER_LEN>()
            .ok_or(DefinitionsError::Truncated)?;
        if header[..4] != MAGIC {
            return Err(DefinitionsError::Magic);
        }
        let [_, _, _, _, version, count, active, reserved] = *header;
        if version != VERSION {
            return Err(DefinitionsError::Version);
        }
        if reserved != 0 {
            return Err(DefinitionsError::Reserved);
        }
        let count = usize::from(count);
        if !(1..=MAX_WORKSPACES).contains(&count) {
            return Err(DefinitionsError::Count);
        }
        let active = usize::from(active);
        if active >= count {
            return Err(DefinitionsError::ActiveOrdinal);
        }

        let mut result = Self::new();
        for _ in 1..count {
            result.create().expect("validated count in a new session");
        }
        for index in 0..count {
            let (&length, rest) = payload.split_first().ok_or(DefinitionsError::Truncated)?;
            let length = usize::from(length);
            if length > MAX_WORKSPACE_NAME_BYTES {
                return Err(DefinitionsError::Name);
            }
            let (bytes, remainder) = rest
                .split_at_checked(length)
                .ok_or(DefinitionsError::Truncated)?;
            if !bytes.is_empty() {
                let name = core::str::from_utf8(bytes).map_err(|_| DefinitionsError::Name)?;
                result
                    .rename(result.workspaces[index].id, Some(name))
                    .map_err(|_| DefinitionsError::Name)?;
            }
            payload = remainder;
        }
        if !payload.is_empty() {
            return Err(DefinitionsError::TrailingBytes);
        }
        result.active = active;
        Ok(result)
    }
}
