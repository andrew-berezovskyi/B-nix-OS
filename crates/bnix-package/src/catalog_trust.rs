//! Catalogue freshness and rollback policy over a caller-authenticated statement.

use core::num::NonZeroU64;

use crate::{
    catalog_index::{self, Releases},
    catalog_snapshot::Snapshot,
    update::Channel,
};

pub const STATEMENT_BYTES: usize = 98;
const SIGNED_MAGIC: &[u8; 9] = b"BNIXTRST\x01";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Scope {
    pub repository: [u8; 32],
    pub channel: Channel,
}

/// Persist the full checkpoint as trusted state under its repository and channel.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Checkpoint {
    pub scope: Scope,
    pub sequence: NonZeroU64,
    pub issued_at: u64,
    pub expires_at: u64,
    pub index_sha256: [u8; 32],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Baseline {
    /// Explicit first enrollment. Missing or unreadable existing state must
    /// not be converted to bootstrap by the caller.
    Bootstrap,
    Resume(Checkpoint),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Policy {
    pub scope: Scope,
    pub max_age_seconds: NonZeroU64,
    pub max_validity_seconds: NonZeroU64,
}

pub struct Evidence<'a> {
    pub statement: &'a [u8],
    pub index: &'a [u8],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Statement,
    Authentication,
    Scope,
    InvalidCheckpoint,
    InvalidValidity,
    NotYetValid,
    Expired,
    TooOld,
    Rollback,
    Conflict,
    ClockRegression,
    Index(catalog_index::Error),
    IndexDigest,
    Persistence,
}

pub struct Pending<'a> {
    policy: Policy,
    previous: Option<Checkpoint>,
    candidate: Checkpoint,
    prepared_at: u64,
    snapshot: Snapshot<'a>,
}

impl Policy {
    /// The authenticator verifies the entire statement in this repository's
    /// trusted key domain. Times are trusted UTC seconds since the Unix epoch.
    pub fn prepare<'a>(
        self,
        evidence: Evidence<'_>,
        releases: Releases<'a>,
        now: u64,
        baseline: Baseline,
        authenticate: impl FnOnce(&[u8]) -> bool,
        mut sha256: impl FnMut(&[u8]) -> [u8; 32],
    ) -> Result<Pending<'a>, Error> {
        let candidate = statement(evidence.statement).ok_or(Error::Statement)?;
        if evidence.index.len() > catalog_index::MAX_INDEX_BYTES {
            return Err(Error::Index(catalog_index::Error::Limit));
        }
        if candidate.scope != self.scope {
            return Err(Error::Scope);
        }
        if !authenticate(evidence.statement) {
            return Err(Error::Authentication);
        }
        self.check_time(candidate, now)?;
        let previous = match baseline {
            Baseline::Bootstrap => None,
            Baseline::Resume(previous) => {
                if previous.scope != self.scope || previous.issued_at >= previous.expires_at {
                    return Err(Error::InvalidCheckpoint);
                }
                if candidate.sequence < previous.sequence
                    || candidate.issued_at < previous.issued_at
                {
                    return Err(Error::Rollback);
                }
                if candidate.sequence == previous.sequence && candidate != previous {
                    return Err(Error::Conflict);
                }
                Some(previous)
            }
        };
        if sha256(evidence.index) != candidate.index_sha256 {
            return Err(Error::IndexDigest);
        }

        // The complete index byte slice was authenticated by the statement digest.
        let snapshot = catalog_index::bind(evidence.index, releases, |_| true, sha256)
            .map_err(Error::Index)?;
        if snapshot.index_channel() != Some(self.scope.channel) {
            return Err(Error::Scope);
        }
        Ok(Pending {
            policy: self,
            previous,
            candidate,
            prepared_at: now,
            snapshot,
        })
    }

    fn check_time(self, candidate: Checkpoint, now: u64) -> Result<(), Error> {
        let validity = candidate
            .expires_at
            .checked_sub(candidate.issued_at)
            .ok_or(Error::InvalidValidity)?;
        if validity == 0 || validity > self.max_validity_seconds.get() {
            return Err(Error::InvalidValidity);
        }
        let age = now
            .checked_sub(candidate.issued_at)
            .ok_or(Error::NotYetValid)?;
        if now >= candidate.expires_at {
            return Err(Error::Expired);
        }
        if age > self.max_age_seconds.get() {
            return Err(Error::TooOld);
        }
        Ok(())
    }
}

impl<'a> Pending<'a> {
    /// Release the catalogue only after the trusted service atomically matches
    /// the previous durable checkpoint and commits the exact replacement.
    /// An idempotent replacement still requires this comparison.
    pub fn activate(
        self,
        now: u64,
        compare_and_persist: impl FnOnce(Option<Checkpoint>, Checkpoint) -> bool,
    ) -> Result<Snapshot<'a>, Error> {
        if now < self.prepared_at {
            return Err(Error::ClockRegression);
        }
        self.policy.check_time(self.candidate, now)?;
        if !compare_and_persist(self.previous, self.candidate) {
            return Err(Error::Persistence);
        }
        Ok(self.snapshot)
    }
}

fn statement(bytes: &[u8]) -> Option<Checkpoint> {
    let bytes: &[u8; STATEMENT_BYTES] = bytes.try_into().ok()?;
    if &bytes[..9] != SIGNED_MAGIC {
        return None;
    }
    let channel = match bytes[41] {
        0 => Channel::Stable,
        1 => Channel::Beta,
        2 => Channel::Development,
        _ => return None,
    };
    Some(Checkpoint {
        scope: Scope {
            repository: bytes[9..41].try_into().ok()?,
            channel,
        },
        sequence: NonZeroU64::new(u64::from_le_bytes(bytes[42..50].try_into().ok()?))?,
        issued_at: u64::from_le_bytes(bytes[50..58].try_into().ok()?),
        expires_at: u64::from_le_bytes(bytes[58..66].try_into().ok()?),
        index_sha256: bytes[66..98].try_into().ok()?,
    })
}

#[cfg(test)]
mod tests;
