//! Exclude native ELF construction, rollback and terminal reduction from an active
//! slice's use of the shared upper-half direct map. This is an admission
//! interlock, not a page-table lock or a remote TLB invalidation protocol.
//! Shutdown drain still needs the single BSP's separate cleanup phase.

use core::{
    marker::PhantomData,
    sync::atomic::{AtomicUsize, Ordering},
};

// The top bit closes admission. Every lower bit identifies exactly one
// physical reader, including while an editor holds an unfulfilled request.
const CLOSED: usize = 1 << (usize::BITS - 1);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Refusal {
    Closed,
    InvalidSlot,
    AlreadyCharged,
}

/// Logical queue zero can be bound to a nonzero physical bootstrap ordinal.
/// Never use its queue number, APIC ID or dense secondary rank as a bit.
pub(super) struct DirectMap<const CPUS: usize>(AtomicUsize);

impl<const CPUS: usize> DirectMap<CPUS> {
    pub(super) const fn new() -> Self {
        assert!(CPUS != 0 && CPUS < usize::BITS as usize);
        Self(AtomicUsize::new(0))
    }

    pub(super) fn try_slice(&self, physical: usize) -> Result<SlicePermit<'_>, Refusal> {
        if physical >= CPUS {
            return Err(Refusal::InvalidSlot);
        }
        let bit = 1usize << physical;
        self.0
            .fetch_update(Ordering::Acquire, Ordering::Relaxed, |mask| {
                (mask & (bit | CLOSED) == 0).then_some(mask | bit)
            })
            .map_err(|mask| {
                if mask & bit != 0 {
                    Refusal::AlreadyCharged
                } else {
                    Refusal::Closed
                }
            })?;
        Ok(SlicePermit(Some(ActiveSlice {
            state: &self.0,
            physical,
            _local: PhantomData,
        })))
    }

    /// Install the only pending writer. A slice admitted before this RMW
    /// remains charged. A racing reader must retry against the closed bit.
    pub(super) fn try_close(&self) -> Option<PendingEdit<'_>> {
        let prior = self.0.fetch_or(CLOSED, Ordering::Acquire);
        (prior & CLOSED == 0).then(|| PendingEdit(&self.0, PhantomData))
    }

    /// Spawn has no parked edit state. Try once and cancel on contention
    /// before the caller reports EAGAIN to the parent.
    pub(super) fn try_spawn(&self) -> Option<EditPermit<'_>> {
        self.try_close()?.try_upgrade().ok()
    }

    /// The sole BSP reducer has already withdrawn its own slice. Keep its
    /// terminal result on the caller's stack, before borrowing the live table
    /// or invoking a service. No queue lock may cross the timer wait. A peer
    /// must be able to release its slice without waiting for this reducer.
    pub(super) fn terminal_edit(&self, mut idle: impl FnMut()) -> EditPermit<'_> {
        let mut pending = loop {
            if let Some(request) = self.try_close() {
                break request;
            }
            idle();
        };
        loop {
            match pending.try_upgrade() {
                Ok(permit) => return permit,
                Err(request) => pending = request,
            }
            idle();
        }
    }
}

/// Before a grant is issued, a failed dequeue may safely roll back this
/// reservation. Once bound to a Run, only verified withdrawal can release it.
#[must_use]
pub(super) struct SlicePermit<'a>(Option<ActiveSlice<'a>>);

impl<'a> SlicePermit<'a> {
    pub(super) fn bind(mut self, physical: usize) -> Option<ActiveSlice<'a>> {
        let active = self.0.take()?;
        // A foreign issued grant is an invariant failure. Keep the original
        // bit charged even if the caller unwinds without publishing a result.
        (physical == active.physical).then_some(active)
    }
}

impl Drop for SlicePermit<'_> {
    fn drop(&mut self) {
        if let Some(unissued) = self.0.take() {
            unissued.release();
        }
    }
}

/// No Drop fallback: losing the exact CPU's return proof must exclude edits
/// and shutdown, never accidentally subtract a reader from another CPU.
#[must_use]
pub(super) struct ActiveSlice<'a> {
    state: &'a AtomicUsize,
    physical: usize,
    _local: PhantomData<*const ()>,
}

impl ActiveSlice<'_> {
    /// Hardware has already identified the masked CPU. Keep the bit across
    /// exact registry withdrawal, including its inactive CR3 observation.
    pub(super) fn withdraw<T, E>(
        self,
        physical: usize,
        operation: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        assert_eq!(
            self.physical, physical,
            "direct map return on a foreign CPU"
        );
        let receipt = operation()?;
        self.release();
        Ok(receipt)
    }

    fn release(self) {
        let bit = 1usize << self.physical;
        let previous = self.state.fetch_and(!bit, Ordering::Release);
        assert_ne!(previous & bit, 0, "missing physical direct map owner");
    }
}

/// This local request can prevent another admission but cannot edit.
#[must_use]
pub(super) struct PendingEdit<'a>(&'a AtomicUsize, PhantomData<*const ()>);

impl<'a> PendingEdit<'a> {
    /// One observation, no waiting. Only this token can reopen the gate,
    /// so once the last reader releases, the empty bitmap is stable. Acquire
    /// observes the chain of reader release operations before any edit.
    pub(super) fn try_upgrade(self) -> Result<EditPermit<'a>, Self> {
        if self.0.load(Ordering::Acquire) != CLOSED {
            return Err(self);
        }
        Ok(EditPermit { _closed: self })
    }
}

impl Drop for PendingEdit<'_> {
    fn drop(&mut self) {
        // Cancellation may race a physical return. Never overwrite its
        // bit. A completed editor publishes its changes the same way.
        self.0.fetch_and(!CLOSED, Ordering::Release);
    }
}

/// The unique closed request is moved, never released and reacquired.
#[must_use]
pub(super) struct EditPermit<'a> {
    _closed: PendingEdit<'a>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_physical_caller_cannot_be_charged_twice_even_with_spare_capacity() {
        let domain = DirectMap::<8>::new();
        let issued = std::sync::Barrier::new(2);
        let attempt = || {
            let grant = domain.try_slice(6);
            // Neither caller may relinquish a successful reservation until
            // both have tried the very same nonzero physical bit.
            issued.wait();
            match grant {
                Ok(permit) => {
                    let active = permit.bind(6).unwrap();
                    active.withdraw(6, || Ok::<_, ()>(())).unwrap();
                    1
                }
                Err(Refusal::AlreadyCharged) => 0,
                Err(other) => panic!("unexpected slot refusal: {other:?}"),
            }
        };
        std::thread::scope(|scope| {
            let peer = scope.spawn(attempt);
            let local = attempt();
            assert_eq!(local + peer.join().unwrap(), 1);
        });
        assert!(domain.try_spawn().is_some());
    }

    #[test]
    fn highest_physical_reader_is_below_the_gate_and_invalid_shifts_are_refused() {
        const N: usize = usize::BITS as usize - 1;
        let domain = DirectMap::<N>::new();
        for invalid in [N, N + 1, usize::MAX] {
            assert_eq!(domain.try_slice(invalid).err(), Some(Refusal::InvalidSlot));
        }
        let bootstrap = domain.try_slice(N - 1).unwrap();
        assert_eq!(domain.try_slice(N - 1).err(), Some(Refusal::AlreadyCharged));
        let secondary = domain.try_slice(0).unwrap();
        assert_eq!(domain.0.load(Ordering::Relaxed), (CLOSED >> 1) | 1);
        drop(bootstrap);
        assert_eq!(domain.0.load(Ordering::Relaxed), 1);
        drop(secondary);
        assert!(domain.try_spawn().is_some());
    }

    #[test]
    fn unissued_rollback_and_verified_returns_clear_only_their_physical_bits() {
        let domain = DirectMap::<8>::new();
        let bsp = domain.try_slice(6).unwrap().bind(6).unwrap();
        let peer = domain.try_slice(3).unwrap().bind(3).unwrap();
        let unissued = domain.try_slice(0).unwrap();
        let pending = domain.try_close().unwrap();
        assert_eq!(domain.try_slice(7).err(), Some(Refusal::Closed));
        drop(unissued);
        let receipt = bsp.withdraw(6, || {
            assert_eq!(
                domain.0.load(Ordering::Acquire),
                CLOSED | (1 << 6) | (1 << 3)
            );
            Ok::<_, ()>(71)
        });
        assert_eq!(receipt, Ok(71));
        assert_eq!(domain.0.load(Ordering::Acquire), CLOSED | (1 << 3));
        let Err(pending) = pending.try_upgrade() else {
            panic!("peer still executing")
        };
        assert_eq!(peer.withdraw(3, || Ok::<_, ()>(73)), Ok(73));
        let Ok(edit) = pending.try_upgrade() else {
            panic!("both physical readers withdrew")
        };
        drop(edit);
        assert!(domain.try_spawn().is_some());
    }

    #[test]
    fn a_misrouted_grant_or_a_failed_withdrawal_keeps_the_exact_charge() {
        for mismatched_grant in [true, false] {
            let domain = DirectMap::<3>::new();
            let sibling = domain.try_slice(0).unwrap().bind(0).unwrap();
            let selected = domain.try_slice(2).unwrap();
            if mismatched_grant {
                assert!(selected.bind(1).is_none());
            } else {
                let active = selected.bind(2).unwrap();
                let failure = active.withdraw(2, || {
                    assert!(domain.try_spawn().is_none());
                    Err::<(), _>("root still charged")
                });
                assert_eq!(failure, Err("root still charged"));
            }
            sibling.withdraw(0, || Ok::<_, ()>(())).unwrap();
            assert_eq!(domain.0.load(Ordering::Acquire), 1 << 2);
            assert_eq!(domain.try_slice(2).err(), Some(Refusal::AlreadyCharged));
            assert!(domain.try_spawn().is_none());
            let pending = domain.try_close().unwrap();
            assert!(pending.try_upgrade().is_err());
            assert!(domain.try_slice(0).is_ok());
        }
    }

    #[test]
    fn foreign_observation_cannot_run_withdrawal_or_release_either_bit() {
        let domain = DirectMap::<2>::new();
        let local = domain.try_slice(1).unwrap().bind(1).unwrap();
        let foreign = domain.try_slice(0).unwrap().bind(0).unwrap();
        let entered = core::cell::Cell::new(false);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            local.withdraw(0, || {
                entered.set(true);
                Ok::<(), ()>(())
            })
        }));
        assert!(result.is_err());
        assert!(!entered.get());
        assert_eq!(domain.0.load(Ordering::Acquire), 3);
        foreign.withdraw(0, || Ok::<_, ()>(())).unwrap();
        assert!(domain.try_spawn().is_none());
        assert_eq!(domain.0.load(Ordering::Acquire), 2);
    }

    #[test]
    fn terminal_editor_closes_admission_until_both_readers_return() {
        let domain = DirectMap::<3>::new();
        let mut readers = [0, 2]
            .map(|slot| (slot, domain.try_slice(slot).unwrap().bind(slot).unwrap()))
            .into_iter();
        let permit = domain.terminal_edit(|| {
            assert_eq!(domain.try_slice(1).err(), Some(Refusal::Closed));
            assert!(domain.try_spawn().is_none());
            let (slot, active) = readers.next().expect("idle only while a reader remains");
            active
                .withdraw(slot, || {
                    assert!(domain.try_spawn().is_none());
                    Ok::<_, ()>(())
                })
                .unwrap();
        });
        assert_eq!(readers.len(), 0);
        assert!(domain.try_slice(0).is_err());
        drop(permit);
        assert!(domain.try_slice(0).is_ok());
    }

    #[test]
    fn terminal_editor_waits_for_an_existing_edit_and_releases_on_error() {
        let domain = DirectMap::<1>::new();
        let mut writer = domain.try_spawn();
        let mut retire = || {
            let _edit = domain.terminal_edit(|| drop(writer.take().expect("one wait")));
            assert!(domain.try_slice(0).is_err());
            Err::<(), _>("service failure")
        };
        assert_eq!(retire(), Err("service failure"));
        assert!(writer.is_none());
        let permit = domain.terminal_edit(|| panic!("uncontended edit must not sleep"));
        drop(permit);
        assert!(domain.try_slice(0).is_ok());
    }

    #[test]
    fn only_the_pending_editor_can_upgrade_after_the_last_return() {
        let domain = DirectMap::<3>::new();
        let first = domain.try_slice(0).unwrap();
        let second = domain.try_slice(1).unwrap();
        let pending = domain.try_close().unwrap();
        assert!(domain.try_close().is_none());
        assert!(domain.try_slice(0).is_err());
        let Err(pending) = pending.try_upgrade() else {
            panic!("an edit overlapped two live slices");
        };
        drop(first);
        assert!(domain.try_spawn().is_none());
        let Err(pending) = pending.try_upgrade() else {
            panic!("an edit overlapped the last live slice");
        };
        drop(second);
        assert!(domain.try_slice(0).is_err());
        assert!(domain.try_close().is_none());
        let Ok(editor) = pending.try_upgrade() else {
            panic!("the inactive map retained a slice");
        };
        assert!(domain.try_close().is_none());
        assert!(domain.try_slice(0).is_err());
        drop(editor);
        assert!(domain.try_slice(0).is_ok());
    }

    #[test]
    fn cancelling_a_request_preserves_the_live_mask_across_a_peer_return() {
        let domain = DirectMap::<2>::new();
        let retained = domain.try_slice(0).unwrap();
        let step = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let peer = scope.spawn(|| {
                let active = domain.try_slice(1).unwrap();
                step.wait();
                step.wait();
                drop(active);
            });
            step.wait();
            let pending = domain.try_close().unwrap();
            step.wait();
            drop(pending);
            peer.join().unwrap();
        });
        let replacement = domain.try_slice(1).unwrap();
        assert_eq!(domain.try_slice(0).err(), Some(Refusal::AlreadyCharged));
        assert!(domain.try_spawn().is_none());
        drop(replacement);
        assert!(domain.try_spawn().is_none());
        drop(retained);
        assert!(domain.try_spawn().is_some());
    }

    #[test]
    fn every_slice_must_return_before_a_new_edit() {
        let domain = DirectMap::<2>::new();
        let first = domain.try_slice(0).unwrap();
        let second = domain.try_slice(1).unwrap();
        assert_eq!(domain.try_slice(0).err(), Some(Refusal::AlreadyCharged));
        assert!(domain.try_spawn().is_none());
        drop(first);
        assert!(domain.try_spawn().is_none());
        drop(second);
        let editor = domain.try_spawn().unwrap();
        assert!(domain.try_slice(0).is_err());
        assert!(domain.try_spawn().is_none());
        drop(editor);
        assert!(domain.try_slice(0).is_ok());
    }

    #[test]
    fn late_failure_retains_exclusion_through_rollback() {
        let domain = DirectMap::<2>::new();
        struct Rollback<'a>(&'a DirectMap<2>);
        impl Drop for Rollback<'_> {
            fn drop(&mut self) {
                assert!(self.0.try_slice(0).is_err());
                assert!(self.0.try_spawn().is_none());
            }
        }

        // An admission refusal performs no allocation. A later loader
        // failure drops the pending resources before the edit permit.
        let mut allocations = 0;
        let mut load = || {
            let _change = domain.try_spawn()?;
            allocations += 1;
            let _pending = Rollback(&domain);
            None::<()>
        };
        let active = domain.try_slice(0).unwrap();
        assert!(load().is_none());
        drop(active);
        assert!(load().is_none());
        assert_eq!(allocations, 1);
        assert!(domain.try_slice(0).is_ok());
    }

    #[test]
    fn a_peer_observes_both_ends_of_the_execution_loan() {
        let domain = DirectMap::<2>::new();
        let step = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let peer = scope.spawn(|| {
                let slice = domain.try_slice(1).unwrap().bind(1).unwrap();
                step.wait();
                step.wait();
                slice.withdraw(1, || Ok::<_, ()>(())).unwrap();
                step.wait();
                step.wait();
                domain.try_slice(1).err() == Some(Refusal::Closed)
            });
            step.wait();
            let change = domain.try_spawn();
            step.wait();
            step.wait();
            let exclusive = domain.try_spawn();
            step.wait();
            let slice_refused = peer.join().unwrap();
            assert!(change.is_none());
            assert!(exclusive.is_some());
            assert!(slice_refused);
            drop(exclusive);
        });
        assert!(domain.try_slice(0).is_ok());
    }
}
