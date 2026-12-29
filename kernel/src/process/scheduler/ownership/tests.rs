use super::*;

fn id(raw: u64) -> ThreadId {
    ThreadId::new(raw).unwrap()
}

fn publish_child<const N: usize, const C: usize, const Q: usize>(
    table: &mut Owners<N, C, Q>,
    cpu: Cpu,
    run: &Run,
    child: ThreadId,
    affinity: u64,
) -> Result<(), Error> {
    let grant = table.reserve_child_after_return(cpu, run, child, affinity, cpu)?;
    table.commit_child_after_return(cpu, run, grant)
}

#[test]
fn returned_slice_joins_the_least_charged_peer_tail_once_with_fresh_authority() {
    let mut table = Owners::<6, 3, 3>::new().unwrap();
    for (thread, queue) in [(1, 2), (2, 2), (3, 2), (4, 0), (5, 1)] {
        table.register(id(thread), 7, queue).unwrap();
    }
    let run = table.dispatch(2).unwrap().unwrap();
    let before = table.generation;
    assert_eq!(table.requeue_after_slice(0, &run), Err(Error::NotOwner));
    assert_eq!(table.generation, before);
    assert_eq!(table.requeue_after_slice(2, &run), Ok(0));
    assert_eq!(table.requeue_after_slice(2, &run), Err(Error::StaleGrant));
    assert_eq!(table.generation, before + 1);
    assert_eq!(table.runnable_load(0), 2);
    assert_eq!(table.runnable_load(2), 2);
    for (queue, expected) in [(0, 4), (0, 1), (1, 5), (2, 2), (2, 3)] {
        let next = table.dispatch(queue).unwrap().unwrap();
        assert_eq!(next.thread(), id(expected));
        assert!(next.generation() > run.generation());
        table.finish(queue, &next, Disposition::Retired).unwrap();
    }
    assert!(table.is_drained());
}

#[test]
fn slice_return_preserves_an_exact_bsp_fifo_even_with_registered_parked_peers() {
    for mask in [1, 0b1111] {
        let mut observed = Owners::<3, 4, 3>::for_boot([None, Some(3), None, Some(0)]).unwrap();
        let mut reference = Owners::<3, 1, 3>::new().unwrap();
        for raw in 1..=3 {
            observed.register(id(raw), mask, 0).unwrap();
            reference.register(id(raw), 1, 0).unwrap();
        }
        for _ in 0..24 {
            let grant = observed.dispatch(0).unwrap().unwrap();
            let former = reference.dispatch(0).unwrap().unwrap();
            assert_eq!(grant, former);
            assert_eq!(observed.requeue_after_slice(0, &grant), Ok(0));
            reference.finish(0, &former, Disposition::Ready).unwrap();
            assert_eq!(observed.generation, reference.generation);
        }
        assert_eq!(observed.dispatch(1), Err(Error::CpuUnavailable));
        assert_eq!(observed.dispatch(2), Err(Error::InvalidCpu));
        observed.revoke_inactive(0).unwrap();
        assert!(observed.is_drained());
    }
}

#[test]
fn slice_placement_respects_affinity_drain_and_preexisting_peer_charges() {
    let mut table = Owners::<5, 4, 3>::new().unwrap();
    // Lane 1 is idle but forbidden, lane 2 is draining. Lane 3 has one
    // running owner and one reserved rollback, despite its empty FIFO.
    for (thread, queue) in [(1, 0), (2, 0), (3, 0), (4, 3), (5, 3)] {
        table.register(id(thread), 0b1101, queue).unwrap();
    }
    table.begin_drain(2).unwrap();
    let busy = table.dispatch(3).unwrap().unwrap();
    let rollback = table.begin_migration(id(5), 3, 0).unwrap();
    let run = table.dispatch(0).unwrap().unwrap();
    assert_eq!(table.runnable_load(3), 2);
    assert_eq!(table.requeue_after_slice(0, &run), Ok(0));
    assert_eq!(table.accept(0, &rollback), Err(Error::QueueFull));
    table.finish(3, &busy, Disposition::Retired).unwrap();
    for (queue, expected) in [(0, 2), (0, 3), (0, 1), (3, 5)] {
        let next = table.dispatch(queue).unwrap().unwrap();
        assert_eq!(next.thread(), id(expected));
        table.finish(queue, &next, Disposition::Retired).unwrap();
    }
    assert!(table.is_drained());
}

#[test]
fn failed_slice_return_preserves_the_run_and_unpublished_generation_budget() {
    let mut table = Owners::<4, 2, 3>::new().unwrap();
    table.register(id(1), 3, 0).unwrap();
    table.register(id(2), 1, 0).unwrap();
    let run = table.dispatch(0).unwrap().unwrap();
    let grant = table
        .reserve_child_after_return(0, &run, id(3), 2, 1)
        .unwrap();
    let stamp = table.generation;
    assert_eq!(table.requeue_after_slice(0, &run), Err(Error::ActiveGrant));
    assert_eq!(table.generation, stamp);
    table.cancel_child(0, &run, grant).unwrap();
    table.generation = u64::MAX;
    assert_eq!(
        table.requeue_after_slice(0, &run),
        Err(Error::GenerationExhausted)
    );
    assert_eq!(table.generation, u64::MAX);
    table.verify_running(0, &run).unwrap();
    assert_eq!(table.runnable_load(0), 2);
    assert_eq!(table.runnable_load(1), 0);
    assert_eq!(table.is_empty(1), Ok(true));
    table.finish(0, &run, Disposition::Retired).unwrap();
    table.revoke_inactive(0).unwrap();
    assert!(table.is_drained());
}

#[test]
fn an_unrelated_slice_cannot_spend_an_admitted_remote_childs_last_two_stamps() {
    let mut table = Owners::<6, 3, 4>::new().unwrap();
    for thread in 1..=4 {
        table.register(id(thread), 0b011, 0).unwrap();
    }
    table.register(id(5), 0b100, 2).unwrap();
    let run = table.dispatch(0).unwrap().unwrap();
    let parent = table.dispatch(2).unwrap().unwrap();
    table.generation = u64::MAX - 2;
    let child = table
        .reserve_child_after_return(2, &parent, id(6), 0b010, 1)
        .unwrap();
    // Lane 1 has no visible work but owes one slot. Returning Run 1 there
    // would improve balance, yet both remaining stamps belong to the pair.
    assert_eq!(table.runnable_load(0), 4);
    assert_eq!(table.runnable_load(1), 1);
    let queues = table.ready.each_ref().map(|q| (q.head, q.len, q.slots));
    assert_eq!(
        table.requeue_after_slice(0, &run),
        Err(Error::GenerationExhausted)
    );
    assert_eq!(table.generation, u64::MAX - 2);
    assert_eq!(
        table.ready.each_ref().map(|q| (q.head, q.len, q.slots)),
        queues
    );
    table.verify_running(0, &run).unwrap();
    table.verify_running(2, &parent).unwrap();
    table.commit_child_after_return(2, &parent, child).unwrap();
    assert_eq!(table.generation, u64::MAX);
    for (thread, cpu, order) in [(5, 2, u64::MAX - 1), (6, 1, u64::MAX)] {
        assert_eq!(
            table.entry(table.find(id(thread)).unwrap()).state,
            State::Ready { cpu, order }
        );
    }
    table.finish(0, &run, Disposition::Retired).unwrap();
}

#[test]
fn slice_placement_preserves_locality_at_one_and_breaks_peer_ties_by_queue_index() {
    fn check<const C: usize>() {
        for source in 0..C {
            for gap in [1, 2] {
                let mut table = Owners::<10, C, 3>::new().unwrap();
                table.register(id(1), (1_u64 << C) - 1, source).unwrap();
                for cpu in 0..C {
                    table.register(id(2 + cpu as u64), 1 << cpu, cpu).unwrap();
                }
                if gap == 2 {
                    table.register(id(10), 1 << source, source).unwrap();
                }
                let run = table.dispatch(source).unwrap().unwrap();
                // Every peer owns one ready entry. Moving at gap one would
                // merely reverse the imbalance, even for a lower-index peer.
                let expected = if gap == 1 {
                    source
                } else {
                    usize::from(source == 0)
                };
                let stamp = table.generation;
                assert_eq!(table.requeue_after_slice(source, &run), Ok(expected));
                assert_eq!(table.generation, stamp + 1);
                assert_eq!(
                    table.entry(table.find(id(1)).unwrap()).state,
                    State::Ready {
                        cpu: expected,
                        order: stamp + 1
                    }
                );
                let queue = &table.ready[expected];
                assert_eq!(queue.slots[queue.index(0)], Some(id(2 + expected as u64)));
                assert_eq!(queue.slots[queue.index(1)], Some(id(1)));
            }
        }
    }
    check::<2>();
    check::<3>();
    check::<4>();
    check::<5>();
    check::<6>();
    check::<7>();
    check::<8>();
}

#[test]
fn one_cpu_dispatch_preserves_fifo_and_wake_rules() {
    let mut table = Owners::<4, 1, 4>::new().unwrap();
    for thread in 1..=4 {
        table.register(id(thread), 1, 0).unwrap();
    }
    for _ in 0..64 {
        for expected in 1..=4 {
            let running = table.dispatch(0).unwrap().unwrap();
            assert_eq!(running.thread(), id(expected));
            assert_eq!(running.generation(), table.generation);
            table.finish(0, &running, Disposition::Ready).unwrap();
        }
    }
    let claimant = table.dispatch(0).unwrap().unwrap();
    let wake = table.park(0, &claimant).unwrap();
    assert_eq!(
        table.finish(0, &claimant, Disposition::Ready),
        Err(Error::StaleGrant)
    );
    table.wake(0, &wake).unwrap();
    assert_eq!(table.wake(0, &wake), Err(Error::StaleGrant));
    for expected in [2, 3, 4, 1] {
        let running = table.dispatch(0).unwrap().unwrap();
        assert_eq!(running.thread(), id(expected));
        table.finish(0, &running, Disposition::Retired).unwrap();
    }
    assert!(table.dispatch(0).unwrap().is_none());
}

#[test]
fn full_destination_rolls_back_into_original_fifo_order() {
    let mut table = Owners::<8, 2, 3>::new().unwrap();
    for thread in 1..=3 {
        table.register(id(thread), 3, 0).unwrap();
    }
    for thread in 4..=6 {
        table.register(id(thread), 3, 1).unwrap();
    }
    let grant = table.begin_migration(id(2), 0, 1).unwrap();
    let first = table.dispatch(0).unwrap().unwrap();
    assert_eq!(first.thread(), id(1));
    table.finish(0, &first, Disposition::Retired).unwrap();
    table.register(id(7), 3, 0).unwrap();
    assert_eq!(table.register(id(8), 3, 0), Err(Error::QueueFull));
    assert_eq!(table.accept(1, &grant), Err(Error::QueueFull));
    assert_eq!(table.accept(1, &grant), Err(Error::StaleGrant));
    for (cpu, remaining) in [(0, [2, 3, 7]), (1, [4, 5, 6])] {
        for expected in remaining {
            let running = table.dispatch(cpu).unwrap().unwrap();
            assert_eq!(running.thread(), id(expected));
            table.finish(cpu, &running, Disposition::Retired).unwrap();
        }
        assert!(table.dispatch(cpu).unwrap().is_none());
    }
    assert_eq!(table.reservations, [0, 0]);
}

#[test]
fn invalid_cpu_and_affinity_preserve_queues_and_live_owner() {
    let mut table = Owners::<4, 2, 4>::new().unwrap();
    assert_eq!(table.register(id(1), 0, 0), Err(Error::InvalidAffinity));
    assert_eq!(table.register(id(1), 4, 0), Err(Error::InvalidAffinity));
    assert_eq!(table.register(id(1), 3, 2), Err(Error::InvalidCpu));
    assert_eq!(table.register(id(1), 2, 0), Err(Error::ForbiddenCpu));
    table.register(id(1), 1, 0).unwrap();
    table.register(id(2), 3, 0).unwrap();
    table.register(id(3), 2, 1).unwrap();
    assert_eq!(table.register(id(1), 2, 1), Err(Error::Duplicate));
    assert_eq!(table.begin_migration(id(1), 0, 1), Err(Error::ForbiddenCpu));
    assert_eq!(table.begin_migration(id(2), 1, 0), Err(Error::NotOwner));
    assert_eq!(table.begin_migration(id(2), 0, 2), Err(Error::InvalidCpu));
    let running = table.dispatch(0).unwrap().unwrap();
    assert_eq!(running.thread(), id(1));
    assert_eq!(table.park(1, &running), Err(Error::NotOwner));
    assert_eq!(table.begin_migration(id(1), 0, 1), Err(Error::ForbiddenCpu));
    let wake = table.park(0, &running).unwrap();
    assert_eq!(table.wake(1, &wake), Err(Error::ForbiddenCpu));
    assert!(matches!(
        table.entry(table.find(id(1)).unwrap()).state,
        State::Blocked { .. }
    ));
    assert_eq!(table.dispatch(0).unwrap().unwrap().thread(), id(2));
    assert_eq!(table.dispatch(1).unwrap().unwrap().thread(), id(3));
}

#[test]
fn rollback_on_generation_exhaustion_cannot_revive_prior_grant() {
    let mut table = Owners::<2, 2, 2>::new().unwrap();
    assert_eq!(Owners::<1, 0, 1>::new().err(), Some(Error::InvalidCpu));
    assert_eq!(Owners::<1, 65, 1>::new().err(), Some(Error::InvalidCpu));
    table.register(id(1), 3, 0).unwrap();
    table.generation = u64::MAX - 1;
    let grant = table.begin_migration(id(1), 0, 1).unwrap();
    assert_eq!(grant.generation, u64::MAX);
    assert_eq!(table.accept(1, &grant), Err(Error::GenerationExhausted));
    assert_eq!(table.accept(1, &grant), Err(Error::StaleGrant));
    assert_eq!(
        table.begin_migration(id(1), 0, 1),
        Err(Error::GenerationExhausted)
    );
    assert_eq!(table.dispatch(0), Err(Error::GenerationExhausted));
    assert_eq!(table.ready[0].len, 1);
    assert_eq!(table.ready[1].len, 0);
    assert_eq!(table.reservations, [0, 0]);
}

#[test]
fn concurrent_cancel_accept_and_dispatch_preserve_one_owner() {
    use std::sync::{Barrier, Mutex};
    for _ in 0..32 {
        let mut table = Owners::<1, 2, 1>::new().unwrap();
        table.register(id(1), 3, 0).unwrap();
        let grant = table.begin_migration(id(1), 0, 1).unwrap();
        assert_eq!(table.accept(0, &grant), Err(Error::NotOwner));
        assert_eq!(table.cancel(1, &grant), Err(Error::NotOwner));
        assert!(table.dispatch(0).unwrap().is_none());
        assert!(table.dispatch(1).unwrap().is_none());
        let table = Mutex::new(table);
        let start = Barrier::new(2);
        let (accepted, canceled) = std::thread::scope(|scope| {
            let accepted = scope.spawn(|| {
                start.wait();
                table.lock().unwrap().accept(1, &grant)
            });
            let canceled = scope.spawn(|| {
                start.wait();
                table.lock().unwrap().cancel(0, &grant)
            });
            (accepted.join().unwrap(), canceled.join().unwrap())
        });
        let owner = match (accepted, canceled) {
            (Ok(()), Err(Error::StaleGrant)) => 1,
            (Err(Error::StaleGrant), Ok(())) => 0,
            outcome => panic!("multiple or missing owners: {outcome:?}"),
        };
        let (left, right) = std::thread::scope(|scope| {
            let left = scope.spawn(|| table.lock().unwrap().dispatch(0).unwrap());
            let right = scope.spawn(|| table.lock().unwrap().dispatch(1).unwrap());
            (left.join().unwrap(), right.join().unwrap())
        });
        match (owner, left, right) {
            (0, Some(run), None) | (1, None, Some(run)) => assert_eq!(run.thread(), id(1)),
            result => panic!("invalid dispatch at declared owner: {result:?}"),
        }
    }
}

#[test]
fn only_ready_work_can_migrate_and_thread_reuse_does_not_revive_a_run() {
    let mut table = Owners::<1, 2, 2>::new().unwrap();
    table.register(id(1), 3, 0).unwrap();
    assert_eq!(table.register(id(2), 3, 1), Err(Error::TableFull));
    let old = table.dispatch(0).unwrap().unwrap();
    assert_eq!(table.begin_migration(id(1), 0, 1), Err(Error::WrongState));
    table.finish(0, &old, Disposition::Ready).unwrap();
    let grant = table.begin_migration(id(1), 0, 1).unwrap();
    assert_eq!(table.register(id(1), 3, 1), Err(Error::Duplicate));
    assert_eq!(table.accept(1, &grant), Ok(()));
    assert!(table.dispatch(0).unwrap().is_none());
    let new = table.dispatch(1).unwrap().unwrap();
    assert_eq!(new.thread(), id(1));
    table.finish(1, &new, Disposition::Retired).unwrap();
    table.register(id(1), 3, 0).unwrap();
    let reused = table.dispatch(0).unwrap().unwrap();
    assert_eq!(
        table.finish(0, &old, Disposition::Retired),
        Err(Error::StaleGrant)
    );
    assert_eq!(table.accept(1, &grant), Err(Error::StaleGrant));
    table.finish(0, &reused, Disposition::Retired).unwrap();
}

#[test]
fn blocked_wake_preflight_and_stale_dispatch_completion_preserve_sole_queue() {
    let mut table = Owners::<2, 1, 1>::new().unwrap();
    table.register(id(1), 1, 0).unwrap();
    let old = table.dispatch(0).unwrap().unwrap();
    let wake = table.park(0, &old).unwrap();
    assert!(table.is_empty(0).unwrap() && !table.is_drained());
    table.register(id(2), 1, 0).unwrap();
    assert_eq!(table.validate_wake(0, &wake), Err(Error::QueueFull));
    assert_eq!(table.wake(0, &wake), Err(Error::QueueFull));
    let sibling = table.dispatch(0).unwrap().unwrap();
    assert_eq!(sibling.thread(), id(2));
    table.finish(0, &sibling, Disposition::Retired).unwrap();
    table.validate_wake(0, &wake).unwrap();
    table.wake(0, &wake).unwrap();
    let renewed = table.dispatch(0).unwrap().unwrap();
    assert_eq!(renewed.thread(), id(1));
    assert_eq!(
        table.finish(0, &old, Disposition::Ready),
        Err(Error::StaleGrant)
    );
    let newest = table.park(0, &renewed).unwrap();
    assert_eq!(table.validate_wake(0, &wake), Err(Error::StaleGrant));
    assert_eq!(table.wake(0, &wake), Err(Error::StaleGrant));
    table.generation = u64::MAX;
    assert_eq!(
        table.validate_wake(0, &newest),
        Err(Error::GenerationExhausted)
    );
    assert_eq!(table.wake(0, &newest), Err(Error::GenerationExhausted));
    assert!(matches!(
        table.entry(table.find(id(1)).unwrap()).state,
        State::Blocked { .. }
    ));
    assert!(table.is_empty(0).unwrap() && !table.is_drained());
}

#[test]
fn blocked_token_rejects_wrong_cpu_and_old_lifetime_after_repark_and_reuse() {
    let mut table = Owners::<1, 2, 1>::new().unwrap();
    table.register(id(4), 3, 0).unwrap();
    let first = table.dispatch(0).unwrap().unwrap();
    let old = table.park(0, &first).unwrap();
    assert_eq!(old.thread(), id(4));
    assert_eq!(table.validate_wake(1, &old), Err(Error::NotOwner));
    assert_eq!(table.wake(1, &old), Err(Error::NotOwner));
    table.wake(0, &old).unwrap();
    let second = table.dispatch(0).unwrap().unwrap();
    let current = table.park(0, &second).unwrap();
    assert_eq!(table.wake(0, &old), Err(Error::StaleGrant));
    assert_eq!(table.validate_wake(0, &old), Err(Error::StaleGrant));
    table.wake(0, &current).unwrap();
    let terminal = table.dispatch(0).unwrap().unwrap();
    table.finish(0, &terminal, Disposition::Retired).unwrap();
    assert_eq!(table.wake(0, &current), Err(Error::UnknownThread));
    table.register(id(4), 3, 0).unwrap();
    let reused = table.dispatch(0).unwrap().unwrap();
    let reused_wake = table.park(0, &reused).unwrap();
    assert_eq!(table.wake(0, &old), Err(Error::StaleGrant));
    assert_eq!(table.wake(0, &current), Err(Error::StaleGrant));
    assert!(table.is_empty(0).unwrap());
    table.wake(0, &reused_wake).unwrap();
    let final_run = table.dispatch(0).unwrap().unwrap();
    table.finish(0, &final_run, Disposition::Retired).unwrap();
    assert!(table.is_drained());
}

#[test]
fn inactive_shutdown_rejects_live_run_then_revokes_ready_and_blocked_tokens() {
    let mut table = Owners::<3, 1, 3>::new().unwrap();
    for thread in 1..=3 {
        table.register(id(thread), 1, 0).unwrap();
    }
    let first = table.dispatch(0).unwrap().unwrap();
    let old = table.park(0, &first).unwrap();
    let running = table.dispatch(0).unwrap().unwrap();
    assert_eq!(running.thread(), id(2));
    assert_eq!(table.revoke_inactive(0), Err(Error::ActiveGrant));
    table.validate_wake(0, &old).unwrap();
    table.finish(0, &running, Disposition::Ready).unwrap();
    let next = table.dispatch(0).unwrap().unwrap();
    assert_eq!(next.thread(), id(3));
    table.finish(0, &next, Disposition::Ready).unwrap();
    table.revoke_inactive(0).unwrap();
    assert!(table.is_drained());
    assert!(table.dispatch(0).unwrap().is_none());
    assert_eq!(table.wake(0, &old), Err(Error::UnknownThread));
    assert_eq!(
        table.finish(0, &first, Disposition::Retired),
        Err(Error::UnknownThread)
    );

    table.register(id(1), 1, 0).unwrap();
    let reused = table.dispatch(0).unwrap().unwrap();
    let new = table.park(0, &reused).unwrap();
    assert_ne!(new, old);
    assert_eq!(table.wake(0, &old), Err(Error::StaleGrant));
    table.wake(0, &new).unwrap();
    let final_run = table.dispatch(0).unwrap().unwrap();
    table.finish(0, &final_run, Disposition::Retired).unwrap();
    assert!(table.is_drained());
}

#[test]
fn inactive_shutdown_preserves_foreign_cpu_and_inflight_migration() {
    let mut table = Owners::<3, 2, 3>::new().unwrap();
    for thread in 1..=2 {
        table.register(id(thread), 3, 0).unwrap();
    }
    table.register(id(3), 3, 1).unwrap();
    assert_eq!(table.revoke_inactive(2), Err(Error::InvalidCpu));
    assert_eq!(table.revoke_inactive(0), Err(Error::NotOwner));
    assert_eq!(table.revoke_inactive(1), Err(Error::NotOwner));
    let moving = table.begin_migration(id(3), 1, 0).unwrap();
    assert_eq!(table.revoke_inactive(0), Err(Error::ActiveGrant));
    assert_eq!(table.revoke_inactive(1), Err(Error::ActiveGrant));
    table.accept(0, &moving).unwrap();
    for thread in 1..=3 {
        let run = table.dispatch(0).unwrap().unwrap();
        assert_eq!(run.thread(), id(thread));
        table.finish(0, &run, Disposition::Ready).unwrap();
    }
    table.revoke_inactive(0).unwrap();
    assert!(table.is_drained());
    assert_eq!(table.accept(0, &moving), Err(Error::UnknownThread));
    assert!(table.dispatch(0).unwrap().is_none());
    assert!(table.dispatch(1).unwrap().is_none());
}

#[test]
fn inactive_shutdown_does_not_require_a_new_generation() {
    let mut table = Owners::<1, 1, 1>::new().unwrap();
    table.register(id(1), 1, 0).unwrap();
    let run = table.dispatch(0).unwrap().unwrap();
    let old = table.park(0, &run).unwrap();
    table.generation = u64::MAX;
    table.revoke_inactive(0).unwrap();
    assert!(table.is_drained());
    assert_eq!(table.wake(0, &old), Err(Error::UnknownThread));
    assert_eq!(table.register(id(1), 1, 0), Err(Error::GenerationExhausted));
    assert!(table.is_drained());
}

#[test]
fn active_run_rejects_same_cpu_dispatch_without_consuming_fifo_or_generation() {
    let mut table = Owners::<4, 2, 4>::new().unwrap();
    for (thread, cpu) in [(1, 0), (2, 0), (3, 1), (4, 1)] {
        table.register(id(thread), 3, cpu).unwrap();
    }
    let first = table.dispatch(0).unwrap().unwrap();
    assert_eq!(first.thread(), id(1));
    let stamp = table.generation;
    assert_eq!(table.dispatch(0), Err(Error::ActiveGrant));
    assert_eq!(table.generation, stamp);

    let remote = table.dispatch(1).unwrap().unwrap();
    assert_eq!(remote.thread(), id(3));
    let stamp = table.generation;
    assert_eq!(table.dispatch(1), Err(Error::ActiveGrant));
    assert_eq!(table.generation, stamp);

    let wake = table.park(0, &first).unwrap();
    let next = table.dispatch(0).unwrap().unwrap();
    assert_eq!(next.thread(), id(2));
    table.wake(0, &wake).unwrap();
    let stamp = table.generation;
    assert_eq!(
        table.finish(0, &first, Disposition::Retired),
        Err(Error::StaleGrant)
    );
    assert_eq!(table.dispatch(0), Err(Error::ActiveGrant));
    assert_eq!(table.generation, stamp);
    table.finish(0, &next, Disposition::Retired).unwrap();
    let resumed = table.dispatch(0).unwrap().unwrap();
    assert_eq!(resumed.thread(), id(1));
    // A CPU with a running grant and no ready work is still busy.
    assert_eq!(table.dispatch(0), Err(Error::ActiveGrant));
    table.finish(0, &resumed, Disposition::Retired).unwrap();
    assert!(table.dispatch(0).unwrap().is_none());

    table.finish(1, &remote, Disposition::Retired).unwrap();
    let next = table.dispatch(1).unwrap().unwrap();
    assert_eq!(next.thread(), id(4));
    let wake = table.park(1, &next).unwrap();
    assert!(table.dispatch(1).unwrap().is_none());
    table.wake(1, &wake).unwrap();
    let resumed = table.dispatch(1).unwrap().unwrap();
    table.finish(1, &resumed, Disposition::Retired).unwrap();
    assert!(table.is_drained());
}

#[test]
fn competing_dispatch_requests_can_mint_only_one_run_on_one_cpu() {
    use std::sync::{Barrier, Mutex};
    let mut table = Owners::<2, 1, 2>::new().unwrap();
    table.register(id(1), 1, 0).unwrap();
    table.register(id(2), 1, 0).unwrap();
    let table = Mutex::new(table);
    let start = Barrier::new(2);
    let (left, right) = std::thread::scope(|scope| {
        let left = scope.spawn(|| {
            start.wait();
            table.lock().unwrap().dispatch(0)
        });
        let right = scope.spawn(|| {
            start.wait();
            table.lock().unwrap().dispatch(0)
        });
        (left.join().unwrap(), right.join().unwrap())
    });
    let first = match (left, right) {
        (Ok(Some(run)), Err(Error::ActiveGrant)) | (Err(Error::ActiveGrant), Ok(Some(run))) => run,
        outcome => panic!("unexpected same-CPU authority: {outcome:?}"),
    };
    assert_eq!(first.thread(), id(1));
    let mut table = table.into_inner().unwrap();
    assert_eq!(table.generation, first.generation);
    table.finish(0, &first, Disposition::Retired).unwrap();
    let second = table.dispatch(0).unwrap().unwrap();
    assert_eq!(second.thread(), id(2));
    table.finish(0, &second, Disposition::Retired).unwrap();
    assert!(table.is_drained());
}

#[test]
fn balanced_admission_counts_live_run_and_respects_affinity_and_fifo() {
    let mut table = Owners::<6, 3, 3>::new().unwrap();
    assert_eq!(table.register_balanced(id(1), 0b111), Ok(0));
    assert_eq!(table.register_balanced(id(2), 0b111), Ok(1));
    let first = table.dispatch(0).unwrap().unwrap();
    // CPU 0 has no ready work but its actual Run still counts as load.
    assert_eq!(table.register_balanced(id(3), 0b111), Ok(2));
    assert_eq!(table.register_balanced(id(4), 0b011), Ok(0));
    assert_eq!(table.register_balanced(id(5), 0b011), Ok(1));
    let remote = table.dispatch(1).unwrap().unwrap();
    assert_eq!(remote.thread(), id(2));
    let wake = table.park(1, &remote).unwrap();
    // A blocked task remains owned but is no longer runnable load.
    assert_eq!(table.register_balanced(id(6), 0b110), Ok(1));
    table.wake(1, &wake).unwrap();
    table.finish(0, &first, Disposition::Retired).unwrap();
    for (cpu, expected) in [(0, &[4][..]), (1, &[5, 6, 2][..]), (2, &[3][..])] {
        for &thread in expected {
            let run = table.dispatch(cpu).unwrap().unwrap();
            assert_eq!(run.thread(), id(thread));
            table.finish(cpu, &run, Disposition::Retired).unwrap();
        }
        assert!(table.dispatch(cpu).unwrap().is_none());
    }
    assert!(table.is_drained());
}

#[test]
fn balanced_admission_accounts_for_inflight_rollback_without_moving_existing_work() {
    let mut table = Owners::<7, 2, 3>::new().unwrap();
    table.register(id(1), 3, 0).unwrap();
    table.register(id(2), 3, 0).unwrap();
    table.register(id(3), 3, 1).unwrap();
    let moving = table.begin_migration(id(1), 0, 1).unwrap();
    // Reservation preserves the original source's effective load and space.
    assert_eq!(table.runnable_load(0), 2);
    assert_eq!(table.register_balanced(id(4), 3), Ok(1));
    assert_eq!(table.register_balanced(id(5), 2), Ok(1));
    assert_eq!(table.register_balanced(id(6), 1), Ok(0));
    let stamp = table.generation;
    assert_eq!(table.register_balanced(id(7), 1), Err(Error::QueueFull));
    assert_eq!(table.generation, stamp);
    assert_eq!(table.reservations, [1, 0]);
    assert_eq!(table.accept(1, &moving), Err(Error::QueueFull));
    assert_eq!(table.reservations, [0, 0]);
    for (cpu, expected) in [(0, [1, 2, 6]), (1, [3, 4, 5])] {
        for thread in expected {
            let run = table.dispatch(cpu).unwrap().unwrap();
            assert_eq!(run.thread(), id(thread));
            table.finish(cpu, &run, Disposition::Retired).unwrap();
        }
    }
    assert!(table.is_drained());
}

#[test]
fn balanced_admission_failures_leave_generation_and_fifo_unchanged() {
    let mut table = Owners::<3, 2, 1>::new().unwrap();
    assert_eq!(table.register_balanced(id(1), 3), Ok(0));
    assert_eq!(table.register_balanced(id(2), 3), Ok(1));
    let stamp = table.generation;
    assert_eq!(
        table.register_balanced(id(3), 0),
        Err(Error::InvalidAffinity)
    );
    assert_eq!(
        table.register_balanced(id(3), 4),
        Err(Error::InvalidAffinity)
    );
    assert_eq!(table.register_balanced(id(1), 3), Err(Error::Duplicate));
    assert_eq!(table.register_balanced(id(3), 3), Err(Error::QueueFull));
    assert_eq!(table.generation, stamp);
    assert_eq!(table.find(id(3)), Err(Error::UnknownThread));
    let first = table.dispatch(0).unwrap().unwrap();
    assert_eq!(first.thread(), id(1));
    table.finish(0, &first, Disposition::Retired).unwrap();
    let next = table.dispatch(1).unwrap().unwrap();
    assert_eq!(next.thread(), id(2));
    table.finish(1, &next, Disposition::Retired).unwrap();
    table.generation = u64::MAX;
    assert_eq!(
        table.register_balanced(id(3), 3),
        Err(Error::GenerationExhausted)
    );
    assert!(table.is_drained());
    assert_eq!(table.generation, u64::MAX);

    let mut full = Owners::<1, 2, 2>::new().unwrap();
    assert_eq!(full.register_balanced(id(1), 2), Ok(1));
    let stamp = full.generation;
    assert_eq!(full.register_balanced(id(2), 1), Err(Error::TableFull));
    assert_eq!(full.generation, stamp);
    let run = full.dispatch(1).unwrap().unwrap();
    assert_eq!(run.thread(), id(1));
    full.finish(1, &run, Disposition::Retired).unwrap();
    assert!(full.is_drained());
}

#[test]
fn active_capacity_reserves_exact_continuation_and_releases_on_park() {
    let mut table = Owners::<3, 1, 1>::new().unwrap();
    table.register(id(1), 1, 0).unwrap();
    let original = table.dispatch(0).unwrap().unwrap();
    assert_eq!(table.runnable_load(0), 1);
    let stamp = table.generation;
    assert_eq!(table.register(id(2), 1, 0), Err(Error::QueueFull));
    assert_eq!(table.register_balanced(id(2), 1), Err(Error::QueueFull));
    assert_eq!(table.generation, stamp);
    table.finish(0, &original, Disposition::Ready).unwrap();
    assert_eq!(table.runnable_load(0), 1);
    let running = table.dispatch(0).unwrap().unwrap();
    assert_eq!(running.thread(), id(1));
    assert_eq!(
        table.finish(0, &original, Disposition::Ready),
        Err(Error::StaleGrant)
    );
    let wake = table.park(0, &running).unwrap();
    assert_eq!(table.runnable_load(0), 0);

    table.register_balanced(id(2), 1).unwrap();
    let stamp = table.generation;
    assert_eq!(table.validate_wake(0, &wake), Err(Error::QueueFull));
    assert_eq!(table.wake(0, &wake), Err(Error::QueueFull));
    assert_eq!(table.generation, stamp);
    let peer = table.dispatch(0).unwrap().unwrap();
    assert_eq!(peer.thread(), id(2));
    let stamp = table.generation;
    assert_eq!(table.validate_wake(0, &wake), Err(Error::QueueFull));
    assert_eq!(table.wake(0, &wake), Err(Error::QueueFull));
    assert_eq!(table.generation, stamp);
    table.finish(0, &peer, Disposition::Ready).unwrap();
    let peer = table.dispatch(0).unwrap().unwrap();
    table.finish(0, &peer, Disposition::Retired).unwrap();
    table.validate_wake(0, &wake).unwrap();
    table.wake(0, &wake).unwrap();
    let resumed = table.dispatch(0).unwrap().unwrap();
    assert_eq!(resumed.thread(), id(1));
    assert_eq!(table.wake(0, &wake), Err(Error::StaleGrant));
    assert_eq!(
        table.finish(0, &running, Disposition::Ready),
        Err(Error::StaleGrant)
    );
    table.finish(0, &resumed, Disposition::Retired).unwrap();
    assert!(table.is_drained());
}

#[test]
fn migration_rollback_accept_and_cancel_preserve_active_capacity() {
    let mut table = Owners::<5, 2, 2>::new().unwrap();
    for (thread, cpu) in [(1, 0), (2, 0), (3, 1), (4, 1)] {
        table.register(id(thread), 3, cpu).unwrap();
    }
    let source = table.dispatch(0).unwrap().unwrap();
    let destination = table.dispatch(1).unwrap().unwrap();
    let moving = table.begin_migration(id(2), 0, 1).unwrap();
    assert_eq!(table.reservations, [1, 0]);
    assert_eq!(table.runnable_load(0), 2);
    let stamp = table.generation;
    assert_eq!(table.register_balanced(id(5), 3), Err(Error::QueueFull));
    assert_eq!(table.accept(1, &moving), Err(Error::QueueFull));
    assert_eq!(table.generation, stamp);
    assert_eq!(table.reservations, [0, 0]);
    assert_eq!(table.runnable_load(0), 2);
    assert_eq!(table.accept(1, &moving), Err(Error::StaleGrant));

    let moving = table.begin_migration(id(2), 0, 1).unwrap();
    table.cancel(0, &moving).unwrap();
    assert_eq!(table.reservations, [0, 0]);
    assert_eq!(table.cancel(0, &moving), Err(Error::StaleGrant));
    table.finish(0, &source, Disposition::Ready).unwrap();
    let returned = table.dispatch(0).unwrap().unwrap();
    assert_eq!(returned.thread(), id(2));
    table.finish(0, &returned, Disposition::Ready).unwrap();

    let moving = table.begin_migration(id(2), 0, 1).unwrap();
    table.finish(1, &destination, Disposition::Retired).unwrap();
    table.accept(1, &moving).unwrap();
    assert_eq!(table.reservations, [0, 0]);
    assert_eq!(table.runnable_load(0), 1);
    assert_eq!(table.runnable_load(1), 2);
    assert_eq!(table.accept(1, &moving), Err(Error::StaleGrant));
    for (cpu, expected) in [(0, &[1][..]), (1, &[4, 2][..])] {
        for &thread in expected {
            let run = table.dispatch(cpu).unwrap().unwrap();
            assert_eq!(run.thread(), id(thread));
            table.finish(cpu, &run, Disposition::Retired).unwrap();
        }
    }
    assert!(table.is_drained());
}

#[test]
fn generation_exhaustion_does_not_consume_active_reserved_capacity() {
    let mut table = Owners::<1, 1, 1>::new().unwrap();
    table.register(id(1), 1, 0).unwrap();
    let run = table.dispatch(0).unwrap().unwrap();
    table.generation = u64::MAX;
    assert_eq!(
        table.finish(0, &run, Disposition::Ready),
        Err(Error::GenerationExhausted)
    );
    assert_eq!(table.runnable_load(0), 1);
    assert_eq!(table.dispatch(0), Err(Error::ActiveGrant));
    table.finish(0, &run, Disposition::Retired).unwrap();
    assert!(table.is_drained());
}

#[test]
fn draining_cpu_refuses_new_work_but_progresses_existing_exact_owners() {
    let mut table = Owners::<5, 2, 3>::new().unwrap();
    table.register(id(1), 3, 0).unwrap();
    table.register(id(2), 3, 0).unwrap();
    table.register(id(3), 3, 1).unwrap();
    let stamp = table.generation;
    assert_eq!(table.begin_drain(2), Err(Error::InvalidCpu));
    assert_eq!(table.complete_drain(0), Err(Error::WrongState));
    table.begin_drain(0).unwrap();
    assert_eq!(table.begin_drain(0), Err(Error::CpuUnavailable));
    assert_eq!(table.complete_drain(0), Err(Error::ActiveGrant));
    assert_eq!(table.register(id(4), 3, 0), Err(Error::CpuUnavailable));
    assert_eq!(
        table.register_balanced(id(4), 1),
        Err(Error::CpuUnavailable)
    );
    assert_eq!(
        table.begin_migration(id(3), 1, 0),
        Err(Error::CpuUnavailable)
    );
    assert_eq!(table.generation, stamp);
    assert_eq!(table.register_balanced(id(4), 3), Ok(1));

    let first = table.dispatch(0).unwrap().unwrap();
    assert_eq!(first.thread(), id(1));
    table.finish(0, &first, Disposition::Ready).unwrap();
    let second = table.dispatch(0).unwrap().unwrap();
    assert_eq!(second.thread(), id(2));
    table.finish(0, &second, Disposition::Retired).unwrap();
    let running = table.dispatch(0).unwrap().unwrap();
    assert_eq!(running.thread(), id(1));
    assert_eq!(table.complete_drain(0), Err(Error::ActiveGrant));
    let blocked = table.park(0, &running).unwrap();
    assert!(table.dispatch(0).unwrap().is_none());
    let stamp = table.generation;
    assert_eq!(table.complete_drain(0), Err(Error::ActiveGrant));
    assert_eq!(table.generation, stamp);
    table.validate_wake(0, &blocked).unwrap();
    table.wake(0, &blocked).unwrap();
    let resumed = table.dispatch(0).unwrap().unwrap();
    assert_eq!(table.wake(0, &blocked), Err(Error::StaleGrant));
    table.finish(0, &resumed, Disposition::Retired).unwrap();
    table.complete_drain(0).unwrap();
    assert_eq!(table.admission[0], Admission::Drained);
    assert_eq!(table.begin_drain(0), Err(Error::CpuUnavailable));
    assert_eq!(table.complete_drain(0), Err(Error::WrongState));
    assert!(table.dispatch(0).unwrap().is_none());
    assert_eq!(table.register(id(5), 3, 0), Err(Error::CpuUnavailable));
    assert_eq!(
        table.begin_migration(id(3), 1, 0),
        Err(Error::CpuUnavailable)
    );
    for thread in [3, 4] {
        let run = table.dispatch(1).unwrap().unwrap();
        assert_eq!(run.thread(), id(thread));
        table.finish(1, &run, Disposition::Retired).unwrap();
    }
    assert!(table.is_drained());
}

#[test]
fn drain_requires_resolution_of_inbound_and_outbound_migration_grants() {
    let mut table = Owners::<4, 3, 3>::new().unwrap();
    for thread in 1..=2 {
        table.register(id(thread), 7, 0).unwrap();
    }
    let inbound = table.begin_migration(id(1), 0, 1).unwrap();
    table.begin_drain(1).unwrap();
    assert_eq!(table.runnable_load(1), 0);
    // An empty destination is still related to the outstanding grant.
    assert_eq!(table.complete_drain(1), Err(Error::ActiveGrant));
    let stamp = table.generation;
    assert_eq!(table.accept(2, &inbound), Err(Error::NotOwner));
    assert_eq!(table.complete_drain(1), Err(Error::ActiveGrant));
    assert_eq!(table.accept(1, &inbound), Err(Error::CpuUnavailable));
    assert_eq!(table.accept(1, &inbound), Err(Error::StaleGrant));
    assert_eq!(table.generation, stamp);
    assert_eq!(table.reservations, [0, 0, 0]);
    table.complete_drain(1).unwrap();
    let first = table.dispatch(0).unwrap().unwrap();
    assert_eq!(first.thread(), id(1));
    table.finish(0, &first, Disposition::Retired).unwrap();

    table.begin_drain(0).unwrap();
    let outbound = table.begin_migration(id(2), 0, 2).unwrap();
    assert_eq!(table.complete_drain(0), Err(Error::ActiveGrant));
    let stamp = table.generation;
    table.cancel(0, &outbound).unwrap();
    assert_eq!(table.generation, stamp);
    assert_eq!(table.complete_drain(0), Err(Error::ActiveGrant));
    let entry = table.entry(table.find(id(2)).unwrap());
    let destination = table.least_loaded(entry.affinity).unwrap();
    assert_eq!(destination, 2);
    let later = table.begin_migration(entry.id, 0, destination).unwrap();
    assert_eq!(table.accept(destination, &outbound), Err(Error::StaleGrant));
    table.accept(destination, &later).unwrap();
    table.complete_drain(0).unwrap();
    assert_eq!(
        table.admission,
        [Admission::Drained, Admission::Drained, Admission::Eligible]
    );
    assert_eq!(table.reservations, [0, 0, 0]);
    let transferred = table.dispatch(2).unwrap().unwrap();
    assert_eq!(transferred.thread(), id(2));
    table.finish(2, &transferred, Disposition::Retired).unwrap();
    assert!(table.is_drained());
}

#[test]
fn draining_ready_uses_the_least_charged_allowed_queue_and_preserves_each_fifo() {
    let mut table = Owners::<8, 4, 3>::new().unwrap();
    // Queue three is empty but not allowed. Queue zero has an active run
    // and a ready peer. Queue two contains one previously admitted task.
    for (thread, cpu, affinity) in [
        (1, 0, 5),
        (2, 0, 1),
        (3, 1, 2),
        (4, 1, 7),
        (5, 1, 2),
        (6, 2, 4),
    ] {
        table.register(id(thread), affinity, cpu).unwrap();
    }
    let running = table.dispatch(0).unwrap().unwrap();
    table.begin_drain(1).unwrap();
    let ready = table.entry(table.find(id(4)).unwrap());
    let before = table.generation;
    let target = table.least_loaded(ready.affinity).unwrap();
    assert_eq!(target, 2);
    assert_eq!(
        table.begin_migration(ready.id, 0, target),
        Err(Error::NotOwner)
    );
    assert_eq!(
        table.begin_migration(running.thread(), 0, target),
        Err(Error::WrongState)
    );
    assert_eq!(table.generation, before);
    assert_eq!(table.reservations, [0; 4]);
    let grant = table.begin_migration(ready.id, 1, target).unwrap();
    assert_eq!(table.complete_drain(1), Err(Error::ActiveGrant));
    assert_eq!(table.accept(3, &grant), Err(Error::NotOwner));
    table.accept(target, &grant).unwrap();
    assert_eq!(table.generation, before + 2);
    assert_eq!(table.reservations, [0; 4]);
    assert_eq!(table.accept(target, &grant), Err(Error::StaleGrant));
    table.finish(0, &running, Disposition::Retired).unwrap();
    for (cpu, fifo) in [(1, &[3, 5][..]), (2, &[6, 4][..]), (0, &[2][..])] {
        for &thread in fifo {
            let run = table.dispatch(cpu).unwrap().unwrap();
            assert_eq!(run.thread(), id(thread));
            table.finish(cpu, &run, Disposition::Retired).unwrap();
        }
    }
    table.complete_drain(1).unwrap();
    assert!(table.is_drained());
}

#[test]
fn draining_placement_refuses_exhausted_and_unavailable_destinations_before_removal() {
    let mut table = Owners::<5, 3, 2>::new().unwrap();
    table.register(id(1), 3, 0).unwrap();
    table.register(id(2), 1, 0).unwrap();
    table.register(id(3), 2, 1).unwrap();
    table.register(id(4), 2, 1).unwrap();
    table.begin_drain(0).unwrap();
    let ready = table.entry(table.find(id(1)).unwrap());
    let pinned = table.entry(table.find(id(2)).unwrap());
    let stamp = table.generation;
    assert_eq!(
        table.least_loaded(pinned.affinity),
        Err(Error::CpuUnavailable)
    );
    assert_eq!(table.least_loaded(ready.affinity), Err(Error::QueueFull));
    table.begin_drain(1).unwrap();
    assert_eq!(
        table.least_loaded(ready.affinity),
        Err(Error::CpuUnavailable)
    );
    assert_eq!(
        table.begin_migration(ready.id, 0, 1),
        Err(Error::CpuUnavailable)
    );
    assert_eq!(table.generation, stamp);
    assert_eq!(table.reservations, [0; 3]);
    assert_eq!(
        table.entry(table.find(ready.id).unwrap()).state,
        ready.state
    );
    for (queue, fifo) in [(0, [1, 2]), (1, [3, 4])] {
        for thread in fifo {
            let run = table.dispatch(queue).unwrap().unwrap();
            assert_eq!(run.thread(), id(thread));
            table.finish(queue, &run, Disposition::Retired).unwrap();
        }
        table.complete_drain(queue).unwrap();
    }
    assert!(table.is_drained());
}

#[test]
fn draining_grant_rolls_back_on_late_capacity_or_admission_loss_at_the_exact_old_order() {
    for close in [false, true] {
        let mut table = Owners::<6, 3, 3>::new().unwrap();
        for thread in 1..=3 {
            table.register(id(thread), 7, 2).unwrap();
        }
        table.begin_drain(2).unwrap();
        let ready = table.entry(table.find(id(2)).unwrap());
        let target = table.least_loaded(ready.affinity).unwrap();
        assert_eq!(target, 0);
        let moving = table.begin_migration(ready.id, 2, target).unwrap();
        assert_eq!(table.reservations, [0, 0, 1]);
        let error = if close {
            table.begin_drain(target).unwrap();
            Error::CpuUnavailable
        } else {
            for thread in 4..=6 {
                table.register(id(thread), 1, target).unwrap();
            }
            Error::QueueFull
        };
        let stamp = table.generation;
        assert_eq!(table.accept(target, &moving), Err(error));
        assert_eq!(table.generation, stamp);
        assert_eq!(table.reservations, [0; 3]);
        assert_eq!(
            table.entry(table.find(ready.id).unwrap()).state,
            ready.state
        );
        assert_eq!(table.accept(target, &moving), Err(Error::StaleGrant));
        let new_target = table.least_loaded(ready.affinity).unwrap();
        assert_eq!(new_target, 1);
        for thread in 1..=3 {
            let run = table.dispatch(2).unwrap().unwrap();
            assert_eq!(run.thread(), id(thread));
            table.finish(2, &run, Disposition::Retired).unwrap();
        }
        table.complete_drain(2).unwrap();
        if close {
            table.complete_drain(target).unwrap();
        } else {
            for thread in 4..=6 {
                let run = table.dispatch(target).unwrap().unwrap();
                assert_eq!(run.thread(), id(thread));
                table.finish(target, &run, Disposition::Retired).unwrap();
            }
        }
        assert!(table.is_drained());
    }
}

#[test]
fn logical_drain_is_terminal_and_preserves_exact_single_cpu_teardown() {
    let mut table = Owners::<2, 1, 2>::new().unwrap();
    table.register_balanced(id(1), 1).unwrap();
    table.begin_drain(0).unwrap();
    let run = table.dispatch(0).unwrap().unwrap();
    let blocked = table.park(0, &run).unwrap();
    assert_eq!(table.complete_drain(0), Err(Error::ActiveGrant));
    table.revoke_inactive(0).unwrap();
    assert_eq!(table.wake(0, &blocked), Err(Error::UnknownThread));
    assert_eq!(table.admission[0], Admission::Draining);
    table.generation = u64::MAX;
    table.complete_drain(0).unwrap();
    assert!(table.is_drained());
    assert_eq!(
        table.register_balanced(id(2), 1),
        Err(Error::CpuUnavailable)
    );
    assert_eq!(table.register(id(2), 1, 0), Err(Error::CpuUnavailable));
    assert_eq!(table.generation, u64::MAX);
    assert_eq!(table.admission[0], Admission::Drained);
}

#[test]
fn child_preflight_preserves_the_actual_parent_first_fifo_and_generation() {
    let mut table = Owners::<4, 1, 2>::new().unwrap();
    table.register(id(1), 1, 0).unwrap();
    let parent = table.dispatch(0).unwrap().unwrap();
    let stamp = table.generation;
    assert_eq!(
        table.validate_child_after_return(0, &parent, id(2), 1, 0),
        Ok(())
    );
    assert_eq!(
        table.validate_child_after_return(0, &parent, id(2), 1, 0),
        Ok(())
    );
    assert_eq!(table.generation, stamp);
    assert_eq!(table.find(id(2)), Err(Error::UnknownThread));
    publish_child(&mut table, 0, &parent, id(2), 1).unwrap();
    assert_eq!(table.generation, stamp + 2);
    let resumed = table.dispatch(0).unwrap().unwrap();
    assert_eq!(resumed.thread(), id(1));
    let stamp = table.generation;
    assert_eq!(
        table.validate_child_after_return(0, &parent, id(3), 1, 0),
        Err(Error::StaleGrant)
    );
    assert_eq!(table.generation, stamp);
    table.finish(0, &resumed, Disposition::Retired).unwrap();
    let child = table.dispatch(0).unwrap().unwrap();
    assert_eq!(child.thread(), id(2));
    table.finish(0, &child, Disposition::Retired).unwrap();
    assert!(table.is_drained());
}

#[test]
fn child_preflight_rejects_capacity_affinity_and_wrong_owner_without_mutation() {
    let mut table = Owners::<4, 2, 2>::new().unwrap();
    table.register(id(1), 3, 0).unwrap();
    table.register(id(2), 3, 0).unwrap();
    table.register(id(3), 3, 1).unwrap();
    let parent = table.dispatch(0).unwrap().unwrap();
    let stamp = table.generation;
    assert_eq!(
        table.validate_child_after_return(1, &parent, id(4), 3, 1),
        Err(Error::NotOwner)
    );
    assert_eq!(
        table.validate_child_after_return(0, &parent, id(2), 1, 0),
        Err(Error::Duplicate)
    );
    assert_eq!(
        table.validate_child_after_return(0, &parent, id(4), 0, 0),
        Err(Error::InvalidAffinity)
    );
    assert_eq!(
        table.validate_child_after_return(0, &parent, id(4), 2, 0),
        Err(Error::ForbiddenCpu)
    );
    assert_eq!(
        table.validate_child_after_return(0, &parent, id(4), 3, 0),
        Err(Error::QueueFull)
    );
    assert_eq!(table.generation, stamp);
    assert_eq!(table.find(id(4)), Err(Error::UnknownThread));
    table.finish(0, &parent, Disposition::Ready).unwrap();
    for (cpu, expected) in [(0, &[2, 1][..]), (1, &[3][..])] {
        for &thread in expected {
            let run = table.dispatch(cpu).unwrap().unwrap();
            assert_eq!(run.thread(), id(thread));
            table.finish(cpu, &run, Disposition::Retired).unwrap();
        }
    }
    assert!(table.is_drained());
}

#[test]
fn child_preflight_requires_both_publication_stamps_without_wrapping() {
    let mut exhausted = Owners::<2, 1, 2>::new().unwrap();
    exhausted.register(id(1), 1, 0).unwrap();
    let parent = exhausted.dispatch(0).unwrap().unwrap();
    exhausted.generation = u64::MAX - 1;
    assert_eq!(
        exhausted.validate_child_after_return(0, &parent, id(2), 1, 0),
        Err(Error::GenerationExhausted)
    );
    assert_eq!(exhausted.generation, u64::MAX - 1);
    assert_eq!(exhausted.find(id(2)), Err(Error::UnknownThread));
    // Returning the only current continuation uses its own remaining stamp.
    exhausted.finish(0, &parent, Disposition::Ready).unwrap();
    assert_eq!(exhausted.generation, u64::MAX);
    exhausted.revoke_inactive(0).unwrap();
    assert!(exhausted.is_drained());

    let mut exact = Owners::<2, 1, 2>::new().unwrap();
    exact.register(id(1), 1, 0).unwrap();
    let parent = exact.dispatch(0).unwrap().unwrap();
    exact.generation = u64::MAX - 2;
    assert_eq!(
        exact.validate_child_after_return(0, &parent, id(2), 1, 0),
        Ok(())
    );
    assert_eq!(exact.generation, u64::MAX - 2);
    publish_child(&mut exact, 0, &parent, id(2), 1).unwrap();
    assert_eq!(exact.generation, u64::MAX);
    assert_eq!(exact.ready[0].len, 2);
    assert_eq!(exact.ready[0].slots[exact.ready[0].index(0)], Some(id(1)));
    assert_eq!(exact.ready[0].slots[exact.ready[0].index(1)], Some(id(2)));
    exact.revoke_inactive(0).unwrap();
    assert!(exact.is_drained());
}

#[test]
fn child_publication_preserves_queued_peers_and_rejects_replayed_parent() {
    let mut table = Owners::<4, 1, 4>::new().unwrap();
    for thread in 1..=3 {
        table.register(id(thread), 1, 0).unwrap();
    }
    let parent = table.dispatch(0).unwrap().unwrap();
    let stamp = table.generation;
    assert_eq!(publish_child(&mut table, 0, &parent, id(4), 1), Ok(()));
    assert_eq!(table.generation, stamp + 2);
    assert_eq!(
        publish_child(&mut table, 0, &parent, id(4), 1),
        Err(Error::StaleGrant)
    );
    assert_eq!(table.generation, stamp + 2);
    for expected in [2, 3, 1, 4] {
        let run = table.dispatch(0).unwrap().unwrap();
        assert_eq!(run.thread(), id(expected));
        table.finish(0, &run, Disposition::Retired).unwrap();
    }
    assert!(table.is_drained());
}

#[test]
fn child_publication_rejects_exact_capacity_and_stamp_boundaries_without_partial_return() {
    let mut table = Owners::<3, 2, 2>::new().unwrap();
    table.register(id(1), 3, 0).unwrap();
    table.register(id(2), 3, 0).unwrap();
    let parent = table.dispatch(0).unwrap().unwrap();
    let stamp = table.generation;
    assert_eq!(
        publish_child(&mut table, 1, &parent, id(3), 3),
        Err(Error::NotOwner)
    );
    assert_eq!(
        publish_child(&mut table, 0, &parent, id(2), 3),
        Err(Error::Duplicate)
    );
    assert_eq!(
        publish_child(&mut table, 0, &parent, id(3), 2),
        Err(Error::ForbiddenCpu)
    );
    assert_eq!(
        publish_child(&mut table, 0, &parent, id(3), 3),
        Err(Error::QueueFull)
    );
    assert_eq!(table.generation, stamp);
    assert!(table.running_index(0, &parent).is_ok());
    assert_eq!(table.find(id(3)), Err(Error::UnknownThread));
    table.finish(0, &parent, Disposition::Retired).unwrap();
    let parent = table.dispatch(0).unwrap().unwrap();
    table.generation = u64::MAX - 1;
    assert_eq!(
        publish_child(&mut table, 0, &parent, id(3), 3),
        Err(Error::GenerationExhausted)
    );
    assert_eq!(table.generation, u64::MAX - 1);
    assert!(table.ready[0].is_empty());
    assert!(table.running_index(0, &parent).is_ok());
    assert_eq!(table.find(id(3)), Err(Error::UnknownThread));
    table.finish(0, &parent, Disposition::Retired).unwrap();
    assert!(table.is_drained());
}

#[test]
fn wake_claim_reserves_capacity_and_cancel_preserves_exact_block_and_fifo() {
    let mut table = Owners::<3, 1, 2>::new().unwrap();
    table.register(id(1), 1, 0).unwrap();
    let reader = table.dispatch(0).unwrap().unwrap();
    let wake = table.park(0, &reader).unwrap();
    table.register(id(2), 1, 0).unwrap();
    let stamp = table.generation;
    let claim = table.reserve_wake(0, &wake).unwrap();
    assert_eq!(table.runnable_load(0), 2);
    assert_eq!(table.generation, stamp);
    assert_eq!(table.ready[0].len, 1);
    assert_eq!(table.reserve_wake(0, &wake), Err(Error::StaleGrant));
    assert_eq!(table.validate_wake(0, &wake), Err(Error::StaleGrant));
    assert_eq!(table.wake(0, &wake), Err(Error::StaleGrant));
    assert_eq!(table.register(id(3), 1, 0), Err(Error::QueueFull));
    assert_eq!(table.revoke_inactive(0), Err(Error::ActiveGrant));
    table.cancel_wake(0, claim).unwrap();
    assert!(table.blocked_index(0, &wake).is_ok());
    assert_eq!(table.generation, stamp);
    assert_eq!(table.runnable_load(0), 1);
    let claim = table.reserve_wake(0, &wake).unwrap();
    table.commit_wake(0, claim).unwrap();
    assert_eq!(table.generation, stamp + 1);
    for expected in [2, 1] {
        let run = table.dispatch(0).unwrap().unwrap();
        assert_eq!(run.thread(), id(expected));
        table.finish(0, &run, Disposition::Retired).unwrap();
    }
    assert!(table.is_drained());
}

#[test]
fn wake_claim_exact_lifetime_rejects_invalid_resolution_and_can_finish_drain() {
    let mut table = Owners::<2, 2, 2>::new().unwrap();
    table.register(id(1), 3, 0).unwrap();
    let old = table.dispatch(0).unwrap().unwrap();
    let old_wake = table.park(0, &old).unwrap();
    let old_claim = table.reserve_wake(0, &old_wake).unwrap();
    table.commit_wake(0, old_claim).unwrap();
    let current = table.dispatch(0).unwrap().unwrap();
    let wake = table.park(0, &current).unwrap();
    let stamp = table.generation;
    assert_eq!(table.reserve_wake(1, &wake), Err(Error::NotOwner));
    assert_eq!(table.reserve_wake(0, &old_wake), Err(Error::StaleGrant));
    let claim = table.reserve_wake(0, &wake).unwrap();
    assert_eq!(
        table.cancel_wake(1, WakeClaim { wake }),
        Err(Error::NotOwner)
    );
    assert_eq!(
        table.commit_wake(0, WakeClaim { wake: old_wake }),
        Err(Error::StaleGrant)
    );
    assert_eq!(table.generation, stamp);
    table.begin_drain(0).unwrap();
    assert_eq!(table.complete_drain(0), Err(Error::ActiveGrant));
    table.commit_wake(0, claim).unwrap();
    let run = table.dispatch(0).unwrap().unwrap();
    table.finish(0, &run, Disposition::Retired).unwrap();
    table.complete_drain(0).unwrap();
    assert!(table.is_drained());
}

#[test]
fn wake_and_child_claims_conserve_shared_future_stamp_capacity() {
    let mut table = Owners::<5, 2, 2>::new().unwrap();
    table.register(id(1), 3, 0).unwrap();
    table.register(id(2), 3, 1).unwrap();
    let parent = table.dispatch(0).unwrap().unwrap();
    let reader = table.dispatch(1).unwrap().unwrap();
    let wake = table.park(1, &reader).unwrap();
    table.generation = u64::MAX - 3;
    let child = table
        .reserve_child_after_return(0, &parent, id(3), 3, 0)
        .unwrap();
    let claim = table.reserve_wake(1, &wake).unwrap();
    assert_eq!(table.register(id(4), 3, 1), Err(Error::GenerationExhausted));
    assert_eq!(table.generation, u64::MAX - 3);
    table.cancel_wake(1, claim).unwrap();
    assert_eq!(table.generation, u64::MAX - 3);
    let claim = table.reserve_wake(1, &wake).unwrap();
    table.commit_wake(1, claim).unwrap();
    assert_eq!(table.generation, u64::MAX - 2);
    assert_eq!(table.dispatch(1), Err(Error::GenerationExhausted));
    table.commit_child_after_return(0, &parent, child).unwrap();
    assert_eq!(table.generation, u64::MAX);
    assert_eq!(table.ready[0].slots[table.ready[0].index(0)], Some(id(1)));
    assert_eq!(table.ready[0].slots[table.ready[0].index(1)], Some(id(3)));
    assert_eq!(table.ready[1].slots[table.ready[1].index(0)], Some(id(2)));
}

#[test]
fn pending_child_reserves_slot_and_rejects_separate_parent_disposition_until_cancel() {
    let mut table = Owners::<4, 1, 2>::new().unwrap();
    table.register(id(1), 1, 0).unwrap();
    let parent = table.dispatch(0).unwrap().unwrap();
    let stamp = table.generation;
    let grant = table
        .reserve_child_after_return(0, &parent, id(2), 1, 0)
        .unwrap();
    assert_eq!(table.generation, stamp);
    assert_eq!(table.runnable_load(0), 2);
    assert!(table.ready[0].is_empty());
    assert_eq!(table.dispatch(0), Err(Error::ActiveGrant));
    assert_eq!(
        table.finish(0, &parent, Disposition::Ready),
        Err(Error::ActiveGrant)
    );
    assert_eq!(
        table.finish(0, &parent, Disposition::Retired),
        Err(Error::ActiveGrant)
    );
    assert_eq!(
        table.reserve_return_with_wake(0, &parent, None),
        Err(Error::ActiveGrant)
    );
    assert_eq!(table.park(0, &parent), Err(Error::ActiveGrant));
    assert_eq!(
        table.validate_return_with_wake(0, &parent, None),
        Err(Error::ActiveGrant)
    );
    assert_eq!(
        table.reserve_child_after_return(0, &parent, id(3), 1, 0),
        Err(Error::ActiveGrant)
    );
    assert_eq!(table.register(id(3), 1, 0), Err(Error::QueueFull));
    assert_eq!(table.register(id(2), 1, 0), Err(Error::Duplicate));
    assert_eq!(table.revoke_inactive(0), Err(Error::ActiveGrant));
    table.cancel_child(0, &parent, grant).unwrap();
    assert_eq!(table.generation, stamp);
    assert_eq!(table.runnable_load(0), 1);
    assert_eq!(table.find(id(2)), Err(Error::UnknownThread));
    table.register(id(3), 1, 0).unwrap();
    table.finish(0, &parent, Disposition::Ready).unwrap();
    for expected in [3, 1] {
        let run = table.dispatch(0).unwrap().unwrap();
        assert_eq!(run.thread(), id(expected));
        table.finish(0, &run, Disposition::Retired).unwrap();
    }
    assert!(table.is_drained());
}

#[test]
fn pending_child_protects_two_future_stamps_from_ordinary_peers() {
    let mut table = Owners::<6, 2, 3>::new().unwrap();
    table.register(id(1), 3, 0).unwrap();
    table.register(id(2), 3, 1).unwrap();
    let sleeper = table.dispatch(1).unwrap().unwrap();
    let wake = table.park(1, &sleeper).unwrap();
    table.register(id(3), 3, 1).unwrap();
    let parent = table.dispatch(0).unwrap().unwrap();
    table.generation = u64::MAX - 2;
    let grant = table
        .reserve_child_after_return(0, &parent, id(4), 3, 0)
        .unwrap();
    assert_eq!(table.generation, u64::MAX - 2);
    assert_eq!(table.dispatch(1), Err(Error::GenerationExhausted));
    assert_eq!(
        table.validate_wake(1, &wake),
        Err(Error::GenerationExhausted)
    );
    assert_eq!(table.wake(1, &wake), Err(Error::GenerationExhausted));
    assert_eq!(table.register(id(5), 3, 1), Err(Error::GenerationExhausted));
    assert_eq!(table.find(id(5)), Err(Error::UnknownThread));
    assert_eq!(table.generation, u64::MAX - 2);
    assert!(table.blocked_index(1, &wake).is_ok());
    table.commit_child_after_return(0, &parent, grant).unwrap();
    assert_eq!(table.generation, u64::MAX);
    assert_eq!(table.ready[0].slots[table.ready[0].index(0)], Some(id(1)));
    assert_eq!(table.ready[0].slots[table.ready[0].index(1)], Some(id(4)));
    assert_eq!(table.ready[1].slots[table.ready[1].index(0)], Some(id(3)));
}

#[test]
fn two_pending_children_conserve_independent_cpu_slots_and_shared_stamp_capacity() {
    let mut table = Owners::<4, 2, 2>::new().unwrap();
    table.register(id(1), 3, 0).unwrap();
    table.register(id(2), 3, 1).unwrap();
    let first = table.dispatch(0).unwrap().unwrap();
    let second = table.dispatch(1).unwrap().unwrap();
    table.generation = u64::MAX - 4;
    let first_grant = table
        .reserve_child_after_return(0, &first, id(3), 3, 0)
        .unwrap();
    let second_grant = table
        .reserve_child_after_return(1, &second, id(4), 3, 1)
        .unwrap();
    assert_eq!(table.runnable_load(0), 2);
    assert_eq!(table.runnable_load(1), 2);
    assert_eq!(table.generation, u64::MAX - 4);
    table
        .commit_child_after_return(0, &first, first_grant)
        .unwrap();
    assert_eq!(table.generation, u64::MAX - 2);
    assert_eq!(table.dispatch(0), Err(Error::GenerationExhausted));
    table
        .commit_child_after_return(1, &second, second_grant)
        .unwrap();
    assert_eq!(table.generation, u64::MAX);
    for (cpu, expected) in [(0, [1, 3]), (1, [2, 4])] {
        assert_eq!(table.ready[cpu].len, 2);
        for (offset, thread) in expected.into_iter().enumerate() {
            assert_eq!(
                table.ready[cpu].slots[table.ready[cpu].index(offset)],
                Some(id(thread))
            );
        }
    }
}

#[test]
fn remote_child_does_not_charge_its_full_parent_queue_twice() {
    let mut table = Owners::<4, 2, 1>::new().unwrap();
    table.register(id(1), 2, 1).unwrap();
    let parent = table.dispatch(1).unwrap().unwrap();
    let before = table.generation;
    assert_eq!(parent.queue(), 1);
    table
        .validate_child_after_return(1, &parent, id(2), 1, 0)
        .unwrap();
    let grant = table
        .reserve_child_after_return(1, &parent, id(2), 1, 0)
        .unwrap();
    assert_eq!(table.generation, before);
    assert_eq!(table.runnable_load(0), 1);
    assert_eq!(table.runnable_load(1), 1);
    assert_eq!(table.dispatch(0), Ok(None));
    assert_eq!(table.register(id(3), 1, 0), Err(Error::QueueFull));
    assert_eq!(
        table.finish(1, &parent, Disposition::Ready),
        Err(Error::ActiveGrant)
    );
    assert_eq!(table.park(1, &parent), Err(Error::ActiveGrant));
    assert_eq!(
        table.reserve_child_after_return(1, &parent, id(3), 1, 0),
        Err(Error::ActiveGrant)
    );
    table.commit_child_after_return(1, &parent, grant).unwrap();
    assert_eq!(table.generation, before + 2);
    assert_eq!(
        table.entry(table.find(id(1)).unwrap()).state,
        State::Ready {
            cpu: 1,
            order: before + 1
        }
    );
    assert_eq!(
        table.entry(table.find(id(2)).unwrap()).state,
        State::Ready {
            cpu: 0,
            order: before + 2
        }
    );
    for (queue, expected) in [(0, 2), (1, 1)] {
        let run = table.dispatch(queue).unwrap().unwrap();
        assert_eq!(run.thread(), id(expected));
        table.finish(queue, &run, Disposition::Retired).unwrap();
    }
    assert!(table.is_drained());
}

#[test]
fn remote_child_denials_leave_the_active_parent_and_destination_fifo_unchanged() {
    let mut table = Owners::<5, 2, 2>::new().unwrap();
    table.register(id(1), 2, 1).unwrap();
    table.register(id(2), 1, 0).unwrap();
    table.register(id(3), 1, 0).unwrap();
    let parent = table.dispatch(1).unwrap().unwrap();
    let stamp = table.generation;
    for (cpu, affinity, error) in [
        (0, 1, Error::QueueFull),
        (0, 2, Error::ForbiddenCpu),
        (2, 1, Error::InvalidCpu),
    ] {
        assert_eq!(
            table.reserve_child_after_return(1, &parent, id(4), affinity, cpu),
            Err(error)
        );
        assert_eq!(table.generation, stamp);
        assert_eq!(table.find(id(4)), Err(Error::UnknownThread));
        assert_eq!(table.verify_running(1, &parent), Ok(()));
    }
    for expected in [2, 3] {
        let next = table.dispatch(0).unwrap().unwrap();
        assert_eq!(next.thread(), id(expected));
        table.finish(0, &next, Disposition::Retired).unwrap();
    }
    table.begin_drain(0).unwrap();
    assert_eq!(
        table.reserve_child_after_return(1, &parent, id(4), 1, 0),
        Err(Error::CpuUnavailable)
    );
    table.complete_drain(0).unwrap();
    table.finish(1, &parent, Disposition::Retired).unwrap();
    assert!(table.is_drained());
}

#[test]
fn remote_child_grant_binds_both_queues_and_cancellation_releases_only_the_child() {
    let mut table = Owners::<5, 3, 1>::new().unwrap();
    table.register(id(1), 2, 1).unwrap();
    let parent = table.dispatch(1).unwrap().unwrap();
    let stamp = table.generation;
    let exact = table
        .reserve_child_after_return(1, &parent, id(2), 7, 0)
        .unwrap();
    for child_cpu in [1, 2, 256] {
        let forged = ChildGrant { child_cpu, ..exact };
        assert_eq!(
            table.commit_child_after_return(1, &parent, forged),
            Err(Error::StaleGrant)
        );
        let forged = ChildGrant { child_cpu, ..exact };
        assert_eq!(
            table.cancel_child(1, &parent, forged),
            Err(Error::StaleGrant)
        );
    }
    let wrong_owner = ChildGrant {
        parent_cpu: 0,
        ..exact
    };
    assert_eq!(
        table.cancel_child(1, &parent, wrong_owner),
        Err(Error::NotOwner)
    );
    let old = ChildGrant {
        parent_generation: parent.generation - 1,
        ..exact
    };
    assert_eq!(
        table.commit_child_after_return(1, &parent, old),
        Err(Error::StaleGrant)
    );
    assert_eq!(table.runnable_load(0), 1);
    assert_eq!(table.runnable_load(1), 1);
    assert_eq!(table.runnable_load(2), 0);
    assert_eq!(table.generation, stamp);
    table.begin_drain(0).unwrap();
    table.begin_drain(1).unwrap();
    for cpu in [0, 1] {
        assert_eq!(table.complete_drain(cpu), Err(Error::ActiveGrant));
    }
    table.cancel_child(1, &parent, exact).unwrap();
    assert_eq!(table.generation, stamp);
    assert_eq!(table.runnable_load(0), 0);
    table.complete_drain(0).unwrap();
    assert_eq!(table.complete_drain(1), Err(Error::ActiveGrant));
    table.finish(1, &parent, Disposition::Retired).unwrap();
    table.complete_drain(1).unwrap();
    assert!(table.is_drained());
}

#[test]
fn remote_pending_child_preserves_queue_capacity_across_drain_and_rollback() {
    let mut table = Owners::<6, 2, 2>::new().unwrap();
    table.register(id(1), 2, 1).unwrap();
    table.register(id(2), 3, 0).unwrap();
    table.register(id(3), 2, 1).unwrap();
    let moving = table.begin_migration(id(2), 0, 1).unwrap();
    let parent = table.dispatch(1).unwrap().unwrap();
    let pending = table
        .reserve_child_after_return(1, &parent, id(4), 1, 0)
        .unwrap();
    assert_eq!(table.register(id(5), 1, 0), Err(Error::QueueFull));
    assert_eq!(table.accept(1, &moving), Err(Error::QueueFull));
    assert_eq!(table.accept(1, &moving), Err(Error::StaleGrant));
    table.begin_drain(0).unwrap();
    table.begin_drain(1).unwrap();
    table
        .commit_child_after_return(1, &parent, pending)
        .unwrap();
    for (cpu, fifo) in [(0, [2, 4]), (1, [3, 1])] {
        for expected in fifo {
            let next = table.dispatch(cpu).unwrap().unwrap();
            assert_eq!(next.thread(), id(expected));
            table.finish(cpu, &next, Disposition::Retired).unwrap();
        }
        table.complete_drain(cpu).unwrap();
    }
    assert!(table.is_drained());
}

#[test]
fn production_route_registration_does_not_allow_child_placement_on_parked_or_absent_queues() {
    let mut table = Owners::<2, 3, 2>::for_boot([None, Some(2), None]).unwrap();
    table.register(id(1), 1, 0).unwrap();
    let parent = table.dispatch(0).unwrap().unwrap();
    assert_eq!(
        table.reserve_child_after_return(0, &parent, id(2), 2, 1),
        Err(Error::CpuUnavailable)
    );
    assert_eq!(
        table.reserve_child_after_return(0, &parent, id(2), 4, 2),
        Err(Error::InvalidCpu)
    );
    publish_child(&mut table, 0, &parent, id(2), 1).unwrap();
    for expected in [1, 2] {
        let run = table.dispatch(0).unwrap().unwrap();
        assert_eq!(run.thread(), id(expected));
        table.finish(0, &run, Disposition::Retired).unwrap();
    }
    assert!(table.is_drained());
}

#[test]
fn pending_child_cancel_restores_stamp_capacity_and_drain_allows_existing_grant() {
    let mut table = Owners::<4, 2, 2>::new().unwrap();
    table.register(id(1), 3, 0).unwrap();
    table.register(id(2), 3, 1).unwrap();
    let parent = table.dispatch(0).unwrap().unwrap();
    let peer = table.dispatch(1).unwrap().unwrap();
    let grant = table
        .reserve_child_after_return(0, &parent, id(3), 3, 0)
        .unwrap();
    let stamp = table.generation;
    let foreign = ChildGrant {
        child: id(3),
        parent: id(1),
        parent_cpu: 1,
        child_cpu: 0,
        parent_generation: parent.generation,
    };
    assert_eq!(
        table.cancel_child(0, &parent, foreign),
        Err(Error::NotOwner)
    );
    let stale = ChildGrant {
        child: id(3),
        parent: id(1),
        parent_cpu: 0,
        child_cpu: 0,
        parent_generation: parent.generation - 1,
    };
    assert_eq!(
        table.commit_child_after_return(0, &parent, stale),
        Err(Error::StaleGrant)
    );
    assert_eq!(table.generation, stamp);
    table.cancel_child(0, &parent, grant).unwrap();
    assert_eq!(table.generation, stamp);
    table.generation = u64::MAX - 2;
    let grant = table
        .reserve_child_after_return(0, &parent, id(3), 3, 0)
        .unwrap();
    assert_eq!(
        table.finish(1, &peer, Disposition::Ready),
        Err(Error::GenerationExhausted)
    );
    table.cancel_child(0, &parent, grant).unwrap();
    table.finish(1, &peer, Disposition::Ready).unwrap();
    table.finish(0, &parent, Disposition::Ready).unwrap();
    assert_eq!(table.generation, u64::MAX);

    let mut draining = Owners::<2, 1, 2>::new().unwrap();
    draining.register(id(1), 1, 0).unwrap();
    let parent = draining.dispatch(0).unwrap().unwrap();
    let grant = draining
        .reserve_child_after_return(0, &parent, id(2), 1, 0)
        .unwrap();
    draining.begin_drain(0).unwrap();
    assert_eq!(draining.complete_drain(0), Err(Error::ActiveGrant));
    draining
        .commit_child_after_return(0, &parent, grant)
        .unwrap();
    for expected in [1, 2] {
        let run = draining.dispatch(0).unwrap().unwrap();
        assert_eq!(run.thread(), id(expected));
        draining.finish(0, &run, Disposition::Retired).unwrap();
    }
    draining.complete_drain(0).unwrap();
    assert!(draining.is_drained());
}

#[test]
fn endpoint_close_reserves_remote_receiver_until_broken_result_is_installed() {
    let mut table = Owners::<3, 2, 1>::new().unwrap();
    table.register(id(1), 3, 1).unwrap();
    let receiver = table.dispatch(1).unwrap().unwrap();
    let peer = table.park(1, &receiver).unwrap();
    assert_eq!(peer.destination(), 1);
    table.register(id(2), 2, 1).unwrap();
    assert_eq!(
        table.reserve_wake(peer.destination(), &peer),
        Err(Error::QueueFull)
    );
    let busy = table.dispatch(1).unwrap().unwrap();
    table.finish(1, &busy, Disposition::Retired).unwrap();
    let claim = table.reserve_wake(peer.destination(), &peer).unwrap();
    assert!(table.dispatch(1).unwrap().is_none());
    assert_eq!(table.register(id(3), 2, 1), Err(Error::QueueFull));
    table.commit_wake(peer.destination(), claim).unwrap();
    assert!(table.dispatch(0).unwrap().is_none());
    let resumed = table.dispatch(1).unwrap().unwrap();
    assert_eq!(resumed.thread(), id(1));
    table.finish(1, &resumed, Disposition::Retired).unwrap();
    assert!(table.is_drained());
}

#[test]
fn remote_pair_rejects_old_routes_and_protects_publication_budget_during_drain() {
    for replied in [false, true] {
        let mut table = Owners::<4, 3, 2>::new().unwrap();
        table.register(id(1), 3, 1).unwrap();
        let first = table.dispatch(1).unwrap().unwrap();
        let old = table.park(1, &first).unwrap();
        table.wake(1, &old).unwrap();
        let receiver = table.dispatch(1).unwrap().unwrap();
        let peer = table.park(1, &receiver).unwrap();
        table.register(id(2), 1, 0).unwrap();
        let sender = table.dispatch(0).unwrap().unwrap();
        table.generation = u64::MAX - 3;
        for invalid in [&old, &Wake { cpu: 0, ..peer }] {
            assert_eq!(
                table.reserve_return_with_wake(0, &sender, Some(invalid)),
                Err(Error::StaleGrant)
            );
        }
        assert_eq!(table.generation, u64::MAX - 3);
        table.begin_drain(1).unwrap();
        let grant = table
            .reserve_return_with_wake(0, &sender, Some(&peer))
            .unwrap();
        assert!(table.complete_drain(1).is_err());
        table.register(id(3), 4, 2).unwrap();
        assert_eq!(table.register(id(4), 4, 2), Err(Error::GenerationExhausted));
        table.commit_return(0, grant, replied).unwrap();
        assert_eq!(table.generation, u64::MAX - u64::from(!replied));
        if !replied {
            table.wake(1, &peer).unwrap();
        }
        assert_eq!(table.generation, u64::MAX);
        assert_eq!(table.ready[1].slots[table.ready[1].index(0)], Some(id(1)));
        assert!(table.complete_drain(1).is_err());
    }
}

#[test]
fn ipc_pair_reserves_the_receivers_queue_and_preserves_both_affinities() {
    for replied in [false, true] {
        let mut table = Owners::<4, 2, 1>::new().unwrap();
        table.register(id(1), 2, 1).unwrap();
        let receiver = table.dispatch(1).unwrap().unwrap();
        let peer = table.park(1, &receiver).unwrap();
        table.register(id(2), 1, 0).unwrap();
        let sender = table.dispatch(0).unwrap().unwrap();
        table.register(id(3), 2, 1).unwrap();
        let stamp = table.generation;
        assert_eq!(
            table.reserve_return_with_wake(0, &sender, Some(&peer)),
            Err(Error::QueueFull)
        );
        assert_eq!(table.generation, stamp);
        assert!(table.blocked_index(1, &peer).is_ok());
        let busy = table.dispatch(1).unwrap().unwrap();
        assert_eq!(busy.thread(), id(3));
        assert_eq!(
            table.reserve_return_with_wake(0, &sender, Some(&peer)),
            Err(Error::QueueFull)
        );
        table.finish(1, &busy, Disposition::Retired).unwrap();
        let forged = Wake { cpu: 0, ..peer };
        assert_eq!(
            table.reserve_return_with_wake(0, &sender, Some(&forged)),
            Err(Error::ForbiddenCpu)
        );
        let grant = table
            .reserve_return_with_wake(0, &sender, Some(&peer))
            .unwrap();
        assert_eq!(table.register(id(4), 2, 1), Err(Error::QueueFull));
        assert!(table.dispatch(1).unwrap().is_none());
        assert_eq!(table.wake(1, &peer), Err(Error::StaleGrant));
        let stamp = table.generation;
        table.commit_return(0, grant, replied).unwrap();
        assert_eq!(table.generation, stamp + 1 + u64::from(replied));
        if !replied {
            assert!(table.dispatch(1).unwrap().is_none());
            table.wake(1, &peer).unwrap();
        }
        for (queue, expected) in [(0, id(2)), (1, id(1))] {
            let run = table.dispatch(queue).unwrap().unwrap();
            assert_eq!(run.thread(), expected);
            table.finish(queue, &run, Disposition::Retired).unwrap();
        }
        assert!(table.is_drained());
    }
}

#[test]
fn ipc_preflight_preserves_receiver_first_publication_and_existing_fifo() {
    let mut table = Owners::<4, 1, 4>::new().unwrap();
    for thread in 1..=3 {
        table.register(id(thread), 1, 0).unwrap();
    }
    let receiver = table.dispatch(0).unwrap().unwrap();
    let pending = table.park(0, &receiver).unwrap();
    let sender = table.dispatch(0).unwrap().unwrap();
    let stamp = table.generation;
    assert_eq!(
        table.validate_return_with_wake(0, &sender, Some(&pending)),
        Ok(())
    );
    let claim = table
        .reserve_return_with_wake(0, &sender, Some(&pending))
        .unwrap();
    assert_eq!(table.generation, stamp);
    assert_eq!(table.ready[0].len, 1);
    assert_eq!(table.dispatch(0), Err(Error::ActiveGrant));
    assert_eq!(table.revoke_inactive(0), Err(Error::ActiveGrant));
    assert_eq!(table.park(0, &sender), Err(Error::StaleGrant));
    assert_eq!(
        table.finish(0, &sender, Disposition::Ready),
        Err(Error::StaleGrant)
    );
    assert_eq!(table.wake(0, &pending), Err(Error::StaleGrant));
    table.commit_return(0, claim, true).unwrap();
    assert_eq!(table.generation, stamp + 2);
    for expected in [3, 1, 2] {
        let run = table.dispatch(0).unwrap().unwrap();
        assert_eq!(run.thread(), id(expected));
        table.finish(0, &run, Disposition::Retired).unwrap();
    }
    assert!(table.is_drained());
}

#[test]
fn ipc_preflight_rejects_capacity_or_stale_tokens_without_publication() {
    let mut table = Owners::<4, 2, 2>::new().unwrap();
    table.register(id(1), 3, 0).unwrap();
    let old_receiver = table.dispatch(0).unwrap().unwrap();
    let old_pending = table.park(0, &old_receiver).unwrap();
    table.wake(0, &old_pending).unwrap();
    let receiver = table.dispatch(0).unwrap().unwrap();
    let pending = table.park(0, &receiver).unwrap();
    table.register(id(2), 3, 0).unwrap();
    table.register(id(3), 3, 0).unwrap();
    let sender = table.dispatch(0).unwrap().unwrap();
    let stamp = table.generation;
    assert_eq!(
        table.reserve_return_with_wake(1, &sender, Some(&pending)),
        Err(Error::NotOwner)
    );
    assert_eq!(
        table.reserve_return_with_wake(0, &old_receiver, Some(&pending)),
        Err(Error::StaleGrant)
    );
    assert_eq!(
        table.reserve_return_with_wake(0, &sender, Some(&old_pending)),
        Err(Error::StaleGrant)
    );
    assert_eq!(
        table.reserve_return_with_wake(0, &sender, Some(&pending)),
        Err(Error::QueueFull)
    );
    assert_eq!(table.validate_return_with_wake(0, &sender, None), Ok(()));
    assert_eq!(table.generation, stamp);
    assert_eq!(table.ready[0].len, 1);
    // The error path can retire the exact active grant without a new stamp.
    table.finish(0, &sender, Disposition::Retired).unwrap();
    assert_eq!(table.generation, stamp);
    table.wake(0, &pending).unwrap();
    for expected in [3, 1] {
        let run = table.dispatch(0).unwrap().unwrap();
        assert_eq!(run.thread(), id(expected));
        table.finish(0, &run, Disposition::Retired).unwrap();
    }
    assert!(table.is_drained());
}

#[test]
fn ipc_preflight_checks_the_whole_generation_budget() {
    let mut table = Owners::<2, 1, 2>::new().unwrap();
    table.register(id(1), 1, 0).unwrap();
    let receiver = table.dispatch(0).unwrap().unwrap();
    let pending = table.park(0, &receiver).unwrap();
    table.register(id(2), 1, 0).unwrap();
    let sender = table.dispatch(0).unwrap().unwrap();
    table.generation = u64::MAX - 1;
    assert_eq!(
        table.reserve_return_with_wake(0, &sender, Some(&pending)),
        Err(Error::GenerationExhausted)
    );
    assert_eq!(table.validate_return_with_wake(0, &sender, None), Ok(()));
    assert_eq!(table.generation, u64::MAX - 1);
    assert!(table.ready[0].is_empty());
    assert!(table.blocked_index(0, &pending).is_ok());
    table.generation = u64::MAX;
    assert_eq!(
        table.validate_return_with_wake(0, &sender, None),
        Err(Error::GenerationExhausted)
    );
    assert_eq!(table.generation, u64::MAX);
    table.finish(0, &sender, Disposition::Retired).unwrap();
    assert!(table.blocked_index(0, &pending).is_ok());
    table.revoke_inactive(0).unwrap();
    assert!(table.is_drained());

    let mut exact = Owners::<2, 1, 2>::new().unwrap();
    exact.register(id(1), 1, 0).unwrap();
    let receiver = exact.dispatch(0).unwrap().unwrap();
    let pending = exact.park(0, &receiver).unwrap();
    exact.register(id(2), 1, 0).unwrap();
    let sender = exact.dispatch(0).unwrap().unwrap();
    exact.generation = u64::MAX - 2;
    assert_eq!(
        exact.validate_return_with_wake(0, &sender, Some(&pending)),
        Ok(())
    );
    let claim = exact
        .reserve_return_with_wake(0, &sender, Some(&pending))
        .unwrap();
    assert_eq!(exact.require_stamps(1), Err(Error::GenerationExhausted));
    exact.commit_return(0, claim, true).unwrap();
    assert_eq!(exact.generation, u64::MAX);
    assert_eq!(exact.ready[0].slots[exact.ready[0].index(0)], Some(id(1)));
    assert_eq!(exact.ready[0].slots[exact.ready[0].index(1)], Some(id(2)));
    exact.revoke_inactive(0).unwrap();
    assert!(exact.is_drained());
}

#[test]
fn refused_send_preserves_receiver_and_returns_only_the_current_sender() {
    let mut table = Owners::<4, 2, 2>::new().unwrap();
    table.register(id(1), 1, 0).unwrap();
    let receiver = table.dispatch(0).unwrap().unwrap();
    let pending = table.park(0, &receiver).unwrap();
    table.register(id(2), 1, 0).unwrap();
    let sender = table.dispatch(0).unwrap().unwrap();
    table.register(id(3), 2, 1).unwrap();
    let claim = table
        .reserve_return_with_wake(0, &sender, Some(&pending))
        .unwrap();
    assert_eq!(table.register(id(4), 1, 0), Err(Error::QueueFull));
    let other = table.dispatch(1).unwrap().unwrap();
    table.finish(1, &other, Disposition::Retired).unwrap();
    let stamp = table.generation;
    table.commit_return(0, claim, false).unwrap();
    assert_eq!(table.generation, stamp + 1);
    assert!(table.blocked_index(0, &pending).is_ok());
    let sender = table.dispatch(0).unwrap().unwrap();
    assert_eq!(sender.thread(), id(2));
    table.finish(0, &sender, Disposition::Retired).unwrap();
    assert!(table.dispatch(0).unwrap().is_none());
    table.wake(0, &pending).unwrap();
    let peer = table.dispatch(0).unwrap().unwrap();
    assert_eq!(peer.thread(), id(1));
    table.finish(0, &peer, Disposition::Retired).unwrap();
    assert!(table.is_drained());
}

#[test]
fn single_ipc_return_holds_last_stamp_without_consuming_a_peer_slot() {
    let mut table = Owners::<2, 1, 1>::new().unwrap();
    table.register(id(1), 1, 0).unwrap();
    let run = table.dispatch(0).unwrap().unwrap();
    table.generation = u64::MAX - 1;
    let claim = table.reserve_return_with_wake(0, &run, None).unwrap();
    assert_eq!(table.require_stamps(1), Err(Error::GenerationExhausted));
    assert_eq!(table.dispatch(0), Err(Error::ActiveGrant));
    table.commit_return(0, claim, false).unwrap();
    assert_eq!(table.generation, u64::MAX);
    assert_eq!(table.ready[0].len, 1);
    table.revoke_inactive(0).unwrap();
    assert!(table.is_drained());
}

#[test]
fn boot_enrollment_retains_kernel_routes_without_authorizing_user_work() {
    let mut owner = Owners::<4, 4, 4>::for_boot([None, Some(0), Some(2), None]).unwrap();
    for cpu in [1, 2] {
        assert_eq!(owner.dispatch(cpu), Err(Error::CpuUnavailable));
        assert_eq!(
            owner.register(id(2), 1 << cpu, cpu),
            Err(Error::CpuUnavailable)
        );
    }
    assert_eq!(owner.dispatch(3), Err(Error::InvalidCpu));
    assert_eq!(owner.register(id(2), 8, 3), Err(Error::InvalidCpu));
    assert_eq!(
        owner.register_balanced(id(2), 0b1110),
        Err(Error::CpuUnavailable)
    );
    assert_eq!(owner.generation, 0);
    assert_eq!(owner.register_balanced(id(2), 0b1111), Ok(0));
    let run = owner.dispatch(0).unwrap().unwrap();
    assert_eq!(run.thread(), id(2));
    owner.finish(0, &run, Disposition::Retired).unwrap();
    assert!(owner.is_drained());
}

#[test]
fn missing_secondary_registration_falls_back_to_the_bootstrap_queue_only() {
    assert!(matches!(
        Owners::<2, 2, 2>::for_boot([Some(0), None]),
        Err(Error::InvalidCpu)
    ));
    let mut owner = Owners::<2, 4, 2>::for_boot([None; 4]).unwrap();
    for cpu in 1..4 {
        assert_eq!(owner.dispatch(cpu), Err(Error::InvalidCpu));
    }
    assert_eq!(owner.register_balanced(id(1), 1), Ok(0));
    let run = owner.dispatch(0).unwrap().unwrap();
    owner.finish(0, &run, Disposition::Retired).unwrap();
    assert!(owner.is_drained());
}
