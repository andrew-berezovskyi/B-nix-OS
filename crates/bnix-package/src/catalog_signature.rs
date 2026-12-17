//! Detached catalogue signature framing and the external verification boundary.

use crate::{
    catalog_index::Releases,
    catalog_trust::{self, Baseline, Evidence, Pending, Policy, STATEMENT_BYTES, Scope},
};

pub const ENVELOPE_BYTES: usize = 106;
const MAGIC: &[u8; 8] = b"BNIXSIGN";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Algorithm {
    Ed25519,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Envelope<'a> {
    pub algorithm: Algorithm,
    /// Opaque routing identity in the caller's trusted repository key registry.
    pub key_id: &'a [u8; 32],
    pub signature: &'a [u8; 64],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EnvelopeError {
    Length,
    Header,
    Version,
    Algorithm,
}

impl<'a> Envelope<'a> {
    /// Encode a detached signature and routing information from the signer.
    pub fn encode(self) -> [u8; ENVELOPE_BYTES] {
        let mut bytes = [0; ENVELOPE_BYTES];
        bytes[..8].copy_from_slice(MAGIC);
        bytes[8] = 1;
        bytes[9] = match self.algorithm {
            Algorithm::Ed25519 => 1,
        };
        bytes[10..42].copy_from_slice(self.key_id);
        bytes[42..].copy_from_slice(self.signature);
        bytes
    }

    /// Check the fixed wire framing. A parsed envelope grants no trust.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, EnvelopeError> {
        let bytes: &[u8; ENVELOPE_BYTES] = bytes.try_into().map_err(|_| EnvelopeError::Length)?;
        if &bytes[..8] != MAGIC {
            return Err(EnvelopeError::Header);
        }
        if bytes[8] != 1 {
            return Err(EnvelopeError::Version);
        }
        let algorithm = match bytes[9] {
            1 => Algorithm::Ed25519,
            _ => return Err(EnvelopeError::Algorithm),
        };
        Ok(Self {
            algorithm,
            key_id: bytes[10..42].try_into().expect("fixed key ID field width"),
            signature: bytes[42..].try_into().expect("fixed signature field width"),
        })
    }
}

pub struct SignedEvidence<'a> {
    pub catalogue: Evidence<'a>,
    pub envelope: &'a [u8],
}

pub struct Verification<'a> {
    pub scope: Scope,
    pub envelope: Envelope<'a>,
    pub statement: &'a [u8; STATEMENT_BYTES],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Envelope(EnvelopeError),
    Trust(catalog_trust::Error),
}

/// Prepare a signed catalogue using the existing trust policy. The provider
/// must select a configured key by scope, algorithm and ID, apply key policy,
/// and verify the signature over the unmodified statement. The envelope does
/// not contain a trusted public key or authorize a fallback key or algorithm.
pub fn prepare<'a>(
    policy: Policy,
    evidence: SignedEvidence<'_>,
    releases: Releases<'a>,
    now: u64,
    baseline: Baseline,
    verify: impl FnOnce(Verification<'_>) -> bool,
    sha256: impl FnMut(&[u8]) -> [u8; 32],
) -> Result<Pending<'a>, Error> {
    let envelope = Envelope::parse(evidence.envelope).map_err(Error::Envelope)?;
    policy
        .prepare(
            evidence.catalogue,
            releases,
            now,
            baseline,
            |statement| {
                <&[u8; STATEMENT_BYTES]>::try_from(statement).is_ok_and(|statement| {
                    verify(Verification {
                        scope: policy.scope,
                        envelope,
                        statement,
                    })
                })
            },
            sha256,
        )
        .map_err(Error::Trust)
}

#[cfg(test)]
mod tests;
