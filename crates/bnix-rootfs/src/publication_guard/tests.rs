use super::*;
use core::num::NonZeroU64;

#[test]
fn exact_barriers_require_every_acknowledged_stage_and_prior_commit() {
    use FlushKind::{Checkpoint, Root};
    for writes in 0..=12 {
        for flushes in 0..=5 {
            for commits in 0..=3 {
                let counts = Counts {
                    writes,
                    flushes,
                    commits,
                };
                let pair = (writes, flushes, commits);
                let expected = match pair {
                    (5, 0, 0) | (10, 2, 1) => Some(Root),
                    (6, 1, 0) | (11, 3, 1) => Some(Checkpoint),
                    _ => None,
                };
                assert_eq!(counts.expected_flush(&[5, 4]), expected);
                assert_eq!(
                    counts.expected_flush(&[5]),
                    expected.filter(|_| commits == 0)
                );
                let fixed = match pair {
                    (4, 0, 0) => Some(Root),
                    (5, 1, 0) => Some(Checkpoint),
                    _ => None,
                };
                assert_eq!(counts.expected_flush(&[4]), fixed);
            }
        }
    }
    for (writes, flushes, commits, plan) in [
        (0, 0, 0, &[][..]),
        (0, 0, 0, &[0]),
        (5, 2, 1, &[0, 4]),
        (u64::MAX, 0, 0, &[u64::MAX]),
        (1, 2, 1, &[u64::MAX, 1]),
        (1, 0, u64::MAX, &[1]),
    ] {
        assert_eq!(
            Counts {
                writes,
                flushes,
                commits
            }
            .expected_flush(plan),
            None
        );
    }
}

const VOLUME: [u8; 16] = [0x3a; 16];
fn checkpoint(generation: u64, root_lba: u64) -> Checkpoint {
    Checkpoint {
        volume: VOLUME,
        generation: NonZeroU64::new(generation).unwrap(),
        root_lba,
        root_checksum: root_lba as u32,
    }
}
fn geometry() -> Geometry {
    Geometry::new(512, 64).unwrap()
}
fn snapshot() -> Snapshot {
    Snapshot {
        slot: 1,
        current: checkpoint(12, 8),
        previous: checkpoint(7, 2),
    }
}
fn extent(start: u64, end: u64) -> Extent {
    Extent { start, end }
}
fn guard() -> Guard<1> {
    Guard::new(
        geometry(),
        snapshot(),
        &[extent(2, 3), extent(8, 10)],
        &[extent(2, 5), extent(8, 9)],
    )
    .unwrap()
}
fn wire(checkpoint: Checkpoint) -> [u8; 512] {
    let mut sector = [0; 512];
    checkpoint.encode(geometry(), &mut sector).unwrap();
    sector
}
fn stage(guard: &mut Guard<1>, lba: u64) {
    guard.begin_stage(lba).unwrap();
    guard.ack_write(lba).unwrap();
}
fn barrier(guard: &mut Guard<1>) {
    assert_eq!(guard.begin_flush(), Ok(FlushKind::Root));
    guard.ack_root_flush().unwrap();
}
fn publish(guard: &mut Guard<1>, candidate: Checkpoint, claims: &[Extent]) {
    barrier(guard);
    let old = guard.snapshot();
    let slot = 1 - old.slot;
    let bytes = wire(candidate);
    assert_eq!(
        guard.checkpoint_candidate(u64::from(slot), &bytes),
        Ok(candidate)
    );
    guard
        .begin_checkpoint(u64::from(slot), &bytes, claims)
        .unwrap();
    guard.ack_write(u64::from(slot)).unwrap();
    assert_eq!(guard.begin_flush(), Ok(FlushKind::Checkpoint));
    guard
        .ack_final_flush(Snapshot {
            slot,
            current: candidate,
            previous: old.current,
        })
        .unwrap();
}

#[test]
fn successive_publications_retain_two_trees_then_allow_old_free_sector() {
    let mut guard = guard();
    stage(&mut guard, 10);
    stage(&mut guard, 11);
    publish(&mut guard, checkpoint(13, 10), &[extent(8, 12)]);
    stage(&mut guard, 2);
    publish(
        &mut guard,
        checkpoint(14, 2),
        &[extent(2, 3), extent(9, 12)],
    );
    assert_eq!(guard.snapshot().current, checkpoint(14, 2));
    assert_eq!(guard.snapshot().previous, checkpoint(13, 10));
    assert_eq!(
        guard.finish(),
        Ok(Counts {
            writes: 5,
            flushes: 4,
            commits: 2
        })
    );
}

#[test]
fn stage_observation_never_reserves_or_poisons_and_keeps_real_error_precedence() {
    let mut gate = guard();
    assert_eq!(gate.check_stage(3), Err(Error::Protected));
    assert_eq!(gate.check_stage(10), Ok(()));
    assert_eq!(gate.check_stage(10), Ok(()));
    assert_eq!(gate.finish(), Ok(Counts::default()));

    gate.begin_stage(10).unwrap();
    // A request in flight precedes geometry and ownership checks.
    assert_eq!(gate.check_stage(0), Err(Error::Order));
    gate.ack_write(10).unwrap();
    assert_eq!(gate.check_stage(10), Err(Error::Duplicate));
    assert_eq!(gate.check_stage(11), Ok(()));
    assert_eq!(gate.begin_flush(), Ok(FlushKind::Root));
    assert_eq!(gate.check_stage(0), Err(Error::Order));
    gate.ack_root_flush().unwrap();
    assert_eq!(gate.check_stage(3), Err(Error::Order));
    assert_eq!(gate.begin_stage(3), Err(Error::Order));
    assert_eq!(gate.check_stage(11), Err(Error::Poisoned));

    let mut exhausted = guard();
    exhausted.counts.writes = u64::MAX;
    assert_eq!(exhausted.check_stage(2), Err(Error::Protected));
    assert_eq!(exhausted.check_stage(11), Err(Error::Overflow));
    assert_eq!(exhausted.begin_stage(11), Err(Error::Overflow));
    assert_eq!(exhausted.finish(), Err(Error::Poisoned));
}

#[test]
fn wrong_or_duplicate_stage_and_out_of_range_poison_before_io() {
    for (lba, error) in [
        (0, Error::Geometry),
        (64, Error::Geometry),
        (2, Error::Protected),
        (9, Error::Protected),
    ] {
        let mut guard = guard();
        assert_eq!(guard.check_stage(lba), Err(error));
        assert_eq!(guard.finish(), Ok(Counts::default()));
        assert_eq!(guard.begin_stage(lba), Err(error));
        assert_eq!(guard.begin_stage(10), Err(Error::Poisoned));
        assert_eq!(guard.counts(), Counts::default());
    }
    let mut guard = guard();
    stage(&mut guard, 10);
    assert_eq!(guard.begin_stage(10), Err(Error::Duplicate));
    assert_eq!(guard.finish(), Err(Error::Poisoned));
}

#[test]
fn stale_ack_wrong_phase_and_inflight_cannot_be_replayed() {
    let mut early = guard();
    assert_eq!(early.begin_flush(), Err(Error::Order));
    let mut stale = guard();
    stale.begin_stage(10).unwrap();
    assert_eq!(stale.ack_write(11), Err(Error::Order));
    let mut wrong = guard();
    stage(&mut wrong, 10);
    assert_eq!(wrong.ack_root_flush(), Err(Error::Order));
    let mut in_flight = guard();
    in_flight.begin_stage(10).unwrap();
    assert_eq!(in_flight.begin_flush(), Err(Error::Order));
}

#[test]
fn malformed_or_unstaged_candidate_rejected_before_checkpoint_write() {
    for (slot, candidate) in [
        (1, checkpoint(13, 10)),
        (0, checkpoint(14, 10)),
        (0, checkpoint(13, 11)),
        (
            0,
            Checkpoint {
                volume: [1; 16],
                ..checkpoint(13, 10)
            },
        ),
    ] {
        let mut guard = guard();
        stage(&mut guard, 10);
        barrier(&mut guard);
        assert_eq!(
            guard.checkpoint_candidate(slot, &wire(candidate)),
            Err(Error::Snapshot)
        );
        assert_eq!(guard.counts().writes, 1);
    }
}

#[test]
fn prospective_inventory_must_match_exact_stages_and_not_resurrect_peer_data() {
    for claims in [
        &[extent(8, 9), extent(10, 11)][..],
        &[extent(8, 9), extent(10, 13)][..],
        &[extent(3, 4), extent(8, 9), extent(10, 12)][..],
    ] {
        let mut guard = guard();
        stage(&mut guard, 10);
        stage(&mut guard, 11);
        barrier(&mut guard);
        assert_eq!(
            guard.begin_checkpoint(0, &wire(checkpoint(13, 10)), claims),
            Err(Error::Reachability)
        );
        assert_eq!(guard.snapshot(), snapshot());
    }
}

#[test]
fn final_ack_demands_exact_recovery_and_terminal_poison() {
    let mut guard = guard();
    stage(&mut guard, 10);
    barrier(&mut guard);
    let new = checkpoint(13, 10);
    guard
        .begin_checkpoint(0, &wire(new), &[extent(8, 9), extent(10, 11)])
        .unwrap();
    guard.ack_write(0).unwrap();
    assert_eq!(guard.begin_flush(), Ok(FlushKind::Checkpoint));
    assert_eq!(
        guard.ack_final_flush(Snapshot {
            slot: 0,
            current: Checkpoint {
                root_checksum: 123,
                ..new
            },
            previous: snapshot().current
        }),
        Err(Error::Snapshot)
    );
    assert_eq!(guard.snapshot(), snapshot());
    assert_eq!(
        guard.counts(),
        Counts {
            writes: 2,
            flushes: 1,
            commits: 0
        }
    );
    assert_eq!(guard.finish(), Err(Error::Poisoned));
}

#[test]
fn geometry_and_inventory_must_have_explicit_bounded_distinct_roots() {
    assert!(matches!(
        Guard::<0>::new(geometry(), snapshot(), &[], &[]),
        Err(Error::Geometry)
    ));
    assert!(matches!(
        Guard::<1>::new(geometry(), snapshot(), &[extent(8, 9)], &[]),
        Err(Error::Inventory)
    ));
    assert!(matches!(
        Guard::<1>::new(geometry(), snapshot(), &[extent(2, 9), extent(8, 10)], &[]),
        Err(Error::Inventory)
    ));
    assert!(matches!(
        Guard::<1>::new(
            geometry(),
            Snapshot {
                previous: snapshot().current,
                ..snapshot()
            },
            &[],
            &[]
        ),
        Err(Error::Snapshot)
    ));
}
