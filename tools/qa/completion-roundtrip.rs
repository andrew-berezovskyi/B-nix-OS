//! Host-only composition of the native scheduler leaves. The test owner
//! admits two logical queues; production route admission is unchanged.
//! Both live records remain in their original slots while they are loaned.
//! The ordinary issuer and the only reducer are the host test thread.

use crate::{
    arch::irq_lock::test_interrupts_enabled,
    completion_inbox::{Inbox, Ticket},
    process::scheduler::{
        ThreadId,
        ownership::{Disposition, Error as OwnerError},
    },
    root_ledger::{Error as RootError, Reservation, Withdrawn},
    root_registry::RootRegistry,
    runnable_owner::{AcceptedReturn, RunnableOwner},
};

const BSP: usize = 0;
const PEER: usize = 1;
type Scheduler = RunnableOwner<2, 2, 1>;
type Root = Reservation<(u64, u64)>;
type Registry = RootRegistry<(u64, u64), usize, 2>;

struct Live {
    id: ThreadId,
    root: Root,
    slices: usize,
}

// Move the two real, non-cloneable grants together. No live record, pin,
// task reference or queue guard is transported through this leaf.
#[derive(Debug)]
struct Completion {
    accepted: AcceptedReturn,
    receipt: Withdrawn<(u64, u64), usize>,
}

fn reservation(entry: &Live) -> Root {
    assert!(test_interrupts_enabled());
    entry.root
}

fn inactive(entry: &Live) -> Option<Root> {
    Some(reservation(entry))
}

#[test]
fn two_executors_return_out_of_order_and_the_bootstrap_retires_exactly_once() {
    let owners = Scheduler::new().unwrap();
    let mut registry = Registry::new();
    let inbox = Inbox::<Completion, 2>::new();
    // Reverse the live indices deliberately. Neither the physical origin
    // nor its logical queue can stand in for the canonical live slot.
    let mut live = [None, None];
    for (slot, cpu, pid, physical, frames) in [(1, BSP, 17, 0x1000, 7), (0, PEER, 23, 0x2000, 9)] {
        let id = ThreadId::new(pid).unwrap();
        let root = Root::new((physical, pid), physical, frames);
        let pending = registry.begin_admission(slot, root).unwrap();
        live[slot] = Some(Live {
            id,
            root,
            slices: 0,
        });
        registry.commit_admission(pending).unwrap();
        assert_eq!(owners.register_balanced(id, 1 << cpu), Ok(cpu));
    }
    registry.verify_shutdown(&live, inactive).unwrap();
    let local = owners.dispatch_local(BSP).unwrap().unwrap();
    let first = local.generation();
    let (reserved, bootstrap) = inbox
        .reserve_pair(local.slot(), local.queue(), first)
        .unwrap();
    let [remote, local_entry] = &mut live;
    let assigned = registry
        .assign(local_entry, 1, BSP, first, reservation)
        .unwrap();
    assert_eq!(assigned.record.id, local.thread());
    assert!(!inbox.is_empty());
    assert!(test_interrupts_enabled());

    // The first grant and pin are live through the entire peer dispatch.
    // Joining before local withdrawal enforces reverse arrival without a
    // timeout, spin, or a barrier that can hang on a failed assertion.
    let (second, receiver) = std::thread::scope(|scope| {
        // The dispatching peer supplies its exact route. Only the producer
        // half crosses back to it. Neither receiver ever leaves the reducer.
        let (offer, dispatch) = std::sync::mpsc::sync_channel(0);
        let (issue, offered) = std::sync::mpsc::sync_channel::<Ticket<'_, Completion, 2>>(0);
        let scheduler = &owners;
        let roots = &registry;
        let peer_entry = &mut *remote;
        let publisher = scope.spawn(move || {
            assert!(test_interrupts_enabled());
            let bound = scheduler.dispatch_local(PEER).unwrap().unwrap();
            let generation = bound.generation();
            offer
                .send((bound.slot(), bound.queue(), generation))
                .unwrap();
            let ticket = offered.recv().unwrap();
            assert!(matches!(
                roots.assign(peer_entry, 0, BSP, generation, reservation),
                Err(RootError::Pinned)
            ));
            let task = roots
                .assign(peer_entry, 0, PEER, generation, reservation)
                .unwrap();
            assert_eq!(task.record.id, bound.thread());
            task.record.slices += 1;
            assert!(test_interrupts_enabled());
            assert_eq!(scheduler.revoke_inactive(BSP), Err(OwnerError::ActiveGrant));
            let accepted = scheduler.accept_return(PEER, PEER, bound).unwrap();
            let receipt = roots
                .withdraw(task.pin, PEER, 0, accepted.generation(), || {
                    inactive(task.record)
                })
                .unwrap();
            ticket.publish(Completion { accepted, receipt }).unwrap();
            assert!(test_interrupts_enabled());
        });
        let (slot, queue, generation) = dispatch.recv().unwrap();
        assert!(generation > first);
        assert_eq!((queue, slot), (PEER, PEER));
        let (ticket, peer) = inbox.reserve_pair(slot, queue, generation).unwrap();
        assert!(inbox.reserve(BSP, BSP, generation).is_none());
        issue.send(ticket).unwrap();
        publisher.join().unwrap();
        (generation, peer)
    });

    // A peer publication must not satisfy the local receiver. A premature
    // poll returns the same consuming capability to retry after publication.
    let Err(bootstrap) = bootstrap.try_receive() else {
        panic!("local receiver consumed an unrelated return");
    };
    assert!(!inbox.is_empty());
    assert!(inbox.take(BSP, BSP, first).is_none());
    assert!(inbox.take(PEER, BSP, second).is_none());
    assert!(inbox.take(PEER, PEER, first).is_none());
    assert_eq!(owners.dispatch(PEER), Err(OwnerError::ActiveGrant));
    assert_eq!(owners.revoke_inactive(BSP), Err(OwnerError::ActiveGrant));
    assert_eq!(
        registry.verify(0, remote.as_ref().unwrap().root),
        Err(RootError::PendingReturn)
    );
    assigned.record.slices += 1;
    let accepted = owners.accept_return(BSP, BSP, local).unwrap();
    let receipt = registry
        .withdraw(assigned.pin, BSP, 1, accepted.generation(), || {
            inactive(assigned.record)
        })
        .unwrap();
    reserved.publish(Completion { accepted, receipt }).unwrap();
    assert_eq!(
        registry.verify_shutdown(&live, inactive),
        Err(RootError::PendingReturn)
    );

    let mut returned_frames = 0;
    for (cpu, index, generation, frames, receiver) in [
        (PEER, 0, second, 9, receiver),
        (BSP, 1, first, 7, bootstrap),
    ] {
        assert!(!inbox.is_empty());
        assert!(inbox.reserve(cpu, cpu, generation).is_none());
        assert!(matches!(
            registry.detach(&mut live[index], index, reservation),
            Err(RootError::PendingReturn)
        ));
        let Ok(Completion { accepted, receipt }) = receiver.try_receive() else {
            panic!("return missing from its exclusive receiver");
        };
        assert_eq!(inbox.is_empty(), cpu == BSP);
        assert!(inbox.take(cpu, cpu, generation).is_none());
        assert!(inbox.reserve(cpu, cpu, generation).is_none());
        assert!(inbox.reserve(cpu, cpu, generation - 1).is_none());
        // Even after the last payload is taken, the running grant and the
        // outstanding receipt independently prevent early shutdown.
        assert_eq!(
            registry.verify_shutdown(&live, inactive),
            Err(RootError::PendingReturn)
        );
        assert_eq!(owners.revoke_inactive(BSP), Err(OwnerError::ActiveGrant));
        assert_eq!(accepted.generation(), generation);
        let (run, origin) = owners
            .accept_reduction(accepted.queue(), BSP, Some(BSP), accepted)
            .unwrap();
        assert_eq!(
            (origin, run.queue(), run.generation()),
            (cpu, cpu, generation)
        );
        assert_eq!(receipt.slot(), index);
        let entry = live[receipt.slot()].as_ref().unwrap();
        assert_eq!(run.thread(), entry.id);
        assert_eq!(entry.slices, 1);
        let root = reservation(entry);
        assert_eq!(
            registry.consume_return(receipt, origin, run.generation(), root),
            Ok(index)
        );
        assert!(matches!(
            registry.assign(&mut live[index], index, cpu, generation, reservation),
            Err(RootError::StalePin)
        ));
        owners
            .finish(run.queue(), &run, Disposition::Retired)
            .unwrap();
        let detached = registry
            .detach(&mut live[index], index, reservation)
            .unwrap();
        assert_eq!(detached.record.id, run.thread());
        assert_eq!(detached.reservation, root);
        assert_eq!(detached.reservation.frames, frames);
        assert_eq!(registry.verify(index, root), Err(RootError::Closing));
        assert_eq!(
            registry.validate_unpublished(root),
            Err(RootError::Duplicate)
        );
        assert_eq!(
            registry.verify_shutdown(&live, inactive),
            Err(RootError::Inconsistent)
        );
        returned_frames += detached.record.root.frames;
        registry.commit_retirement(detached.retirement).unwrap();
        assert_eq!(registry.verify(index, root), Err(RootError::Missing));
        assert_eq!(registry.validate_unpublished(root), Ok(()));
        assert!(test_interrupts_enabled());
    }
    assert_eq!(returned_frames, 16);
    assert!(inbox.is_empty() && owners.is_drained() && registry.is_empty());
    registry.verify_shutdown(&live, inactive).unwrap();
    assert!(test_interrupts_enabled());
}

#[test]
fn close_between_dispatch_and_inbox_reservation_cannot_retire_a_late_return() {
    let owners = Scheduler::new().unwrap();
    let mut registry = Registry::new();
    let inbox = Inbox::<Completion, 2>::new();
    let id = ThreadId::new(41).unwrap();
    let root = Root::new((0x3000, 19), 0x3000, 11);
    let pending = registry.begin_admission(0, root).unwrap();
    let mut live = [
        Some(Live {
            id,
            root,
            slices: 0,
        }),
        None,
    ];
    registry.commit_admission(pending).unwrap();
    assert_eq!(owners.register_balanced(id, 1 << PEER), Ok(PEER));

    // Dispatch wins the leaf, but its producer has not reserved a delivery
    // row or pinned a root yet. Both other shutdown preflights can pass.
    let bound = owners.dispatch_local(PEER).unwrap().unwrap();
    let (cpu, queue, generation) = (bound.slot(), bound.queue(), bound.generation());
    owners.close_admission();
    assert_eq!(owners.dispatch_local(BSP), Err(OwnerError::CpuUnavailable));
    assert_eq!(owners.dispatch_local(PEER), Err(OwnerError::CpuUnavailable));
    assert!(inbox.is_empty());
    registry.verify_shutdown(&live, inactive).unwrap();
    assert_eq!(owners.revoke_inactive(BSP), Err(OwnerError::ActiveGrant));
    assert!(!owners.is_drained());

    // The earlier grant still needs its original delivery charge and root.
    let (ticket, receiver) = inbox.reserve_pair(cpu, queue, generation).unwrap();
    assert!(!inbox.is_empty());
    let assigned = registry
        .assign(&mut live[0], 0, cpu, generation, reservation)
        .unwrap();
    assert_eq!(assigned.record.id, bound.thread());
    assigned.record.slices += 1;
    let pin = assigned.pin;
    assert_eq!(
        registry.verify_shutdown(&live, inactive),
        Err(RootError::Pinned)
    );
    assert!(matches!(
        registry.detach(&mut live[0], 0, reservation),
        Err(RootError::Pinned)
    ));
    let accepted = owners.accept_return(queue, cpu, bound).unwrap();
    let receipt = registry
        .withdraw(pin, cpu, 0, accepted.generation(), || {
            inactive(live[0].as_ref().unwrap())
        })
        .unwrap();
    assert!(test_interrupts_enabled());

    // Never send a task loan to the late publisher. The reducer explicitly
    // pauses this thread after withdrawal. A failed assertion drops the
    // sender so the scoped join cannot wait forever for publication.
    let receiver = std::thread::scope(|scope| {
        let (release, allowed) = std::sync::mpsc::sync_channel(0);
        let publisher = scope.spawn(move || {
            allowed.recv().unwrap();
            assert!(test_interrupts_enabled());
            ticket.publish(Completion { accepted, receipt }).unwrap();
            assert!(test_interrupts_enabled());
        });
        owners.close_admission();
        assert!(!inbox.is_empty());
        assert!(inbox.take(cpu, queue, generation).is_none());
        assert_eq!(
            registry.verify_shutdown(&live, inactive),
            Err(RootError::PendingReturn)
        );
        assert_eq!(owners.revoke_inactive(BSP), Err(OwnerError::ActiveGrant));
        assert!(test_interrupts_enabled());
        let Err(receiver) = receiver.try_receive() else {
            panic!("an unpublished return cannot satisfy reduction");
        };
        release.send(()).unwrap();
        publisher.join().unwrap();
        receiver
    });

    assert!(!inbox.is_empty());
    assert!(inbox.take(cpu, queue, generation - 1).is_none());
    assert!(inbox.take(cpu, BSP, generation).is_none());
    assert!(matches!(
        registry.detach(&mut live[0], 0, reservation),
        Err(RootError::PendingReturn)
    ));
    let Ok(Completion { accepted, receipt }) = receiver.try_receive() else {
        panic!("late return disappeared before reduction");
    };
    assert!(inbox.take(cpu, queue, generation).is_none());
    assert!(inbox.reserve(cpu, queue, generation).is_none());
    assert!(inbox.is_empty());
    // Empty delivery storage alone says nothing about unconsumed authority.
    assert_eq!(
        registry.verify_shutdown(&live, inactive),
        Err(RootError::PendingReturn)
    );
    let (run, origin) = owners
        .accept_reduction(accepted.queue(), BSP, Some(BSP), accepted)
        .unwrap();
    assert_eq!(
        (run.thread(), run.generation(), origin),
        (id, generation, PEER)
    );
    let slot = receipt.slot();
    let current = reservation(live[slot].as_ref().unwrap());
    assert_eq!(
        registry.consume_return(receipt, origin, run.generation(), current),
        Ok(0)
    );
    registry.verify_shutdown(&live, inactive).unwrap();
    assert_eq!(owners.revoke_inactive(BSP), Err(OwnerError::ActiveGrant));
    owners
        .finish(run.queue(), &run, Disposition::Retired)
        .unwrap();
    owners.revoke_inactive(BSP).unwrap();
    let closed = registry.detach(&mut live[slot], slot, reservation).unwrap();
    assert_eq!(closed.record.slices, 1);
    assert_eq!(closed.reservation, root);
    assert_eq!(
        registry.validate_unpublished(root),
        Err(RootError::Duplicate)
    );
    registry.commit_retirement(closed.retirement).unwrap();
    assert!(matches!(
        registry.detach(&mut live[slot], slot, reservation),
        Err(RootError::Missing)
    ));
    assert_eq!(owners.dispatch_local(BSP), Err(OwnerError::CpuUnavailable));
    assert!(inbox.is_empty() && owners.is_drained() && registry.is_empty());
    registry.verify_shutdown(&live, inactive).unwrap();
    assert!(test_interrupts_enabled());
}

#[test]
fn slot_reuse_rejects_stale_withdrawal_and_preserves_a_running_peers_files() {
    use crate::service_slots::ServiceSlots;
    use core::cell::Cell;

    struct Files<'a> {
        descriptor: Option<u32>,
        closed: &'a Cell<usize>,
    }

    impl Drop for Files<'_> {
        fn drop(&mut self) {
            self.closed.set(self.closed.get() + 1);
        }
    }

    let owners = Scheduler::new().unwrap();
    let mut registry = Registry::new();
    let mut live = [None, None];
    let closed = [const { Cell::new(0) }; 3];
    let mut files = ServiceSlots::<ThreadId, Files<'_>, 2>::new();
    let [old, peer, next] = [17, 23, 31].map(|raw| ThreadId::new(raw).unwrap());
    let previous = Root::new((0x1000, 17), 0x1000, 7);
    let sibling = Root::new((0x2000, 23), 0x2000, 9);
    // The replacement reuses the same slot, physical root and frame count.
    // Only the root lifetime and the service identity have changed.
    let replacement = Root::new((0x1000, 31), 0x1000, 7);
    let attach = |entry: &mut Option<Live>,
                  files: &mut ServiceSlots<_, _, 2>,
                  index,
                  id,
                  root,
                  bank: usize| {
        let admission = registry.begin_admission(index, root).unwrap();
        assert!(files.attach(
            index,
            id,
            Files {
                descriptor: None,
                closed: &closed[bank]
            }
        ));
        *entry = Some(Live {
            id,
            root,
            slices: 0,
        });
        registry.commit_admission(admission).unwrap();
    };
    attach(&mut live[0], &mut files, 0, old, previous, 0);
    attach(&mut live[1], &mut files, 1, peer, sibling, 1);
    assert!(files.matches(&live, |entry| entry.id));
    files.get(0, old).unwrap().descriptor = Some(70);
    files.get(1, peer).unwrap().descriptor = Some(90);

    let [slot, other] = &mut live;
    owners.register_balanced(peer, 1 << PEER).unwrap();
    let grant = owners.dispatch_local(PEER).unwrap().unwrap();
    let active = registry
        .assign(other, 1, PEER, grant.generation(), reservation)
        .unwrap();
    assert_eq!(active.record.id, grant.thread());
    assert!(files.owns(0, old));
    let retired = registry.detach(slot, 0, reservation).unwrap();
    assert_eq!(retired.record.id, old);
    assert!(files.retire(0, old));
    assert_eq!(files.index_of(old), None);
    assert_eq!(files.index_of(peer), Some(1));
    assert_eq!(closed.each_ref().map(Cell::get), [1, 0, 0]);
    registry.commit_retirement(retired.retirement).unwrap();

    attach(slot, &mut files, 0, next, replacement, 2);
    assert_eq!(files.index_of(old), None);
    assert!(!files.owns(0, old));
    assert!(files.get(0, old).is_none());
    assert!(!files.retire(0, old));
    assert_eq!(files.get(0, next).unwrap().descriptor, None);
    assert_eq!(files.get(1, peer).unwrap().descriptor, Some(90));

    owners.register_balanced(next, 1 << BSP).unwrap();
    let local = owners.dispatch_local(BSP).unwrap().unwrap();
    let index = files.index_of(local.thread()).unwrap();
    assert_eq!(index, 0);
    let assigned = registry
        .assign(slot, index, BSP, local.generation(), reservation)
        .unwrap();
    assert_eq!(assigned.record.id, local.thread());
    // A stale inactive-root observation consumes no authority to detach.
    // The refused pin is intentionally left charged, just as in production.
    assert!(matches!(
        registry.withdraw(assigned.pin, BSP, 0, local.generation(), || Some(previous)),
        Err(RootError::Mismatch)
    ));
    assert!(matches!(
        registry.detach(slot, 0, reservation),
        Err(RootError::Pinned)
    ));
    assert_eq!(reservation(slot.as_ref().unwrap()), replacement);
    assert!(files.owns(0, next));
    assert_eq!(closed.each_ref().map(Cell::get), [1, 0, 0]);

    // Use the actual mutable loan after the neighboring slot was recycled.
    active.record.slices += 1;
    let accepted = owners.accept_return(PEER, PEER, grant).unwrap();
    let receipt = registry
        .withdraw(active.pin, PEER, 1, accepted.generation(), || {
            inactive(active.record)
        })
        .unwrap();
    let (run, origin) = owners
        .accept_reduction(PEER, BSP, Some(BSP), accepted)
        .unwrap();
    assert_eq!(
        registry.consume_return(receipt, origin, run.generation(), sibling),
        Ok(1)
    );
    owners.finish(PEER, &run, Disposition::Retired).unwrap();
    assert_eq!(files.get(1, peer).unwrap().descriptor, Some(90));
    let detached = registry.detach(other, 1, reservation).unwrap();
    assert_eq!(detached.record.slices, 1);
    assert!(files.retire(1, peer));
    registry.commit_retirement(detached.retirement).unwrap();
    assert!(files.matches(&live, |entry| entry.id));
    assert_eq!(closed.each_ref().map(Cell::get), [1, 1, 0]);
    assert_eq!(
        registry.verify_shutdown(&live, inactive),
        Err(RootError::Pinned)
    );
    assert_eq!(owners.revoke_inactive(BSP), Err(OwnerError::ActiveGrant));
}

#[test]
fn reducer_pairs_disjoint_live_loans_with_their_own_returns_in_either_order() {
    use crate::service_slots::ServiceSlots;

    for peer_first in [true, false] {
        let owners = Scheduler::new().unwrap();
        let mut registry = Registry::new();
        let inbox = Inbox::<Completion, 2>::new();
        let mut files = ServiceSlots::<ThreadId, u64, 2>::new();
        let mut live = [None, None];
        for (index, cpu, pid) in [(1, BSP, 7), (0, PEER, 15)] {
            let id = ThreadId::new(pid).unwrap();
            let physical = 0x1000 * pid;
            let root = Root::new((physical, pid), physical, 9);
            let pending = registry.begin_admission(index, root).unwrap();
            live[index] = Some(Live {
                id,
                root,
                slices: 0,
            });
            assert!(files.attach(index, id, pid));
            registry.commit_admission(pending).unwrap();
            owners.register_balanced(id, 1 << cpu).unwrap();
        }

        // As in the native entry path, split the immutable identity and
        // mapping observations before touching either mutable continuation.
        let [remote, local] = &mut live;
        let (remote_row, local_row) = {
            let mut rows = files.dispatch_rows();
            let remote_row = rows.next().unwrap();
            let local_row = rows.next().unwrap();
            assert!(rows.next().is_none());
            (remote_row, local_row)
        };
        let [
            (first, (bootstrap, local_root, local_files)),
            (second, (peer, peer_root, peer_files)),
        ] = [(BSP, local, local_row), (PEER, remote, remote_row)].map(|(cpu, record, files)| {
            let row = files.witness();
            let run = owners.dispatch_local(cpu).unwrap().unwrap();
            let id = run.thread();
            assert!(row.confirms(row.index(), id));
            let (ticket, receiver) = inbox
                .reserve_pair(run.slot(), run.queue(), run.generation())
                .unwrap();
            let task = registry
                .assign(
                    record,
                    row.index(),
                    run.slot(),
                    run.generation(),
                    reservation,
                )
                .unwrap();
            let expected = receiver.bind(row, &task.record.id);
            let mapping = &task.record.root;
            (
                (run, task.pin, &mut task.record.slices, ticket),
                (expected, mapping, files),
            )
        });
        let mut reduce = [
            (bootstrap, local_root, 1, local_files),
            (peer, peer_root, 0, peer_files),
        ];
        if peer_first {
            reduce.swap(0, 1);
        }
        for (cpu, index, (grant, pin, state, ticket), mapped) in
            [(PEER, 0, second, peer_root), (BSP, 1, first, local_root)]
        {
            *state += 1;
            let accepted = owners.accept_return(cpu, cpu, grant).unwrap();
            let receipt = registry
                .withdraw(pin, cpu, index, accepted.generation(), || Some(*mapped))
                .unwrap();
            ticket.publish(Completion { accepted, receipt }).unwrap();
        }
        for (receiver, root, index, files) in reduce {
            let Ok((Completion { accepted, receipt }, proof)) = receiver.try_receive() else {
                panic!("missing local evidence")
            };
            let (run, origin) = owners
                .accept_reduction(accepted.queue(), BSP, Some(BSP), accepted)
                .unwrap();
            assert!(!proof.confirms(origin ^ 1, &run, index));
            assert!(!proof.confirms(origin, &run, index ^ 1));
            assert!(proof.confirms(origin, &run, receipt.slot()));
            assert_eq!(
                registry.consume_return(receipt, origin, run.generation(), *root),
                Ok(index)
            );
            let files = files.for_return(index, run.thread()).unwrap();
            assert_eq!(*files, run.thread().get());
            *files += 100;
            owners
                .finish(run.queue(), &run, Disposition::Retired)
                .unwrap();
        }
        assert!(inbox.is_empty());
        registry.verify_shutdown(&live, inactive).unwrap();
        for (row, entry) in live.iter_mut().enumerate() {
            let detached = registry.detach(entry, row, reservation).unwrap();
            assert_eq!(detached.record.slices, 1);
            assert_eq!(
                files.get(row, detached.record.id).copied(),
                Some(detached.record.id.get() + 100)
            );
            assert!(files.retire(row, detached.record.id));
            registry.commit_retirement(detached.retirement).unwrap();
        }
        assert!(owners.is_drained() && registry.is_empty() && files.is_empty());
    }
}

#[test]
fn return_witness_refuses_swapped_keys_stale_routes_and_foreign_service_rows() {
    use crate::service_slots::ServiceSlots;

    let owners = Scheduler::new().unwrap();
    let id = ThreadId::new(5).unwrap();
    let other = ThreadId::new(99).unwrap();
    owners.register_balanced(id, 1 << BSP).unwrap();
    let grant = owners.dispatch_local(BSP).unwrap().unwrap();
    let generation = grant.generation();
    let mut files = ServiceSlots::<_, (), 2>::new();
    assert!(files.attach(1, id, ()));
    assert!(files.attach(0, other, ()));
    let accepted = owners.accept_return(BSP, BSP, grant).unwrap();
    let (run, origin) = owners
        .accept_reduction(BSP, BSP, Some(BSP), accepted)
        .unwrap();
    for (physical, queue, stamp, key) in [
        (PEER, BSP, generation, id),
        (BSP, PEER, generation, id),
        (BSP, BSP, generation + 1, id),
        (BSP, BSP, generation, other),
    ] {
        let inbox = Inbox::<u64, 2>::new();
        let (ticket, receiver) = inbox.reserve_pair(physical, queue, stamp).unwrap();
        let expected = receiver.bind(files.select(key).unwrap().witness(), &key);
        let Err(expected) = expected.try_receive() else {
            panic!("empty receiver accepted a return")
        };
        ticket.publish(37).unwrap();
        let Ok((37, proof)) = expected.try_receive() else {
            panic!("reserved payload lost")
        };
        assert!(!proof.confirms(origin, &run, usize::from(key == id)));
        assert_eq!(owners.revoke_inactive(BSP), Err(OwnerError::ActiveGrant));
    }
    owners.finish(BSP, &run, Disposition::Retired).unwrap();
    assert!(owners.is_drained());
}

#[test]
#[should_panic(expected = "dispatch row and registered ID disagree")]
fn bound_receiver_rejects_mispaired_registered_id_before_publication() {
    use crate::service_slots::ServiceSlots;
    let mut files = ServiceSlots::<_, (), 2>::new();
    let id = ThreadId::new(17).unwrap();
    let other = ThreadId::new(18).unwrap();
    assert!(files.attach(1, id, ()));
    let inbox = Inbox::<u8, 2>::new();
    let (_ticket, receiver) = inbox.reserve_pair(BSP, BSP, 1).unwrap();
    let _reducer = receiver.bind(files.select(id).unwrap().witness(), &other);
}

#[test]
fn dispatch_return_keeps_the_local_root_until_the_registry_accepts_the_pin() {
    use crate::{direct_map::DirectMap, root_activity::RootActivity};

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum Outcome {
        Success,
        SliceError,
        EntryRefused,
        MissingRestore,
        StaleReservation,
    }

    for outcome in [
        Outcome::Success,
        Outcome::SliceError,
        Outcome::EntryRefused,
        Outcome::MissingRestore,
        Outcome::StaleReservation,
    ] {
        let owners = Scheduler::new().unwrap();
        let registry = Registry::new();
        let map = DirectMap::<2>::new();
        let inbox = Inbox::<Completion, 2>::new();
        let id = ThreadId::new(17).unwrap();
        let identity = (0x1000, id.get());
        let root = Root::new(identity, 0x1000, 7);
        let activity = RootActivity::new(identity);
        let mut live = Some(Live {
            id,
            root,
            slices: 0,
        });
        let admission = registry.begin_admission(0, root).unwrap();
        registry.commit_admission(admission).unwrap();
        owners.register_balanced(id, 1 << PEER).unwrap();

        let permit = map.try_slice(PEER).unwrap();
        let grant = owners.dispatch_local(PEER).unwrap().unwrap();
        let cpu = grant.slot();
        let generation = grant.generation();
        let active = permit.bind(cpu).unwrap();
        let (ticket, receiver) = inbox.reserve_pair(cpu, grant.queue(), generation).unwrap();
        let task = registry
            .assign(&mut live, 0, cpu, generation, reservation)
            .unwrap();
        assert_eq!(grant.thread(), task.record.id);
        assert!(activity.reserve_dispatch(identity, cpu, generation));
        let failed = matches!(
            outcome,
            Outcome::SliceError | Outcome::EntryRefused | Outcome::MissingRestore
        );
        if outcome == Outcome::EntryRefused {
            assert!(!activity.returned(identity, cpu, generation, false));
        } else {
            let lease = activity.enter_dispatch(identity, cpu, cpu, true).unwrap();
            assert!(!activity.returned(identity, cpu, generation, true));
            if outcome != Outcome::MissingRestore {
                lease.finish(identity, cpu);
            }
        }

        // The local observation is necessary but cannot discharge a pin on
        // its own. A changed frame count must still be refused by the ledger.
        let return_observed = outcome != Outcome::MissingRestore;
        assert_eq!(
            activity.returned(identity, cpu, generation, failed),
            return_observed
        );
        // Exercise the withdrawal boundary directly even when the executor
        // should already have stopped for a missing outer restoration.
        let accepted = owners.accept_return(grant.queue(), cpu, grant).unwrap();
        let receipt = active.withdraw(cpu, || {
            let receipt = registry.withdraw(task.pin, cpu, 0, accepted.generation(), || {
                if !activity.returned(identity, cpu, accepted.generation(), failed) {
                    return None;
                }
                let observed = reservation(task.record);
                Some(if outcome == Outcome::StaleReservation {
                    Root::new(identity, 0x1000, observed.frames + 1)
                } else {
                    observed
                })
            })?;
            assert!(activity.withdraw_dispatch(identity, cpu, accepted.generation(), failed));
            Ok(receipt)
        });

        if matches!(outcome, Outcome::MissingRestore | Outcome::StaleReservation) {
            let refusal = if outcome == Outcome::MissingRestore {
                RootError::ActiveRoot
            } else {
                RootError::Mismatch
            };
            assert_eq!(receipt, Err(refusal));
            assert!(!activity.inactive(identity));
            // The service stays closed to reclamation even if the local
            // receipt was valid. Production stops rather than retrying.
            assert_eq!(
                activity.returned(identity, cpu, generation, failed),
                return_observed
            );
            assert!(activity.begin_edit(identity).is_none());
            assert!(!activity.retire(identity));
            assert!(map.try_close().unwrap().try_upgrade().is_err());
            assert!(matches!(
                registry.detach(&mut live, 0, reservation),
                Err(RootError::Pinned)
            ));
            assert!(receiver.try_receive().is_err());
            assert_eq!(owners.revoke_inactive(BSP), Err(OwnerError::ActiveGrant));
            continue;
        }

        let receipt = receipt.unwrap();
        assert!(activity.inactive(identity));
        assert!(!activity.withdraw_dispatch(identity, cpu, generation, failed));
        assert!(map.try_close().unwrap().try_upgrade().is_ok());
        ticket.publish(Completion { accepted, receipt }).unwrap();
        assert!(matches!(
            registry.detach(&mut live, 0, reservation),
            Err(RootError::PendingReturn)
        ));
        let Ok(Completion { accepted, receipt }) = receiver.try_receive() else {
            panic!("missing dispatch return: {outcome:?}");
        };
        let (run, origin) = owners
            .accept_reduction(accepted.queue(), BSP, Some(BSP), accepted)
            .unwrap();
        assert_eq!(
            (origin, run.thread(), run.generation()),
            (cpu, id, generation)
        );
        assert_eq!(
            registry.consume_return(receipt, origin, run.generation(), root),
            Ok(0)
        );
        owners
            .finish(run.queue(), &run, Disposition::Retired)
            .unwrap();
        let detached = registry.detach(&mut live, 0, reservation).unwrap();
        assert!(activity.retire(identity));
        registry.commit_retirement(detached.retirement).unwrap();
        assert!(inbox.is_empty() && registry.is_empty() && owners.is_drained());
    }
}
