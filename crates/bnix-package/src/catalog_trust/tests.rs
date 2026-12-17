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
