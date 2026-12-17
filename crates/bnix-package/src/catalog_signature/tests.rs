use super::*;
use crate::{catalog_trust::Checkpoint, update::Channel};
use core::num::NonZeroU64;

const INDEX: &[u8] = b"BNIX-CATALOG\t1\tstable\tpartial\n";
const KEY: [u8; 32] = [0x25; 32];
const SIGNATURE: [u8; 64] = [0x93; 64];
const DIGEST: [u8; 32] = [0xa4; 32];
const SCOPE: Scope = Scope {
    repository: [0x71; 32],
    channel: Channel::Stable,
};
const POLICY: Policy = Policy {
    scope: SCOPE,
    max_age_seconds: NonZeroU64::new(100).unwrap(),
    max_validity_seconds: NonZeroU64::new(100).unwrap(),
};

fn envelope() -> [u8; ENVELOPE_BYTES] {
    let mut bytes = [0; ENVELOPE_BYTES];
    bytes[..10].copy_from_slice(b"BNIXSIGN\x01\x01");
    bytes[10..42].copy_from_slice(&KEY);
    bytes[42..].copy_from_slice(&SIGNATURE);
    bytes
}

fn checkpoint() -> Checkpoint {
    Checkpoint {
        scope: SCOPE,
        sequence: NonZeroU64::MIN,
        issued_at: 100,
        expires_at: 150,
        index_sha256: DIGEST,
    }
}

fn evidence<'a>(envelope: &'a [u8], statement: &'a [u8]) -> SignedEvidence<'a> {
    SignedEvidence {
        catalogue: Evidence {
            statement,
            index: INDEX,
        },
        envelope,
    }
}

fn empty() -> Releases<'static> {
    Releases {
        manifests: &[],
        original: &[],
        channels: &[],
    }
}

#[test]
fn parses_only_the_fixed_canonical_envelope_and_borrows_routing_fields() {
    let bytes = envelope();
    let parsed = Envelope::parse(&bytes).unwrap();
    assert_eq!(parsed.algorithm, Algorithm::Ed25519);
    assert_eq!(parsed.key_id, &KEY);
    assert_eq!(parsed.signature, &SIGNATURE);
    assert!(core::ptr::eq(parsed.key_id.as_slice(), &bytes[10..42]));
    assert!(core::ptr::eq(parsed.signature.as_slice(), &bytes[42..]));
    assert_eq!(Envelope::parse(&bytes[..105]), Err(EnvelopeError::Length));
    assert_eq!(
        Envelope::parse(&[0; ENVELOPE_BYTES + 1]),
        Err(EnvelopeError::Length)
    );
    for (offset, value, expected) in [
        (0, b'X', EnvelopeError::Header),
        (8, 2, EnvelopeError::Version),
        (9, 0, EnvelopeError::Algorithm),
        (9, 2, EnvelopeError::Algorithm),
    ] {
        let mut changed = bytes;
        changed[offset] = value;
        assert_eq!(Envelope::parse(&changed), Err(expected));
    }
}

#[test]
fn passes_exact_original_statement_scope_and_detached_bytes_to_the_provider() {
    let manifest = checkpoint().encode_statement().unwrap();
    let bytes = envelope();
    let pending = prepare(
        POLICY,
        evidence(&bytes, &manifest),
        empty(),
        105,
        Baseline::Bootstrap,
        |request| {
            assert_eq!(request.scope, SCOPE);
            assert_eq!(request.envelope.algorithm, Algorithm::Ed25519);
            assert!(core::ptr::eq(request.statement, &manifest));
            assert!(core::ptr::eq(
                request.envelope.key_id.as_slice(),
                &bytes[10..42]
            ));
            assert!(core::ptr::eq(
                request.envelope.signature.as_slice(),
                &bytes[42..]
            ));
            true
        },
        |index| {
            assert_eq!(index, INDEX);
            DIGEST
        },
    )
    .unwrap();
    let active = pending
        .activate(105, |previous, candidate| {
            previous.is_none() && candidate == checkpoint()
        })
        .unwrap();
    assert_eq!(active.checkpoint(), checkpoint());
}

#[test]
fn rejects_unknown_keys_tampered_statements_and_signature_bytes_at_provider_boundary() {
    let original = checkpoint().encode_statement().unwrap();
    let mut changed_statement = original;
    changed_statement[42] = 2;

    let mut other_key = envelope();
    other_key[10] ^= 1;
    let mut other_signature = envelope();
    other_signature[42] ^= 1;
    for (bytes, statement) in [
        (other_key, original),
        (envelope(), changed_statement),
        (other_signature, original),
    ] {
        let rejected = prepare(
            POLICY,
            evidence(&bytes, &statement),
            empty(),
            105,
            Baseline::Bootstrap,
            |request| {
                request.scope == SCOPE
                    && request.envelope.algorithm == Algorithm::Ed25519
                    && request.envelope.key_id == &KEY
                    && request.envelope.signature == &SIGNATURE
                    && request.statement == &original
            },
            |_| panic!("rejected signature cannot hash the catalogue"),
        );
        assert_eq!(
            rejected.err(),
            Some(Error::Trust(catalog_trust::Error::Authentication))
        );
    }
}

#[test]
fn invalid_envelope_and_out_of_scope_statement_do_not_invoke_verification() {
    let original = checkpoint().encode_statement().unwrap();
    let mut changed = envelope();
    changed[9] = 3;
    let rejected = prepare(
        POLICY,
        evidence(&changed, &original),
        empty(),
        105,
        Baseline::Bootstrap,
        |_| panic!("invalid envelope must not be verified"),
        |_| unreachable!(),
    );
    assert_eq!(
        rejected.err(),
        Some(Error::Envelope(EnvelopeError::Algorithm))
    );

    let foreign = Checkpoint {
        scope: Scope {
            channel: Channel::Beta,
            ..SCOPE
        },
        ..checkpoint()
    }
    .encode_statement()
    .unwrap();
    let rejected = prepare(
        POLICY,
        evidence(&envelope(), &foreign),
        empty(),
        105,
        Baseline::Bootstrap,
        |_| panic!("foreign trust scope must not be verified"),
        |_| unreachable!(),
    );
    assert_eq!(
        rejected.err(),
        Some(Error::Trust(catalog_trust::Error::Scope))
    );
}
