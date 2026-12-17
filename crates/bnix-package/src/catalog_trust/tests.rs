use super::*;

const STABLE_INDEX: &[u8] = b"BNIX-CATALOG\t1\tstable\tcomplete\n";
const BETA_INDEX: &[u8] = b"BNIX-CATALOG\t1\tbeta\tcomplete\n";
const REPOSITORY: [u8; 32] = [0xa5; 32];
const DIGEST: [u8; 32] = [0xb6; 32];
const POLICY: Policy = Policy {
    scope: Scope {
        repository: REPOSITORY,
        channel: Channel::Stable,
    },
    max_age_seconds: NonZeroU64::new(20).unwrap(),
    max_validity_seconds: NonZeroU64::new(40).unwrap(),
};

fn encoded(sequence: u64, issued: u64, expires: u64) -> [u8; STATEMENT_BYTES] {
    let mut bytes = [0; STATEMENT_BYTES];
    bytes[..9].copy_from_slice(b"BNIXTRST\x01");
    bytes[9..41].copy_from_slice(&REPOSITORY);
    bytes[42..50].copy_from_slice(&sequence.to_le_bytes());
    bytes[50..58].copy_from_slice(&issued.to_le_bytes());
    bytes[58..66].copy_from_slice(&expires.to_le_bytes());
    bytes[66..].copy_from_slice(&DIGEST);
    bytes
}

fn releases() -> Releases<'static> {
    Releases {
        manifests: &[],
        original: &[],
        channels: &[],
    }
}

fn prepare(bytes: &[u8], now: u64, baseline: Baseline) -> Result<Pending<'static>, Error> {
    POLICY.prepare(
        Evidence {
            statement: bytes,
            index: STABLE_INDEX,
        },
        releases(),
        now,
        baseline,
        |signed| core::ptr::eq(signed, bytes),
        |index| {
            assert_eq!(index, STABLE_INDEX);
            DIGEST
        },
    )
}

#[test]
fn requires_authenticated_exact_statement_and_bound_index() {
    let bytes = encoded(1, 100, 130);
    let evidence = || Evidence {
        statement: &bytes,
        index: STABLE_INDEX,
    };
    assert_eq!(
        POLICY
            .prepare(
                evidence(),
                releases(),
                100,
                Baseline::Bootstrap,
                |_| false,
                |_| panic!("authentication rejected")
            )
            .err(),
        Some(Error::Authentication)
    );
    assert_eq!(
        POLICY
            .prepare(
                evidence(),
                releases(),
                100,
                Baseline::Bootstrap,
                |_| true,
                |_| [0; 32]
            )
            .err(),
        Some(Error::IndexDigest)
    );
    assert_eq!(
        POLICY
            .prepare(
                Evidence {
                    statement: &bytes,
                    index: BETA_INDEX
                },
                releases(),
                100,
                Baseline::Bootstrap,
                |_| true,
                |_| DIGEST
            )
            .err(),
        Some(Error::Scope)
    );
}

#[test]
fn rejects_malformed_length_version_channel_and_wrong_repository() {
    let bytes = encoded(1, 100, 130);
    assert_eq!(
        prepare(&bytes[..97], 100, Baseline::Bootstrap).err(),
        Some(Error::Statement)
    );

    for (offset, value, expected) in [
        (8, 2, Error::Statement),
        (41, 3, Error::Statement),
        (9, 7, Error::Scope),
    ] {
        let mut broken = bytes;
        broken[offset] = value;
        assert_eq!(
            prepare(&broken, 100, Baseline::Bootstrap).err(),
            Some(expected)
        );
    }
    assert_eq!(
        prepare(&encoded(0, 100, 130), 100, Baseline::Bootstrap).err(),
        Some(Error::Statement)
    );
}

#[test]
fn evaluates_issued_expiry_age_and_activation_time() {
    let bytes = encoded(1, 100, 130);
    for (now, expected) in [
        (99, Error::NotYetValid),
        (121, Error::TooOld),
        (130, Error::Expired),
    ] {
        assert_eq!(
            prepare(&bytes, now, Baseline::Bootstrap).err(),
            Some(expected)
        );
    }
    for expires in [99, 100, 141] {
        assert_eq!(
            prepare(&encoded(1, 100, expires), 100, Baseline::Bootstrap).err(),
            Some(Error::InvalidValidity)
        );
    }
    assert!(prepare(&bytes, 120, Baseline::Bootstrap).is_ok());
    for (now, expected) in [
        (119, Error::ClockRegression),
        (121, Error::TooOld),
        (130, Error::Expired),
    ] {
        let pending = prepare(&bytes, 120, Baseline::Bootstrap).unwrap();
        assert_eq!(
            pending
                .activate(now, |_, _| panic!("cannot persist invalid time"))
                .err(),
            Some(expected)
        );
    }
}

#[test]
fn rejects_rollback_equivocation_and_wrong_checkpoint_namespace() {
    let previous = statement(&encoded(8, 100, 130)).unwrap();
    let baseline = Baseline::Resume(previous);
    assert_eq!(
        prepare(&encoded(7, 101, 131), 110, baseline).err(),
        Some(Error::Rollback)
    );
    assert_eq!(
        prepare(&encoded(9, 99, 129), 110, baseline).err(),
        Some(Error::Rollback)
    );
    assert_eq!(
        prepare(&encoded(8, 101, 131), 110, baseline).err(),
        Some(Error::Conflict)
    );

    let wrong_channel = Scope {
        channel: Channel::Beta,
        ..previous.scope
    };
    assert_eq!(
        prepare(
            &encoded(9, 101, 131),
            110,
            Baseline::Resume(Checkpoint {
                scope: wrong_channel,
                ..previous
            })
        )
        .err(),
        Some(Error::InvalidCheckpoint)
    );
}

#[test]
fn activation_requires_exact_durable_comparison_and_handles_racing_updates() {
    let first = encoded(1, 100, 130);
    let second = encoded(2, 101, 131);
    let third = encoded(3, 102, 132);
    let mut stored = None;
    let mut persist = |expected, next| {
        if stored != expected {
            return false;
        }
        stored = Some(next);
        true
    };

    assert_eq!(
        prepare(&first, 110, Baseline::Bootstrap)
            .unwrap()
            .activate(110, |_, _| false)
            .err(),
        Some(Error::Persistence)
    );
    assert!(
        prepare(&first, 110, Baseline::Bootstrap)
            .unwrap()
            .activate(110, &mut persist)
            .is_ok()
    );
    let baseline = Baseline::Resume(statement(&first).unwrap());
    let older = prepare(&second, 110, baseline).unwrap();
    let newer = prepare(&third, 110, baseline).unwrap();
    assert!(newer.activate(110, &mut persist).is_ok());
    assert_eq!(
        older.activate(110, &mut persist).err(),
        Some(Error::Persistence)
    );
    assert_eq!(
        prepare(&first, 110, Baseline::Bootstrap)
            .unwrap()
            .activate(110, &mut persist)
            .err(),
        Some(Error::Persistence)
    );

    let previous = statement(&third).unwrap();
    assert!(
        prepare(&third, 110, Baseline::Resume(previous))
            .unwrap()
            .activate(110, |expected, next| {
                assert_eq!((expected, next), (Some(previous), previous));
                persist(expected, next)
            })
            .is_ok()
    );
}

#[test]
fn encodes_and_decodes_the_public_v1_test_vector() {
    // SHA-256 of the exact bytes b"BNIX-CATALOG\t1\tbeta\tpartial\n".
    let expected = [
        0x42, 0x4e, 0x49, 0x58, 0x54, 0x52, 0x53, 0x54, 0x01, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05,
        0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f, 0x10, 0x11, 0x12, 0x13, 0x14,
        0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d, 0x1e, 0x1f, 0x01, 0x2a, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xf1, 0x53, 0x65, 0x00, 0x00, 0x00, 0x00, 0x10, 0xff,
        0x53, 0x65, 0x00, 0x00, 0x00, 0x00, 0x98, 0x3c, 0x0f, 0x01, 0x4c, 0x3c, 0xcf, 0x12, 0x80,
        0xbe, 0x3f, 0xdd, 0xd6, 0xbd, 0x0d, 0xe9, 0x19, 0x66, 0x01, 0xf6, 0xb7, 0x01, 0xb4, 0xca,
        0xb0, 0x2c, 0x94, 0x6a, 0x2c, 0xcc, 0x16, 0x9a,
    ];
    let checkpoint = Checkpoint {
        scope: Scope {
            repository: core::array::from_fn(|index| index as u8),
            channel: Channel::Beta,
        },
        sequence: NonZeroU64::new(42).unwrap(),
        issued_at: 1_700_000_000,
        expires_at: 1_700_003_600,
        index_sha256: expected[66..].try_into().unwrap(),
    };
    assert_eq!(checkpoint.encode_statement(), Ok(expected));
    assert_eq!(statement(&expected), Some(checkpoint));
    assert_eq!(
        Checkpoint {
            expires_at: checkpoint.issued_at,
            ..checkpoint
        }
        .encode_statement(),
        Err(Error::InvalidValidity)
    );
}

#[test]
fn retained_snapshot_requires_current_exact_checkpoint_for_each_use() {
    let bytes = encoded(8, 100, 130);
    let mut active = prepare(&bytes, 110, Baseline::Bootstrap)
        .unwrap()
        .activate(110, |_, _| true)
        .unwrap();
    let checkpoint = active.checkpoint();
    let target = crate::installed_graph::Target {
        architecture: crate::Architecture::X86_64,
        scope: crate::Scope::User,
        os: crate::Version(1, 0, 0),
    };
    assert_eq!(
        active.with_snapshot(110, Some(checkpoint), |snapshot| {
            assert!(snapshot.session(&[], target, Channel::Stable).is_ok());
            snapshot.session(&[], target, Channel::Beta).err()
                == Some(crate::catalog_snapshot::Error::WrongCoverageChannel)
        }),
        Ok(true),
    );
    for current in [
        None,
        statement(&encoded(9, 101, 131)),
        Some(Checkpoint {
            index_sha256: [0x11; 32],
            ..checkpoint
        }),
    ] {
        assert_eq!(
            active.with_snapshot(111, current, |_| panic!("checkpoint changed")),
            Err::<(), _>(Error::CheckpointChanged)
        );
    }
}

#[test]
fn retained_snapshot_cannot_be_reused_after_expiry_age_or_clock_regression() {
    let bytes = encoded(1, 100, 130);
    let mut active = prepare(&bytes, 110, Baseline::Bootstrap)
        .unwrap()
        .activate(110, |_, _| true)
        .unwrap();
    let checkpoint = Some(active.checkpoint());
    assert_eq!(active.with_snapshot(120, checkpoint, |_| 42), Ok(42));
    for (now, expected) in [
        (119, Error::ClockRegression),
        (121, Error::TooOld),
        (120, Error::ClockRegression),
        (130, Error::Expired),
    ] {
        assert_eq!(
            active.with_snapshot(now, checkpoint, |_| panic!("freshness check failed")),
            Err::<(), _>(expected)
        );
    }
}
