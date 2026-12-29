//! IRQ-serialized transactions over the sole canonical runnable owner.
//!
//! Every guard protects one bounded queue/table operation. Only value results
//! and existing typed grants leave the lock. The ordinary scheduler retains
//! verified BSP execution, process lifecycle, wait membership and root
//! authority. No Task, mapping, frame, external service or callback operation
//! may run while this leaf guard is held.

use crate::{
    arch::irq_lock::IrqLock,
    process::scheduler::{
        ThreadId,
        ownership::{
            ChildGrant, Cpu, Disposition, Error, Owners, ReturnGrant, Run, Wake, WakeClaim,
        },
    },
};

/// Bind one exact queue-issued generation to its verified physical owner.
/// Queue ordinals and hardware topology slots are different namespaces.
#[must_use]
#[derive(Debug, PartialEq, Eq)]
pub(super) struct BoundRun<Slot> {
    run: Run,
    slot: Slot,
}

impl<Slot: Copy> BoundRun<Slot> {
    pub(super) fn slot(&self) -> Slot {
        self.slot
    }

    pub(super) fn thread(&self) -> ThreadId {
        self.run.thread()
    }

    pub(super) fn generation(&self) -> u64 {
        self.run.generation()
    }
}

/// Only the local return observation can create this consuming value.
/// Keep the physical executor paired with its Run until scheduler reduction.
/// A later observation of the reducer is never a substitute for the origin.
#[must_use]
#[derive(Debug, PartialEq, Eq)]
pub(super) struct AcceptedReturn<Slot>(BoundRun<Slot>);

pub(super) struct RunnableOwner<const N: usize, const C: usize, const Q: usize> {
    owners: IrqLock<Owners<N, C, Q>>,
}

impl<const N: usize, const C: usize, const Q: usize> RunnableOwner<N, C, Q> {
    #[cfg(test)]
    pub(super) fn new() -> Result<Self, Error> {
        Ok(Self {
            owners: IrqLock::new(Owners::new()?),
        })
    }

    #[cfg(not(test))]
    pub(super) fn from_boot(routes: crate::arch::mp::KernelRoutes<C>) -> Result<Self, Error> {
        Ok(Self {
            owners: IrqLock::new(Owners::for_boot(routes.into_secondary())?),
        })
    }

    fn transact<T>(&self, operation: impl FnOnce(&mut Owners<N, C, Q>) -> T) -> T {
        // All operations below are local bounded bookkeeping. No guard or
        // reference to the canonical table can leave this private method.
        loop {
            if let Some(mut owners) = self.owners.try_lock() {
                return operation(&mut owners);
            }
            core::hint::spin_loop();
        }
    }

    pub(super) fn register_balanced(&self, id: ThreadId, affinity: u64) -> Result<Cpu, Error> {
        self.transact(|owners| owners.register_balanced(id, affinity))
    }

    #[cfg(test)]
    pub(super) fn dispatch(&self, cpu: Cpu) -> Result<Option<Run>, Error> {
        self.transact(|owners| owners.dispatch(cpu))
    }

    /// The caller supplies the masked registered CPU for this logical queue.
    /// Return the sole active grant with its physical execution authority.
    pub(super) fn dispatch_bound<Slot>(
        &self,
        cpu: Cpu,
        slot: Slot,
    ) -> Result<Option<BoundRun<Slot>>, Error> {
        self.transact(|owners| owners.dispatch(cpu))
            .map(|next| next.map(|run| BoundRun { run, slot }))
    }

    /// Acquire a fresh leaf only for the authoritative running-generation
    /// check. Neither the guest nor the root ledger runs under this guard.
    pub(super) fn accept_return<Slot: Eq>(
        &self,
        cpu: Cpu,
        observed: Slot,
        bound: BoundRun<Slot>,
    ) -> Result<AcceptedReturn<Slot>, Error> {
        if observed != bound.slot {
            return Err(Error::NotOwner);
        }
        self.transact(|owners| owners.verify_running(cpu, &bound.run))?;
        Ok(AcceptedReturn(bound))
    }

    /// Only the independently verified, masked bootstrap reducer may take
    /// the grant for lifecycle work. Recheck the original running generation
    /// after root withdrawal. The root receipt is consumed outside this leaf.
    pub(super) fn accept_reduction<Slot: Eq>(
        &self,
        queue: Cpu,
        idle: Slot,
        bootstrap: Option<Slot>,
        accepted: AcceptedReturn<Slot>,
    ) -> Result<(Run, Slot), Error> {
        if bootstrap != Some(idle) {
            return Err(Error::NotOwner);
        }
        let BoundRun { run, slot } = accepted.0;
        self.transact(|owners| owners.verify_running(queue, &run))?;
        Ok((run, slot))
    }

    pub(super) fn finish(
        &self,
        cpu: Cpu,
        run: &Run,
        disposition: Disposition,
    ) -> Result<(), Error> {
        self.transact(|owners| owners.finish(cpu, run, disposition))
    }

    pub(super) fn park(&self, cpu: Cpu, run: &Run) -> Result<Wake, Error> {
        self.transact(|owners| owners.park(cpu, run))
    }

    pub(super) fn validate_wake(&self, cpu: Cpu, grant: &Wake) -> Result<(), Error> {
        self.transact(|owners| owners.validate_wake(cpu, grant))
    }

    pub(super) fn wake(&self, cpu: Cpu, grant: &Wake) -> Result<(), Error> {
        self.transact(|owners| owners.wake(cpu, grant))
    }

    pub(super) fn reserve_wake(&self, cpu: Cpu, grant: &Wake) -> Result<WakeClaim, Error> {
        self.transact(|owners| owners.reserve_wake(cpu, grant))
    }

    pub(super) fn cancel_wake(&self, cpu: Cpu, claim: WakeClaim) -> Result<(), Error> {
        self.transact(|owners| owners.cancel_wake(cpu, claim))
    }

    pub(super) fn commit_wake(&self, cpu: Cpu, claim: WakeClaim) -> Result<(), Error> {
        self.transact(|owners| owners.commit_wake(cpu, claim))
    }

    pub(super) fn reserve_return_with_wake(
        &self,
        cpu: Cpu,
        run: &Run,
        peer: Option<&Wake>,
    ) -> Result<ReturnGrant, Error> {
        self.transact(|owners| owners.reserve_return_with_wake(cpu, run, peer))
    }

    pub(super) fn commit_return(
        &self,
        cpu: Cpu,
        grant: ReturnGrant,
        peer_replied: bool,
    ) -> Result<(), Error> {
        self.transact(|owners| owners.commit_return(cpu, grant, peer_replied))
    }

    pub(super) fn validate_child_after_return(
        &self,
        cpu: Cpu,
        run: &Run,
        child: ThreadId,
        affinity: u64,
    ) -> Result<(), Error> {
        self.transact(|owners| owners.validate_child_after_return(cpu, run, child, affinity))
    }

    pub(super) fn reserve_child_after_return(
        &self,
        cpu: Cpu,
        run: &Run,
        child: ThreadId,
        affinity: u64,
    ) -> Result<ChildGrant, Error> {
        self.transact(|owners| owners.reserve_child_after_return(cpu, run, child, affinity))
    }

    pub(super) fn cancel_child(&self, cpu: Cpu, run: &Run, grant: ChildGrant) -> Result<(), Error> {
        self.transact(|owners| owners.cancel_child(cpu, run, grant))
    }

    pub(super) fn commit_child_after_return(
        &self,
        cpu: Cpu,
        run: &Run,
        grant: ChildGrant,
    ) -> Result<(), Error> {
        self.transact(|owners| owners.commit_child_after_return(cpu, run, grant))
    }

    pub(super) fn is_empty(&self, cpu: Cpu) -> Result<bool, Error> {
        self.transact(|owners| owners.is_empty(cpu))
    }

    pub(super) fn revoke_inactive(&self, cpu: Cpu) -> Result<(), Error> {
        self.transact(|owners| owners.revoke_inactive(cpu))
    }

    pub(super) fn is_drained(&self) -> bool {
        self.transact(|owners| owners.is_drained())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arch::irq_lock::test_interrupts_enabled;
    use std::sync::Barrier;

    fn id(raw: u64) -> ThreadId {
        ThreadId::new(raw).unwrap()
    }

    #[test]
    fn contending_handles_restore_local_if_and_one_dispatch_grant() {
        let owner = RunnableOwner::<2, 1, 2>::new().unwrap();
        assert_eq!(owner.register_balanced(id(1), 1), Ok(0));
        let held = owner.owners.try_lock().unwrap();
        let attempted = Barrier::new(2);
        std::thread::scope(|scope| {
            let peer = scope.spawn(|| {
                assert!(test_interrupts_enabled());
                assert!(owner.owners.try_lock().is_none());
                assert!(test_interrupts_enabled());
                attempted.wait();
                let run = owner.dispatch(0).unwrap().unwrap();
                assert_eq!(run.thread(), id(1));
                assert!(test_interrupts_enabled());
                assert!(owner.owners.try_lock().is_some());
                assert_eq!(owner.dispatch(0), Err(Error::ActiveGrant));
                let grant = owner.park(0, &run).unwrap();
                owner.validate_wake(0, &grant).unwrap();
                let claim = owner.reserve_wake(0, &grant).unwrap();
                assert!(test_interrupts_enabled());
                assert!(owner.owners.try_lock().is_some());
                owner.cancel_wake(0, claim).unwrap();
                let claim = owner.reserve_wake(0, &grant).unwrap();
                owner.commit_wake(0, claim).unwrap();
                assert!(test_interrupts_enabled());
                let run = owner.dispatch(0).unwrap().unwrap();
                let grant = owner.park(0, &run).unwrap();
                owner.wake(0, &grant).unwrap();
            });
            attempted.wait();
            assert!(!test_interrupts_enabled());
            drop(held);
            assert!(test_interrupts_enabled());
            peer.join().unwrap();
        });
        let run = owner.dispatch(0).unwrap().unwrap();
        owner.finish(0, &run, Disposition::Retired).unwrap();
        assert!(owner.is_empty(0).unwrap());
        owner.revoke_inactive(0).unwrap();
        assert!(owner.is_drained());
        assert!(test_interrupts_enabled());
    }

    #[test]
    fn separate_handles_reserve_and_resolve_child_grants_with_independent_bookkeeping() {
        let owner = RunnableOwner::<4, 2, 2>::new().unwrap();
        assert_eq!(owner.register_balanced(id(1), 1), Ok(0));
        assert_eq!(owner.register_balanced(id(2), 2), Ok(1));
        let phase = Barrier::new(2);
        std::thread::scope(|scope| {
            for cpu in 0..2 {
                let owner = &owner;
                let phase = &phase;
                scope.spawn(move || {
                    let parent = owner.dispatch(cpu).unwrap().unwrap();
                    assert_eq!(parent.thread(), id(cpu as u64 + 1));
                    let child = id(cpu as u64 + 3);
                    let affinity = 1 << cpu;
                    owner
                        .validate_child_after_return(cpu, &parent, child, affinity)
                        .unwrap();
                    let grant = owner
                        .reserve_child_after_return(cpu, &parent, child, affinity)
                        .unwrap();
                    assert!(test_interrupts_enabled());
                    phase.wait();
                    assert_eq!(
                        owner.finish(cpu, &parent, Disposition::Ready),
                        Err(Error::ActiveGrant)
                    );
                    if cpu == 0 {
                        owner
                            .commit_child_after_return(cpu, &parent, grant)
                            .unwrap();
                        for expected in [parent.thread(), child] {
                            let run = owner.dispatch(cpu).unwrap().unwrap();
                            assert_eq!(run.thread(), expected);
                            owner.finish(cpu, &run, Disposition::Retired).unwrap();
                        }
                    } else {
                        owner.cancel_child(cpu, &parent, grant).unwrap();
                        let reply = owner.reserve_return_with_wake(cpu, &parent, None).unwrap();
                        assert!(test_interrupts_enabled());
                        owner.commit_return(cpu, reply, false).unwrap();
                        let done = owner.dispatch(cpu).unwrap().unwrap();
                        assert_eq!(done.thread(), parent.thread());
                        owner.finish(cpu, &done, Disposition::Retired).unwrap();
                    }
                    assert!(test_interrupts_enabled());
                    assert!(owner.is_empty(cpu).unwrap());
                    phase.wait();
                });
            }
        });
        assert!(owner.is_drained());
    }

    #[test]
    fn ipc_peer_and_current_reply_do_not_hold_the_leaf_during_delivery() {
        let owner = RunnableOwner::<2, 1, 2>::new().unwrap();
        owner.register_balanced(id(1), 1).unwrap();
        owner.register_balanced(id(2), 1).unwrap();
        let receiver = owner.dispatch(0).unwrap().unwrap();
        let waiting = owner.park(0, &receiver).unwrap();
        let sender = owner.dispatch(0).unwrap().unwrap();
        let claim = owner
            .reserve_return_with_wake(0, &sender, Some(&waiting))
            .unwrap();
        assert!(test_interrupts_enabled());
        assert!(owner.owners.try_lock().is_some());
        assert_eq!(owner.dispatch(0), Err(Error::ActiveGrant));
        assert_eq!(owner.validate_wake(0, &waiting), Err(Error::StaleGrant));
        owner.commit_return(0, claim, true).unwrap();
        assert!(test_interrupts_enabled());
        for expected in [receiver.thread(), sender.thread()] {
            let next = owner.dispatch(0).unwrap().unwrap();
            assert_eq!(next.thread(), expected);
            owner.finish(0, &next, Disposition::Retired).unwrap();
        }
        assert!(owner.is_drained());
    }

    #[test]
    fn nonzero_physical_slot_returns_through_its_exact_queue_only() {
        let owner = RunnableOwner::<2, 2, 2>::new().unwrap();
        assert_eq!(owner.register_balanced(id(1), 1), Ok(0));
        let bound = owner.dispatch_bound(0, 7u32).unwrap().unwrap();
        assert_eq!(bound.slot(), 7);
        assert_eq!(bound.thread(), id(1));
        assert!(bound.generation() > 0);
        assert!(test_interrupts_enabled());
        let accepted = owner.accept_return(0, 7, bound).unwrap();
        let (run, origin) = owner.accept_reduction(0, 7, Some(7), accepted).unwrap();
        assert_eq!(origin, 7);
        assert!(test_interrupts_enabled());
        owner.finish(0, &run, Disposition::Retired).unwrap();
        assert!(owner.is_drained());
    }

    #[test]
    fn unrelated_queue_or_cpu_cannot_acknowledge_the_current_dispatch() {
        for (queue, slot) in [(1, 7), (0, 3)] {
            let owner = RunnableOwner::<2, 2, 2>::new().unwrap();
            owner.register_balanced(id(1), 1).unwrap();
            let bound = owner.dispatch_bound(0, 7).unwrap().unwrap();
            assert_eq!(
                owner.accept_return(queue, slot, bound),
                Err(Error::NotOwner)
            );
            assert!(test_interrupts_enabled());
            assert_eq!(owner.dispatch(0), Err(Error::ActiveGrant));
            assert_eq!(owner.revoke_inactive(0), Err(Error::ActiveGrant));
        }
    }

    #[test]
    fn prior_dispatch_on_the_same_physical_slot_cannot_complete_a_later_run() {
        let owner = RunnableOwner::<1, 1, 1>::new().unwrap();
        owner.register_balanced(id(1), 1).unwrap();
        let previous = owner.dispatch_bound(0, 5).unwrap().unwrap();
        owner.finish(0, &previous.run, Disposition::Ready).unwrap();
        let current = owner.dispatch_bound(0, 5).unwrap().unwrap();
        assert_ne!(previous.generation(), current.generation());
        assert_eq!(owner.accept_return(0, 5, previous), Err(Error::StaleGrant));
        assert!(test_interrupts_enabled());
        assert_eq!(owner.dispatch(0), Err(Error::ActiveGrant));
        let accepted = owner.accept_return(0, 5, current).unwrap();
        let (run, origin) = owner.accept_reduction(0, 5, Some(5), accepted).unwrap();
        assert_eq!(origin, 5);
        owner.finish(0, &run, Disposition::Retired).unwrap();
        assert!(owner.is_drained());
    }

    #[test]
    fn reducer_identity_never_replaces_the_returning_owner_or_changes_if() {
        let owner = RunnableOwner::<1, 1, 1>::new().unwrap();
        owner.register_balanced(id(1), 1).unwrap();
        let bound = owner.dispatch_bound(0, 7).unwrap().unwrap();
        let generation = bound.generation();
        let accepted = owner.accept_return(0, 7, bound).unwrap();
        // Distinct host labels distinguish the two identities. This does
        // not give a secondary CPU a dispatch or lifecycle grant.
        let masked = IrqLock::new(());
        let guard = masked.try_lock().unwrap();
        assert!(!test_interrupts_enabled());
        let (run, origin) = owner.accept_reduction(0, 4, Some(4), accepted).unwrap();
        assert!(!test_interrupts_enabled());
        drop(guard);
        assert!(test_interrupts_enabled());
        assert_eq!(origin, 7);
        assert_eq!(run.thread(), id(1));
        assert_eq!(run.generation(), generation);
        owner.finish(0, &run, Disposition::Retired).unwrap();
        assert!(owner.is_drained());
    }

    #[test]
    fn absent_foreign_or_wrong_queue_reducer_leaves_the_active_grant_intact() {
        for (queue, registered) in [(0, None), (0, Some(7)), (1, Some(4))] {
            let owner = RunnableOwner::<1, 2, 1>::new().unwrap();
            owner.register_balanced(id(1), 1).unwrap();
            let bound = owner.dispatch_bound(0, 7).unwrap().unwrap();
            let accepted = owner.accept_return(0, 7, bound).unwrap();
            assert_eq!(owner.accept_reduction(queue, 4, registered, accepted), Err(Error::NotOwner));
            assert!(test_interrupts_enabled());
            assert_eq!(owner.dispatch(0), Err(Error::ActiveGrant));
            assert_eq!(owner.revoke_inactive(0), Err(Error::ActiveGrant));
        }
    }

    #[test]
    fn accepted_result_cannot_reduce_the_next_run_of_the_same_task() {
        let owner = RunnableOwner::<1, 1, 1>::new().unwrap();
        owner.register_balanced(id(1), 1).unwrap();
        let bound = owner.dispatch_bound(0, 6).unwrap().unwrap();
        let old = owner.accept_return(0, 6, bound).unwrap();
        // Only this module's tests can borrow the unconsumed grant directly.
        owner.finish(0, &old.0.run, Disposition::Ready).unwrap();
        let current = owner.dispatch_bound(0, 6).unwrap().unwrap();
        assert_ne!(old.0.generation(), current.generation());
        assert_eq!(owner.accept_reduction(0, 6, Some(6), old), Err(Error::StaleGrant));
        assert!(test_interrupts_enabled());
        assert_eq!(owner.dispatch(0), Err(Error::ActiveGrant));
        let accepted = owner.accept_return(0, 6, current).unwrap();
        let (run, _) = owner.accept_reduction(0, 6, Some(6), accepted).unwrap();
        owner.finish(0, &run, Disposition::Retired).unwrap();
        assert!(owner.is_drained());
    }
}
