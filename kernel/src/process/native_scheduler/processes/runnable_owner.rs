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
    // The topology value can be copied. The right to enter is CPU-local.
    _local: core::marker::PhantomData<*const ()>,
}

impl<Slot: Copy> BoundRun<Slot> {
    pub(super) fn queue(&self) -> Cpu {
        self.run.queue()
    }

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

#[cfg(not(test))]
type DispatchSlot = crate::arch::mp::NativeCpuSlot;
#[cfg(test)]
type DispatchSlot = usize;

// Resolution may cross a thread boundary only after local withdrawal.
// If a bound grant ever acquires Send or Sync, the inferred witness below
// becomes ambiguous. Check the real kernel slot as well as the host ordinal.
const _: fn() = || {
    trait Local<W> {
        fn check() {}
    }
    struct Transfer;
    struct Share;
    impl<T> Local<()> for T {}
    impl<T: Send> Local<Transfer> for T {}
    impl<T: Sync> Local<Share> for T {}
    let _ = <BoundRun<DispatchSlot> as Local<_>>::check;
    fn movable<T: Send + 'static>() {}
    movable::<AcceptedReturn>();
};

/// The physical origin stays attached to its queue-issued grant until
/// reduction. There is no constructor outside the verified return path.
#[must_use]
#[derive(Debug, PartialEq, Eq)]
pub(super) struct AcceptedReturn {
    run: Run,
    origin: DispatchSlot,
}

impl AcceptedReturn {
    pub(super) fn queue(&self) -> Cpu {
        self.run.queue()
    }

    pub(super) fn generation(&self) -> u64 {
        self.run.generation()
    }
}

/// Preserve the reason under the same leaf that refused admission. A later
/// observation of shutdown must never hide a pre-existing route failure.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum AdmissionError {
    Closed(Error),
    Owner(Error),
}

impl AdmissionError {
    fn cause(self) -> Error {
        match self {
            Self::Closed(error) | Self::Owner(error) => error,
        }
    }
}

/// One irreversible shutdown bit lives in the canonical queue leaf. Sampling
/// an empty inbox is useful for teardown only after this gate is closed.
struct AdmissionState<const N: usize, const C: usize, const Q: usize> {
    table: Owners<N, C, Q>,
    closed: bool,
}

pub(super) struct RunnableOwner<const N: usize, const C: usize, const Q: usize> {
    // Immutable physical ordinals, independent of admission and GDT addresses.
    // 0xff never aliases a slot in the at-most-64-entry affinity mask.
    physical: [u8; C],
    owners: IrqLock<AdmissionState<N, C, Q>>,
}

impl<const N: usize, const C: usize, const Q: usize> RunnableOwner<N, C, Q> {
    #[cfg(test)]
    pub(super) fn new() -> Result<Self, Error> {
        Ok(Self {
            physical: core::array::from_fn(|cpu| cpu as u8),
            owners: IrqLock::new(AdmissionState {
                table: Owners::new()?,
                closed: false,
            }),
        })
    }

    #[cfg(not(test))]
    pub(super) fn from_boot(routes: crate::arch::mp::KernelRoutes<C>) -> Result<Self, Error> {
        Self::from_routes(routes.bootstrap(), routes.into_secondary())
    }

    fn from_routes(bsp: usize, secondary: [Option<usize>; C]) -> Result<Self, Error> {
        let owners = Owners::for_boot(secondary)?;
        if bsp >= C {
            return Err(Error::InvalidCpu);
        }
        let mut physical = [u8::MAX; C];
        physical[0] = bsp as u8;
        let mut seen = 1_u64 << bsp;
        for (queue, slot) in secondary.into_iter().enumerate().skip(1) {
            if let Some(slot) = slot {
                if slot >= C || seen & (1_u64 << slot) != 0 {
                    return Err(Error::InvalidCpu);
                }
                seen |= 1_u64 << slot;
                physical[queue] = slot as u8;
            }
        }
        Ok(Self {
            physical,
            owners: IrqLock::new(AdmissionState {
                table: owners,
                closed: false,
            }),
        })
    }

    pub(super) fn boot_snapshot(
        &self,
        init: ThreadId,
    ) -> Option<crate::process::scheduler::ownership::BootSnapshot> {
        self.access(|state| {
            if state.closed {
                return None;
            }
            state.table.boot_snapshot(init, &self.physical)
        })
    }

    fn check_route(&self, cpu: Cpu, slot: DispatchSlot) -> Result<(), Error> {
        #[cfg(not(test))]
        let slot = slot.index();
        let expected = self.physical.get(cpu).ok_or(Error::InvalidCpu)?;
        if slot >= C || usize::from(*expected) != slot {
            return Err(Error::NotOwner);
        }
        Ok(())
    }

    fn access<T>(&self, operation: impl FnOnce(&mut AdmissionState<N, C, Q>) -> T) -> T {
        // All operations below are local bounded bookkeeping. No guard or
        // reference to the canonical table can leave this private method.
        loop {
            if let Some(mut owners) = self.owners.try_lock() {
                return operation(&mut owners);
            }
            core::hint::spin_loop();
        }
    }

    fn transact<T>(&self, operation: impl FnOnce(&mut Owners<N, C, Q>) -> T) -> T {
        self.access(|state| operation(&mut state.table))
    }

    fn admit<T>(
        &self,
        operation: impl FnOnce(&mut Owners<N, C, Q>) -> Result<T, Error>,
    ) -> Result<T, AdmissionError> {
        self.access(|state| {
            if state.closed {
                return Err(AdmissionError::Closed(Error::CpuUnavailable));
            }
            operation(&mut state.table).map_err(AdmissionError::Owner)
        })
    }

    /// Linearize against registration, child reservations and queue removal
    /// for execution. Never reopen on failed shutdown. Already issued grants
    /// remain charged until their exact completion or cancellation.
    pub(super) fn close_admission(&self) {
        self.access(|state| state.closed = true);
    }

    /// A closed leaf admits no new dispatch. Account for a previously issued
    /// run even before its executor has reserved completion capacity.
    pub(super) fn verify_quiescent(&self, cpu: Cpu) -> Result<(), Error> {
        self.access(|state| {
            if !state.closed {
                return Err(Error::CpuUnavailable);
            }
            state.table.verify_inactive(cpu)
        })
    }

    pub(super) fn register_balanced(&self, id: ThreadId, affinity: u64) -> Result<Cpu, Error> {
        self.admit(|owners| owners.register_balanced(id, affinity))
            .map_err(AdmissionError::cause)
    }

    #[cfg(test)]
    pub(super) fn dispatch(&self, cpu: Cpu) -> Result<Option<Run>, Error> {
        self.admit(|owners| owners.dispatch(cpu))
            .map_err(AdmissionError::cause)
    }

    /// Resolve the observed physical slot through the immutable boot map.
    /// Never use a topology index as a queue or fall back to queue zero.
    /// Admission is still checked under the queue lock on every dispatch.
    pub(super) fn dispatch_local(
        &self,
        slot: DispatchSlot,
    ) -> Result<Option<BoundRun<DispatchSlot>>, Error> {
        #[cfg(not(test))]
        let index = slot.index();
        #[cfg(test)]
        let index = slot;
        if index >= C {
            return Err(Error::NotOwner);
        }
        let queue = self
            .physical
            .iter()
            .position(|&physical| usize::from(physical) == index)
            .ok_or(Error::NotOwner)?;
        self.dispatch_bound(queue, slot)
    }

    /// A cached topology observation is not local dispatch authority.
    /// Resample the masked, vacant entry binding before queue removal.
    fn dispatch_bound(
        &self,
        cpu: Cpu,
        slot: DispatchSlot,
    ) -> Result<Option<BoundRun<DispatchSlot>>, Error> {
        #[cfg(not(test))]
        let observe = crate::process::idle_native_owner;
        #[cfg(test)]
        let observe = || Some(slot);
        self.pull_local(cpu, slot, observe)
    }

    fn pull_local(
        &self,
        cpu: Cpu,
        slot: DispatchSlot,
        observe: impl FnOnce() -> Option<DispatchSlot>,
    ) -> Result<Option<BoundRun<DispatchSlot>>, Error> {
        self.check_route(cpu, slot)?;
        // Never inspect hardware inside the runnable leaf. Shutdown can
        // still win this interval; admit rechecks closure under the lock.
        if observe() != Some(slot) {
            return Err(Error::NotOwner);
        }
        self.admit(|owners| owners.dispatch(cpu))
            .map_err(AdmissionError::cause)
            .map(|next| {
                next.map(|run| BoundRun {
                    run,
                    slot,
                    _local: core::marker::PhantomData,
                })
            })
    }

    /// Acquire a fresh leaf only for the authoritative running-generation
    /// check. Neither the guest nor the root ledger runs under this guard.
    pub(super) fn accept_return(
        &self,
        cpu: Cpu,
        observed: DispatchSlot,
        bound: BoundRun<DispatchSlot>,
    ) -> Result<AcceptedReturn, Error> {
        self.check_route(cpu, observed)?;
        if observed != bound.slot {
            return Err(Error::NotOwner);
        }
        self.transact(|owners| owners.verify_running(cpu, &bound.run))?;
        Ok(AcceptedReturn {
            run: bound.run,
            origin: observed,
        })
    }

    /// The masked idle observer must independently match the bootstrap
    /// registration and its canonical queue. Recheck the original execution
    /// grant after root withdrawal. The root ledger stays outside this leaf.
    pub(super) fn accept_reduction(
        &self,
        queue: Cpu,
        idle: DispatchSlot,
        bootstrap: Option<DispatchSlot>,
        accepted: AcceptedReturn,
    ) -> Result<(Run, DispatchSlot), Error> {
        if bootstrap != Some(idle) {
            return Err(Error::NotOwner);
        }
        // Both constructors bind queue zero to the bootstrap descriptor.
        // A peer's own valid physical route cannot authorize reduction.
        self.check_route(0, idle)?;
        let AcceptedReturn { run, origin } = accepted;
        self.check_route(queue, origin)?;
        self.transact(|owners| owners.verify_running(queue, &run))?;
        Ok((run, origin))
    }

    /// Linearize placement with closure. A returning slice is already
    /// charged: shutdown permits its exact local finish, but cannot send
    /// new ready work to a peer after observing the closed leaf.
    pub(super) fn requeue_after_slice(&self, run: &Run) -> Result<Cpu, Error> {
        self.access(|state| {
            let cpu = run.queue();
            if state.closed {
                state.table.finish(cpu, run, Disposition::Ready)?;
                return Ok(cpu);
            }
            state.table.requeue_after_slice(cpu, run)
        })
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

    #[cfg(test)]
    pub(super) fn validate_wake(&self, cpu: Cpu, grant: &Wake) -> Result<(), Error> {
        self.transact(|owners| owners.validate_wake(cpu, grant))
    }

    #[cfg(test)]
    pub(super) fn wake(&self, cpu: Cpu, grant: &Wake) -> Result<(), Error> {
        self.transact(|owners| owners.wake(cpu, grant))
    }

    // The condition consumer is not necessarily the suspended owner.
    // Only the canonical blocked generation can select a ready queue.
    pub(super) fn reserve_condition(&self, grant: &Wake) -> Result<WakeClaim, Error> {
        self.transact(|owners| owners.reserve_condition(grant))
    }

    pub(super) fn cancel_wake(&self, claim: WakeClaim) -> Result<(), Error> {
        self.transact(|owners| owners.cancel_wake(claim.destination(), claim))
    }

    pub(super) fn commit_condition(&self, claim: WakeClaim) -> Result<(), Error> {
        self.transact(|owners| owners.commit_condition(claim))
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
        child_cpu: Cpu,
    ) -> Result<(), AdmissionError> {
        self.admit(|owners| {
            owners.validate_child_after_return(cpu, run, child, affinity, child_cpu)
        })
    }

    pub(super) fn reserve_child_after_return(
        &self,
        cpu: Cpu,
        run: &Run,
        child: ThreadId,
        affinity: u64,
        child_cpu: Cpu,
    ) -> Result<ChildGrant, AdmissionError> {
        self.admit(|owners| owners.reserve_child_after_return(cpu, run, child, affinity, child_cpu))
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
    fn boot_observes_registered_init_and_physical_parked_slots_without_dispatch() {
        for (bsp, routes, mask) in [
            (0, [None, Some(1), Some(2), Some(3)], 0xe_u64),
            (2, [None, Some(0), Some(1), Some(3)], 0xb),
            (2, [None, Some(0), Some(1), None], 0x3),
            (2, [None; 4], 0),
            (0, [None; 4], 0),
        ] {
            let owner = RunnableOwner::<2, 4, 2>::from_routes(bsp, routes).unwrap();
            assert!(owner.boot_snapshot(id(1)).is_none());
            owner.register_balanced(id(1), 1).unwrap();
            assert!(owner.boot_snapshot(id(2)).is_none());
            let routes = owner.boot_snapshot(id(1)).unwrap();
            assert!(test_interrupts_enabled());
            assert_eq!(routes.bsp_slot, bsp);
            assert_eq!(routes.parked_mask, mask);
            assert_eq!(routes.parked, mask.count_ones() as usize);
            assert_eq!(routes.eligible, 1);
            let run = owner.dispatch_bound(0, bsp).unwrap().unwrap();
            assert_eq!(run.thread(), id(1));
            assert!(owner.boot_snapshot(id(1)).is_none());
        }
        let single = RunnableOwner::<1, 1, 1>::from_routes(0, [None]).unwrap();
        single.register_balanced(id(1), 1).unwrap();
        let routes = single.boot_snapshot(id(1)).unwrap();
        assert_eq!(
            (
                routes.bsp_slot,
                routes.parked,
                routes.parked_mask,
                routes.eligible
            ),
            (0, 0, 0, 1)
        );
    }

    #[test]
    fn boot_rejects_holes_and_disagreement_between_installed_policy_and_slots() {
        for (bsp, routes) in [
            (0, [None, Some(1), None, Some(3)]),
            (3, [None, Some(0), None, None]),
            (0, [None, Some(2), Some(1), None]),
        ] {
            let owner = RunnableOwner::<1, 4, 1>::from_routes(bsp, routes).unwrap();
            owner.register_balanced(id(1), 1).unwrap();
            assert!(owner.boot_snapshot(id(1)).is_none());
        }
        let mut owner =
            RunnableOwner::<1, 4, 1>::from_routes(0, [None, Some(1), None, None]).unwrap();
        owner.register_balanced(id(1), 1).unwrap();
        for physical in [
            [0, u8::MAX, u8::MAX, u8::MAX],
            [0, 1, 2, u8::MAX],
            [0, 0, u8::MAX, u8::MAX],
            [4, 1, u8::MAX, u8::MAX],
        ] {
            owner.physical = physical;
            assert!(owner.boot_snapshot(id(1)).is_none());
        }
        owner.physical = [0, 1, u8::MAX, u8::MAX];
        assert!(owner.boot_snapshot(id(1)).is_some());
        owner.close_admission();
        assert!(owner.boot_snapshot(id(1)).is_none());
    }

    #[test]
    fn boot_rejects_an_extra_eligible_owner_or_unexpected_initial_record() {
        let multiple = RunnableOwner::<2, 2, 2>::new().unwrap();
        multiple.register_balanced(id(1), 1).unwrap();
        assert!(multiple.boot_snapshot(id(1)).is_none());
        let owner = RunnableOwner::<2, 2, 2>::from_routes(0, [None, Some(1)]).unwrap();
        owner.register_balanced(id(1), 3).unwrap();
        assert!(owner.boot_snapshot(id(1)).is_none());
        let owner = RunnableOwner::<2, 2, 2>::from_routes(0, [None, Some(1)]).unwrap();
        owner.register_balanced(id(1), 1).unwrap();
        owner.register_balanced(id(2), 1).unwrap();
        assert!(owner.boot_snapshot(id(1)).is_none());
    }

    #[test]
    fn shutdown_preflight_preserves_ready_and_blocked_records_until_revocation() {
        let owner = RunnableOwner::<2, 1, 2>::new().unwrap();
        assert_eq!(owner.verify_quiescent(0), Err(Error::CpuUnavailable));
        owner.register_balanced(id(1), 1).unwrap();
        owner.register_balanced(id(2), 1).unwrap();
        let run = owner.dispatch(0).unwrap().unwrap();
        let grant = owner.park(0, &run).unwrap();
        owner.close_admission();
        assert_eq!(owner.verify_quiescent(0), Ok(()));
        assert_eq!(owner.is_empty(0), Ok(false));
        assert_eq!(owner.validate_wake(0, &grant), Ok(()));
        assert!(!owner.is_drained());
        owner.revoke_inactive(0).unwrap();
        assert!(owner.is_drained());
        assert!(test_interrupts_enabled());
    }

    #[test]
    fn shutdown_preflight_observes_a_peer_before_it_reserves_an_inbox() {
        let owner = RunnableOwner::<1, 2, 1>::new().unwrap();
        owner.register_balanced(id(1), 2).unwrap();
        let grant = owner.dispatch_local(1).unwrap().unwrap();
        owner.close_admission();
        assert_eq!(owner.verify_quiescent(0), Err(Error::ActiveGrant));
        let returned = owner.accept_return(1, 1, grant).unwrap();
        assert_eq!(owner.verify_quiescent(0), Err(Error::ActiveGrant));
        let (run, _) = owner.accept_reduction(1, 0, Some(0), returned).unwrap();
        owner.finish(1, &run, Disposition::Ready).unwrap();
        assert_eq!(owner.verify_quiescent(0), Err(Error::NotOwner));
        assert_eq!(owner.is_empty(1), Ok(false));
        assert_eq!(owner.verify_quiescent(1), Ok(()));
        owner.revoke_inactive(1).unwrap();
        assert!(owner.is_drained());
        assert!(test_interrupts_enabled());
    }

    #[test]
    fn closed_routes_refuse_every_new_grant_even_after_empty_revocation() {
        let owner = RunnableOwner::<3, 3, 2>::from_routes(2, [None, Some(0), None]).unwrap();
        owner.register_balanced(id(1), 1).unwrap();
        owner.close_admission();
        owner.close_admission();
        assert_eq!(
            owner.register_balanced(id(2), 1),
            Err(Error::CpuUnavailable)
        );
        assert_eq!(owner.dispatch(0), Err(Error::CpuUnavailable));
        assert_eq!(owner.dispatch_bound(0, 2), Err(Error::CpuUnavailable));
        assert_eq!(owner.dispatch_local(2), Err(Error::CpuUnavailable));
        assert_eq!(owner.dispatch_local(0), Err(Error::CpuUnavailable));
        assert_eq!(owner.dispatch_local(1), Err(Error::NotOwner));
        assert_eq!(owner.dispatch_bound(0, 0), Err(Error::NotOwner));
        assert_eq!(owner.is_empty(0), Ok(false));
        assert!(!owner.is_drained());
        owner.revoke_inactive(0).unwrap();
        assert!(owner.is_drained());
        assert_eq!(
            owner.register_balanced(id(1), 1),
            Err(Error::CpuUnavailable)
        );
        assert_eq!(owner.dispatch_local(2), Err(Error::CpuUnavailable));
        assert!(test_interrupts_enabled());
    }

    #[test]
    fn close_between_child_preflight_and_reservation_does_not_disguise_a_route_error() {
        let owner = RunnableOwner::<2, 2, 2>::from_routes(1, [None, Some(0)]).unwrap();
        owner.register_balanced(id(1), 1).unwrap();
        let parent = owner.dispatch(0).unwrap().unwrap();
        owner
            .validate_child_after_return(0, &parent, id(2), 1, 0)
            .unwrap();
        let parked = owner.reserve_child_after_return(0, &parent, id(2), 2, 1);
        std::thread::scope(|scope| scope.spawn(|| owner.close_admission()).join().unwrap());
        assert_eq!(parked, Err(AdmissionError::Owner(Error::CpuUnavailable)));
        assert_eq!(
            owner.reserve_child_after_return(0, &parent, id(2), 1, 0),
            Err(AdmissionError::Closed(Error::CpuUnavailable))
        );
        owner.finish(0, &parent, Disposition::Ready).unwrap();
        assert_eq!(owner.dispatch_local(1), Err(Error::CpuUnavailable));
        owner.revoke_inactive(0).unwrap();
        assert!(owner.is_drained());
        assert!(test_interrupts_enabled());
    }

    #[test]
    fn outstanding_child_is_resolved_but_no_new_child_can_be_admitted_on_close() {
        for publish in [false, true] {
            let owner = RunnableOwner::<3, 1, 3>::new().unwrap();
            owner.register_balanced(id(1), 1).unwrap();
            let parent = owner.dispatch(0).unwrap().unwrap();
            let granted = owner
                .reserve_child_after_return(0, &parent, id(2), 1, 0)
                .unwrap();
            owner.close_admission();
            assert_eq!(owner.revoke_inactive(0), Err(Error::ActiveGrant));
            assert_eq!(
                owner.validate_child_after_return(0, &parent, id(3), 1, 0),
                Err(AdmissionError::Closed(Error::CpuUnavailable))
            );
            assert_eq!(
                owner.reserve_child_after_return(0, &parent, id(3), 1, 0),
                Err(AdmissionError::Closed(Error::CpuUnavailable))
            );
            if publish {
                owner
                    .commit_child_after_return(0, &parent, granted)
                    .unwrap();
            } else {
                owner.cancel_child(0, &parent, granted).unwrap();
                assert_eq!(
                    owner.reserve_child_after_return(0, &parent, id(2), 1, 0),
                    Err(AdmissionError::Closed(Error::CpuUnavailable))
                );
                owner.finish(0, &parent, Disposition::Ready).unwrap();
            }
            assert_eq!(owner.dispatch_local(0), Err(Error::CpuUnavailable));
            owner.revoke_inactive(0).unwrap();
            assert!(owner.is_drained());
            assert!(test_interrupts_enabled());
        }
    }

    #[test]
    fn closing_before_or_after_a_local_return_never_erases_the_execution_charge() {
        for already_returned in [false, true] {
            let owner = RunnableOwner::<2, 1, 2>::new().unwrap();
            owner.register_balanced(id(1), 1).unwrap();
            owner.register_balanced(id(2), 1).unwrap();
            let grant = owner.dispatch_local(0).unwrap().unwrap();
            let generation = grant.generation();
            let close = || {
                assert!(test_interrupts_enabled());
                owner.close_admission();
                assert!(test_interrupts_enabled());
                assert_eq!(owner.revoke_inactive(0), Err(Error::ActiveGrant));
                assert!(!owner.is_drained());
            };
            if !already_returned {
                std::thread::scope(|scope| scope.spawn(close).join().unwrap());
            }
            let accepted = owner.accept_return(0, 0, grant).unwrap();
            if already_returned {
                std::thread::scope(|scope| scope.spawn(close).join().unwrap());
            }
            let masked = IrqLock::new(());
            let guard = masked.try_lock().unwrap();
            owner.close_admission();
            assert!(!test_interrupts_enabled());
            assert_eq!(owner.dispatch_local(0), Err(Error::CpuUnavailable));
            let (run, _) = owner.accept_reduction(0, 0, Some(0), accepted).unwrap();
            assert_eq!(run.generation(), generation);
            assert_eq!(run.thread(), id(1));
            assert_eq!(owner.revoke_inactive(0), Err(Error::ActiveGrant));
            owner.finish(0, &run, Disposition::Retired).unwrap();
            assert_eq!(owner.is_empty(0), Ok(false));
            owner.revoke_inactive(0).unwrap();
            assert!(owner.is_drained());
            assert!(!test_interrupts_enabled());
            drop(guard);
            assert!(test_interrupts_enabled());
        }
    }

    #[test]
    fn racing_admission_either_joins_shutdown_or_observes_the_closed_leaf() {
        let owner = RunnableOwner::<2, 1, 2>::new().unwrap();
        let start = Barrier::new(2);
        let admitted = std::thread::scope(|scope| {
            let contender = scope.spawn(|| {
                start.wait();
                let result = owner.register_balanced(id(1), 1);
                assert!(test_interrupts_enabled());
                result
            });
            start.wait();
            owner.close_admission();
            contender.join().unwrap()
        });
        match admitted {
            Ok(0) => assert!(!owner.is_drained()),
            Err(Error::CpuUnavailable) => assert!(owner.is_drained()),
            other => panic!("unexpected registration result {other:?}"),
        }
        assert_eq!(owner.dispatch_local(0), Err(Error::CpuUnavailable));
        owner.revoke_inactive(0).unwrap();
        assert!(owner.is_drained());
        assert!(test_interrupts_enabled());
    }

    #[test]
    fn shutdown_race_charges_every_prior_winner_and_never_issues_a_later_run() {
        for _ in 0..16 {
            let owner = RunnableOwner::<4, 2, 2>::new().unwrap();
            for cpu in 0..2 {
                owner
                    .register_balanced(id(cpu as u64 + 1), 1 << cpu)
                    .unwrap();
            }
            let start = Barrier::new(3);
            std::thread::scope(|scope| {
                let dispatch = |cpu| {
                    start.wait();
                    let observed = owner.dispatch_local(cpu);
                    assert!(test_interrupts_enabled());
                    observed.map(|next| {
                        next.map(|bound| {
                            assert_eq!(bound.thread(), id(cpu as u64 + 1));
                            owner.accept_return(cpu, cpu, bound).unwrap()
                        })
                    })
                };
                let local = scope.spawn(move || dispatch(0));
                let peer = scope.spawn(move || dispatch(1));
                start.wait();
                owner.close_admission();
                for (cpu, observed) in [(0, local.join().unwrap()), (1, peer.join().unwrap())] {
                    assert_eq!(owner.dispatch_local(cpu), Err(Error::CpuUnavailable));
                    match observed {
                        Ok(Some(accepted)) => {
                            assert_eq!(owner.revoke_inactive(0), Err(Error::ActiveGrant));
                            let (run, origin) =
                                owner.accept_reduction(cpu, 0, Some(0), accepted).unwrap();
                            assert_eq!(origin, cpu);
                            owner.finish(cpu, &run, Disposition::Retired).unwrap();
                        }
                        Err(Error::CpuUnavailable) => {
                            assert_eq!(owner.is_empty(cpu), Ok(false));
                        }
                        other => panic!("unexpected dispatch result {other:?}"),
                    }
                }
                assert!(test_interrupts_enabled());
            });
            assert_eq!(
                owner.register_balanced(id(3), 3),
                Err(Error::CpuUnavailable)
            );
        }
    }

    #[test]
    fn condition_completion_retains_the_suspended_queue_across_cancellation() {
        let owner = RunnableOwner::<3, 2, 1>::new().unwrap();
        assert_eq!(owner.register_balanced(id(1), 2), Ok(1));
        let receiver = owner.dispatch(1).unwrap().unwrap();
        let waiter = owner.park(1, &receiver).unwrap();
        assert_eq!(owner.register_balanced(id(2), 1), Ok(0));
        let claim = owner.reserve_condition(&waiter).unwrap();
        assert_eq!(owner.register_balanced(id(3), 2), Err(Error::QueueFull));
        owner.cancel_wake(claim).unwrap();
        let claim = owner.reserve_condition(&waiter).unwrap();
        assert!(owner.dispatch(1).unwrap().is_none());
        owner.commit_condition(claim).unwrap();
        assert_eq!(owner.reserve_condition(&waiter), Err(Error::StaleGrant));
        for (queue, expected) in [(0, id(2)), (1, id(1))] {
            let run = owner.dispatch(queue).unwrap().unwrap();
            assert_eq!(run.thread(), expected);
            owner.finish(queue, &run, Disposition::Retired).unwrap();
        }
        assert!(owner.is_drained());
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
                let claim = owner.reserve_condition(&grant).unwrap();
                assert!(test_interrupts_enabled());
                assert!(owner.owners.try_lock().is_some());
                owner.cancel_wake(claim).unwrap();
                let claim = owner.reserve_condition(&grant).unwrap();
                owner.commit_condition(claim).unwrap();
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
    fn remote_parent_reservation_charges_the_receiver_until_resolution() {
        for publish in [false, true] {
            let owner = RunnableOwner::<3, 2, 1>::new().unwrap();
            owner.register_balanced(id(1), 2).unwrap();
            let parent = owner.dispatch(1).unwrap().unwrap();
            owner
                .validate_child_after_return(parent.queue(), &parent, id(2), 1, 0)
                .unwrap();
            let grant = owner
                .reserve_child_after_return(parent.queue(), &parent, id(2), 1, 0)
                .unwrap();
            assert!(test_interrupts_enabled());
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    assert!(test_interrupts_enabled());
                    assert_eq!(owner.dispatch(0), Ok(None));
                    assert_eq!(owner.register_balanced(id(3), 1), Err(Error::QueueFull));
                    assert!(test_interrupts_enabled());
                });
            });
            if publish {
                owner
                    .commit_child_after_return(parent.queue(), &parent, grant)
                    .unwrap();
            } else {
                owner.cancel_child(parent.queue(), &parent, grant).unwrap();
                owner.finish(1, &parent, Disposition::Ready).unwrap();
                assert_eq!(owner.register_balanced(id(3), 1), Ok(0));
            }
            for (cpu, expected) in [(1, id(1)), (0, if publish { id(2) } else { id(3) })] {
                let run = owner.dispatch(cpu).unwrap().unwrap();
                assert_eq!(run.thread(), expected);
                owner.finish(cpu, &run, Disposition::Retired).unwrap();
            }
            assert!(test_interrupts_enabled());
            assert!(owner.is_drained());
        }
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
                        .validate_child_after_return(cpu, &parent, child, affinity, cpu)
                        .unwrap();
                    let grant = owner
                        .reserve_child_after_return(cpu, &parent, child, affinity, cpu)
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
    fn remote_ipc_owner_cannot_consume_an_unpublished_reply() {
        let owner = RunnableOwner::<3, 2, 1>::new().unwrap();
        owner.register_balanced(id(1), 2).unwrap();
        owner.register_balanced(id(2), 1).unwrap();
        let receiver = owner.dispatch(1).unwrap().unwrap();
        let wake = owner.park(1, &receiver).unwrap();
        let sender = owner.dispatch(0).unwrap().unwrap();
        let claim = owner
            .reserve_return_with_wake(0, &sender, Some(&wake))
            .unwrap();
        assert!(test_interrupts_enabled());
        std::thread::scope(|scope| {
            scope.spawn(|| {
                assert_eq!(owner.dispatch_bound(1, 1), Ok(None));
                assert_eq!(owner.wake(1, &wake), Err(Error::StaleGrant));
                assert_eq!(owner.register_balanced(id(3), 2), Err(Error::QueueFull));
                assert!(test_interrupts_enabled());
            });
        });
        owner.commit_return(0, claim, true).unwrap();
        std::thread::scope(|scope| {
            for (cpu, expected) in [(0, sender.thread()), (1, receiver.thread())] {
                let owner = &owner;
                scope.spawn(move || {
                    let bound = owner.dispatch_bound(cpu, cpu).unwrap().unwrap();
                    assert_eq!(bound.thread(), expected);
                    assert_eq!(bound.queue(), cpu);
                    let accepted = owner.accept_return(bound.queue(), cpu, bound).unwrap();
                    let (run, origin) = owner.accept_reduction(cpu, 0, Some(0), accepted).unwrap();
                    assert_eq!(origin, cpu);
                    owner.finish(cpu, &run, Disposition::Retired).unwrap();
                    assert!(test_interrupts_enabled());
                });
            }
        });
        assert!(owner.is_drained());
    }

    #[test]
    fn physical_routes_are_injective_and_do_not_grant_parked_execution() {
        type Table = RunnableOwner<2, 4, 2>;
        for (bsp, routes) in [
            (4, [None; 4]),
            (1, [None, Some(1), None, None]),
            (1, [None, Some(0), Some(0), None]),
            (1, [None, Some(usize::MAX), None, None]),
        ] {
            assert!(matches!(
                Table::from_routes(bsp, routes),
                Err(Error::InvalidCpu)
            ));
        }
        let owner = Table::from_routes(1, [None, Some(0), Some(2), None]).unwrap();
        owner.register_balanced(id(1), 1).unwrap();
        assert_eq!(owner.dispatch_bound(0, 0), Err(Error::NotOwner));
        assert_eq!(owner.dispatch_bound(1, 0), Err(Error::CpuUnavailable));
        assert_eq!(owner.dispatch_bound(2, 2), Err(Error::CpuUnavailable));
        assert_eq!(owner.dispatch_bound(3, 3), Err(Error::NotOwner));
        let grant = owner.dispatch_bound(0, 1).unwrap().unwrap();
        assert_eq!(grant.thread(), id(1));
        let accepted = owner.accept_return(0, 1, grant).unwrap();
        let (run, origin) = owner.accept_reduction(0, 1, Some(1), accepted).unwrap();
        assert_eq!(origin, 1);
        owner.finish(0, &run, Disposition::Retired).unwrap();
        assert!(owner.is_drained());
    }

    #[test]
    fn local_dispatch_never_borrows_another_slots_ready_task() {
        let owner = RunnableOwner::<2, 4, 1>::from_routes(2, [None, Some(0), None, None]).unwrap();
        assert_eq!(owner.register_balanced(id(1), 1), Ok(0));
        for absent in [1, 3, 4, 255, usize::MAX] {
            assert_eq!(owner.dispatch_local(absent), Err(Error::NotOwner));
        }
        assert_eq!(owner.dispatch_local(0), Err(Error::CpuUnavailable));
        let bound = owner.dispatch_local(2).unwrap().unwrap();
        assert_eq!((bound.queue(), bound.slot(), bound.thread()), (0, 2, id(1)));
        assert_eq!(owner.dispatch_local(2), Err(Error::ActiveGrant));
        let accepted = owner.accept_return(bound.queue(), 2, bound).unwrap();
        let (run, _) = owner.accept_reduction(0, 2, Some(2), accepted).unwrap();
        owner.finish(0, &run, Disposition::Retired).unwrap();
        assert_eq!(owner.dispatch_local(2), Ok(None));
        assert!(owner.is_drained());
    }

    #[test]
    fn nonzero_physical_slot_returns_through_its_exact_queue_only() {
        let owner = RunnableOwner::<2, 8, 2>::from_routes(7, [None; 8]).unwrap();
        assert_eq!(owner.register_balanced(id(1), 1), Ok(0));
        assert_eq!(owner.dispatch_bound(0, 0), Err(Error::NotOwner));
        assert_eq!(owner.dispatch_bound(1, 255), Err(Error::NotOwner));
        assert_eq!(owner.dispatch_bound(8, 7), Err(Error::InvalidCpu));
        let bound = owner.dispatch_bound(0, 7).unwrap().unwrap();
        assert_eq!(bound.queue(), 0);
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
    fn missing_or_changed_idle_observation_cannot_dequeue_even_on_a_valid_route() {
        let owner = RunnableOwner::<2, 4, 2>::from_routes(3, [None, Some(0), None, None]).unwrap();
        for raw in [1, 2] {
            owner.register_balanced(id(raw), 1).unwrap();
        }
        for observed in [None, Some(0), Some(usize::MAX)] {
            assert_eq!(
                owner.pull_local(0, 3, || {
                    assert!(test_interrupts_enabled());
                    assert!(owner.owners.try_lock().is_some());
                    observed
                }),
                Err(Error::NotOwner)
            );
            assert!(test_interrupts_enabled());
        }
        for expected in [1, 2] {
            let bound = owner.dispatch_local(3).unwrap().unwrap();
            assert_eq!(
                (bound.thread(), bound.generation()),
                (id(expected), expected + 2)
            );
            let returned = owner.accept_return(0, 3, bound).unwrap();
            let (run, origin) = owner.accept_reduction(0, 3, Some(3), returned).unwrap();
            assert_eq!(origin, 3);
            owner.finish(0, &run, Disposition::Retired).unwrap();
        }
        assert!(owner.is_drained());
    }

    #[test]
    fn close_between_idle_observation_and_local_dispatch_keeps_the_ready_work() {
        let owner = RunnableOwner::<1, 2, 1>::new().unwrap();
        owner.register_balanced(id(1), 2).unwrap();
        let result = owner.pull_local(1, 1, || {
            assert!(owner.owners.try_lock().is_some());
            owner.close_admission();
            Some(1)
        });
        assert_eq!(result, Err(Error::CpuUnavailable));
        assert_eq!(owner.is_empty(1), Ok(false));
        owner.revoke_inactive(1).unwrap();
        assert!(owner.is_drained());
        assert!(test_interrupts_enabled());
    }

    #[test]
    fn peer_pulls_its_own_generation_and_only_the_verified_return_crosses_the_scope() {
        let owner = RunnableOwner::<2, 2, 1>::new().unwrap();
        owner.register_balanced(id(1), 1).unwrap();
        owner.register_balanced(id(2), 2).unwrap();
        let local = owner.dispatch_local(0).unwrap().unwrap();
        let first = local.generation();
        let peer = std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    let bound = owner.dispatch_local(1).unwrap().unwrap();
                    assert_eq!((bound.queue(), bound.slot(), bound.thread()), (1, 1, id(2)));
                    assert!(test_interrupts_enabled());
                    owner.accept_return(bound.queue(), 1, bound).unwrap()
                })
                .join()
                .unwrap()
        });
        assert!(peer.generation() > first);
        let local = owner.accept_return(0, 0, local).unwrap();
        for (returned, slot) in [(peer, 1), (local, 0)] {
            let (run, origin) = owner
                .accept_reduction(returned.queue(), 0, Some(0), returned)
                .unwrap();
            assert_eq!((origin, run.queue()), (slot, slot));
            owner
                .finish(run.queue(), &run, Disposition::Retired)
                .unwrap();
        }
        assert!(owner.is_drained());
    }

    #[test]
    fn unrelated_queue_or_cpu_cannot_acknowledge_the_current_dispatch() {
        for (queue, slot) in [(1, 7), (0, 3)] {
            let owner = RunnableOwner::<2, 8, 2>::from_routes(7, [None; 8]).unwrap();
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
        let owner = RunnableOwner::<1, 6, 1>::from_routes(5, [None; 6]).unwrap();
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
    fn closed_reducer_charges_the_old_owner_without_publishing_peer_work() {
        for closed in [false, true] {
            let owner = RunnableOwner::<2, 2, 2>::new().unwrap();
            owner.transact(|table| table.register(id(1), 3, 0)).unwrap();
            owner.register_balanced(id(2), 1).unwrap();
            let grant = owner.dispatch_local(0).unwrap().unwrap();
            let origin = owner.accept_return(0, 0, grant).unwrap();
            let (run, _) = owner.accept_reduction(0, 0, Some(0), origin).unwrap();
            if closed {
                owner.close_admission();
            }
            assert_eq!(owner.requeue_after_slice(&run), Ok(usize::from(!closed)));
            assert_eq!(owner.requeue_after_slice(&run), Err(Error::StaleGrant));
            if closed {
                assert_eq!(owner.is_empty(1), Ok(true));
                assert_eq!(owner.verify_quiescent(0), Ok(()));
                owner.revoke_inactive(0).unwrap();
            } else {
                for (queue, expected) in [(1, 1), (0, 2)] {
                    let next = owner.dispatch_local(queue).unwrap().unwrap();
                    assert_eq!(next.thread(), id(expected));
                    let origin = owner.accept_return(queue, queue, next).unwrap();
                    let (returned, _) = owner.accept_reduction(queue, 0, Some(0), origin).unwrap();
                    owner
                        .finish(queue, &returned, Disposition::Retired)
                        .unwrap();
                }
            }
            assert!(owner.is_drained());
            assert!(test_interrupts_enabled());
        }
    }

    #[test]
    fn reducer_routes_park_resume_and_retirement_to_the_original_queue() {
        let owner = RunnableOwner::<2, 2, 1>::new().unwrap();
        owner.register_balanced(id(1), 1).unwrap();
        owner.register_balanced(id(2), 2).unwrap();
        for cycle in 0..3 {
            let bound = owner.dispatch_bound(1, 1).unwrap().unwrap();
            let accepted = owner.accept_return(1, 1, bound).unwrap();
            let (run, origin) = owner
                .accept_reduction(accepted.queue(), 0, Some(0), accepted)
                .unwrap();
            assert_eq!((origin, run.queue(), run.thread()), (1, 1, id(2)));
            match cycle {
                0 => {
                    let peer = owner.park(run.queue(), &run).unwrap();
                    let claim = owner.reserve_condition(&peer).unwrap();
                    owner.commit_condition(claim).unwrap();
                }
                1 => {
                    let claim = owner
                        .reserve_return_with_wake(run.queue(), &run, None)
                        .unwrap();
                    owner.commit_return(run.queue(), claim, false).unwrap();
                }
                _ => owner
                    .finish(run.queue(), &run, Disposition::Retired)
                    .unwrap(),
            }
        }
        let local = owner.dispatch(0).unwrap().unwrap();
        assert_eq!(local.thread(), id(1));
        owner
            .finish(local.queue(), &local, Disposition::Retired)
            .unwrap();
        assert!(owner.is_drained());
    }

    #[test]
    fn bootstrap_reduction_preserves_physical_origin_generation_and_masked_if() {
        let owner = RunnableOwner::<1, 4, 1>::from_routes(3, [None; 4]).unwrap();
        owner.register_balanced(id(1), 1).unwrap();
        let bound = owner.dispatch_bound(0, 3).unwrap().unwrap();
        let generation = bound.generation();
        let masked = IrqLock::new(());
        let guard = masked.try_lock().unwrap();
        assert!(!test_interrupts_enabled());
        let accepted = owner.accept_return(0, 3, bound).unwrap();
        assert_eq!(accepted.generation(), generation);
        assert!(!test_interrupts_enabled());
        let (run, origin) = owner.accept_reduction(0, 3, Some(3), accepted).unwrap();
        assert!(!test_interrupts_enabled());
        drop(guard);
        assert!(test_interrupts_enabled());
        assert_eq!(origin, 3);
        assert_eq!(run.thread(), id(1));
        assert_eq!(run.generation(), generation);
        owner.finish(0, &run, Disposition::Retired).unwrap();
        assert!(owner.is_drained());
    }

    #[test]
    fn missing_foreign_or_wrong_route_reducer_leaves_the_active_grant_intact() {
        for (queue, idle, bsp) in [
            (0, 3, None),
            (0, 0, Some(3)),
            (0, 0, Some(0)),
            (1, 3, Some(3)),
        ] {
            let owner =
                RunnableOwner::<1, 4, 1>::from_routes(3, [None, Some(0), None, None]).unwrap();
            owner.register_balanced(id(1), 1).unwrap();
            let bound = owner.dispatch_bound(0, 3).unwrap().unwrap();
            let accepted = owner.accept_return(0, 3, bound).unwrap();
            assert_eq!(
                owner.accept_reduction(queue, idle, bsp, accepted),
                Err(Error::NotOwner)
            );
            assert!(test_interrupts_enabled());
            assert_eq!(owner.dispatch(0), Err(Error::ActiveGrant));
            assert_eq!(owner.revoke_inactive(0), Err(Error::ActiveGrant));
        }
    }

    #[test]
    fn accepted_result_cannot_reduce_the_next_run_of_the_same_task() {
        let owner = RunnableOwner::<1, 4, 1>::from_routes(3, [None; 4]).unwrap();
        owner.register_balanced(id(1), 1).unwrap();
        let bound = owner.dispatch_bound(0, 3).unwrap().unwrap();
        let old = owner.accept_return(0, 3, bound).unwrap();
        // Only this module's tests can borrow the unconsumed grant directly.
        owner.finish(0, &old.run, Disposition::Ready).unwrap();
        let current = owner.dispatch_bound(0, 3).unwrap().unwrap();
        assert_ne!(old.generation(), current.generation());
        assert_eq!(
            owner.accept_reduction(0, 3, Some(3), old),
            Err(Error::StaleGrant)
        );
        assert!(test_interrupts_enabled());
        assert_eq!(owner.dispatch(0), Err(Error::ActiveGrant));
        let accepted = owner.accept_return(0, 3, current).unwrap();
        let (run, _) = owner.accept_reduction(0, 3, Some(3), accepted).unwrap();
        owner.finish(0, &run, Disposition::Retired).unwrap();
        assert!(owner.is_drained());
    }
}
