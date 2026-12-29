//! Host-only composition of the native scheduler leaves. The test owner
//! admits two logical queues; production route admission is unchanged.
//! Both live records remain in their original slots while they are loaned.
//! The ordinary issuer and the only reducer are the host test thread.

use crate::{
    arch::irq_lock::test_interrupts_enabled,
    completion_inbox::Inbox,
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
    let reserved = inbox.reserve(local.slot(), local.queue(), first).unwrap();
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
    let second = std::thread::scope(|scope| {
        scope
            .spawn(|| {
                assert!(test_interrupts_enabled());
                let bound = owners.dispatch_local(PEER).unwrap().unwrap();
                let generation = bound.generation();
                assert!(generation > first);
                assert_eq!((bound.queue(), bound.slot()), (PEER, PEER));
                let ticket = inbox
                    .reserve(bound.slot(), bound.queue(), generation)
                    .unwrap();
                assert!(inbox.reserve(BSP, BSP, generation).is_none());
                assert!(matches!(
                    registry.assign(remote, 0, BSP, generation, reservation),
                    Err(RootError::Pinned)
                ));
                let task = registry
                    .assign(remote, 0, PEER, generation, reservation)
                    .unwrap();
                assert_eq!(task.record.id, bound.thread());
                task.record.slices += 1;
                assert!(test_interrupts_enabled());
                assert_eq!(owners.revoke_inactive(BSP), Err(OwnerError::ActiveGrant));
                let accepted = owners.accept_return(PEER, PEER, bound).unwrap();
                let receipt = registry
                    .withdraw(task.pin, PEER, 0, accepted.generation(), || {
                        inactive(task.record)
                    })
                    .unwrap();
                ticket.publish(Completion { accepted, receipt }).unwrap();
                assert!(test_interrupts_enabled());
                generation
            })
            .join()
            .unwrap()
    });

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
    for (cpu, index, generation, frames) in [(PEER, 0, second, 9), (BSP, 1, first, 7)] {
        assert!(!inbox.is_empty());
        assert!(inbox.reserve(cpu, cpu, generation).is_none());
        assert!(matches!(
            registry.detach(&mut live, index, reservation),
            Err(RootError::PendingReturn)
        ));
        let Completion { accepted, receipt } = inbox.take(cpu, cpu, generation).unwrap();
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
        let detached = registry.detach(&mut live, index, reservation).unwrap();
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
