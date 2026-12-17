//! Versioned, nonsecret first-run preferences for a future durable settings provider.
//!
//! The caller obtains the installation identity from trusted local state. The
//! record checks framing and identity. The storage provider owns authentication,
//! rollback protection, and durable compare-and-replace. Account setup and
//! session startup have separate state.

pub mod confirmation;

use core::num::{NonZeroU64, NonZeroU128};

use crate::{Keyboard, Locale};

const MAGIC: &[u8; 8] = b"BNIXFRST";
const VERSION: u8 = 1;
pub const RECORD_BYTES: usize = 40;

/// Installation identity supplied by the trusted first-run settings service.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InstallationId(NonZeroU128);

impl InstallationId {
    pub const fn new(identity: NonZeroU128) -> Self {
        Self(identity)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Preferences {
    pub locale: Option<Locale>,
    pub keyboard: Option<Keyboard>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Size,
    Format,
    WrongInstallation,
    Revision,
    Preference,
    EmptyDraft,
}

/// A validated first-run draft, including explicitly chosen preferences only.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Draft {
    installation: InstallationId,
    revision: NonZeroU64,
    preferences: Preferences,
}

impl Draft {
    pub const fn preferences(self) -> Preferences {
        self.preferences
    }

    pub const fn revision(self) -> NonZeroU64 {
        self.revision
    }

    /// Canonical v1: eight magic bytes, version, locale, keyboard, five zero
    /// bytes, then little-endian 128-bit installation ID and 64-bit revision.
    pub fn encode(self) -> [u8; RECORD_BYTES] {
        let mut bytes = [0; RECORD_BYTES];
        bytes[..8].copy_from_slice(MAGIC);
        bytes[8] = VERSION;
        bytes[9] = match self.preferences.locale {
            None => 0,
            Some(Locale::English) => 1,
            Some(Locale::Ukrainian) => 2,
        };
        bytes[10] = match self.preferences.keyboard {
            None => 0,
            Some(Keyboard::Us) => 1,
            Some(Keyboard::Ukrainian) => 2,
        };
        bytes[16..32].copy_from_slice(&self.installation.0.get().to_le_bytes());
        bytes[32..40].copy_from_slice(&self.revision.get().to_le_bytes());
        bytes
    }

    pub fn decode(bytes: &[u8], installation: InstallationId) -> Result<Self, Error> {
        let bytes: &[u8; RECORD_BYTES] = bytes.try_into().map_err(|_| Error::Size)?;
        if &bytes[..8] != MAGIC || bytes[8] != VERSION || bytes[11..16] != [0; 5] {
            return Err(Error::Format);
        }
        let identity = <[u8; 16]>::try_from(&bytes[16..32]).map_err(|_| Error::Size)?;
        if u128::from_le_bytes(identity) != installation.0.get() {
            return Err(Error::WrongInstallation);
        }
        let revision = <[u8; 8]>::try_from(&bytes[32..40]).map_err(|_| Error::Size)?;
        let revision = NonZeroU64::new(u64::from_le_bytes(revision)).ok_or(Error::Revision)?;
        let preferences = Preferences {
            locale: match bytes[9] {
                0 => None,
                1 => Some(Locale::English),
                2 => Some(Locale::Ukrainian),
                _ => return Err(Error::Preference),
            },
            keyboard: match bytes[10] {
                0 => None,
                1 => Some(Keyboard::Us),
                2 => Some(Keyboard::Ukrainian),
                _ => return Err(Error::Preference),
            },
        };
        Self::new(installation, revision, preferences)
    }

    fn new(
        installation: InstallationId,
        revision: NonZeroU64,
        preferences: Preferences,
    ) -> Result<Self, Error> {
        if preferences.locale.is_none() && preferences.keyboard.is_none() {
            return Err(Error::EmptyDraft);
        }
        Ok(Self {
            installation,
            revision,
            preferences,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PersistError {
    /// The current record or its absence differs from the expected state.
    Conflict,
    /// Durability is uncertain. Reload the record before continuing.
    Uncertain,
}

/// Encodes an exact compare-and-replace against the durable draft or its absence.
pub struct Pending {
    previous: Option<Draft>,
    candidate: Draft,
}

impl Pending {
    pub fn prepare(
        installation: InstallationId,
        previous: Option<Draft>,
        preferences: Preferences,
    ) -> Result<Self, Error> {
        let revision = if let Some(prior) = previous {
            if prior.installation != installation {
                return Err(Error::WrongInstallation);
            }
            prior.revision.checked_add(1).ok_or(Error::Revision)?
        } else {
            NonZeroU64::MIN
        };
        let candidate = Draft::new(installation, revision, preferences)?;
        Ok(Self {
            previous,
            candidate,
        })
    }

    /// The provider compares complete encoded records (or exact absence) under
    /// the installation's storage lock. It must publish the new record atomically
    /// and confirm crash-safe durability before returning success. An uncertain
    /// result gives no basis for automatic retry.
    pub fn persist(
        self,
        compare_and_replace: impl FnOnce(
            Option<[u8; RECORD_BYTES]>,
            [u8; RECORD_BYTES],
        ) -> Result<(), PersistError>,
    ) -> Result<Draft, PersistError> {
        compare_and_replace(self.previous.map(Draft::encode), self.candidate.encode())?;
        Ok(self.candidate)
    }
}

#[cfg(test)]
mod tests;
