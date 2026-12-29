//! Exclude native ELF construction (including rollback) from an active
//! slice's use of the shared upper-half direct map. This is an admission
//! interlock, not a page-table lock or a remote TLB invalidation protocol.
//! Ordinary retirement still needs the single BSP's separate cleanup phase.

use core::{
    marker::PhantomData,
    sync::atomic::{AtomicUsize, Ordering},
};

const EDITING: usize = usize::MAX;

/// Zero means no participants. A reader is one executing physical owner;
/// the exclusive editor changes aliases only in the absence of such owners.
pub(super) struct DirectMap<const CPUS: usize>(AtomicUsize);

impl<const CPUS: usize> DirectMap<CPUS> {
    pub(super) const fn new() -> Self {
        assert!(CPUS != 0 && CPUS < EDITING);
        Self(AtomicUsize::new(0))
    }

    pub(super) fn try_slice(&self) -> Option<SlicePermit<'_>> {
        self.0
            .fetch_update(Ordering::Acquire, Ordering::Relaxed, |count| {
                (count < CPUS).then(|| count + 1)
            })
            .ok()?;
        Some(SlicePermit(&self.0, PhantomData))
    }

    pub(super) fn try_spawn(&self) -> Option<SpawnPermit<'_>> {
        self.0
            .compare_exchange(0, EDITING, Ordering::Acquire, Ordering::Relaxed)
            .ok()?;
        Some(SpawnPermit(&self.0, PhantomData))
    }
}

/// Keep only a local charge, with no IRQ or queue guard across user entry.
#[must_use]
pub(super) struct SlicePermit<'a>(&'a AtomicUsize, PhantomData<*const ()>);

impl Drop for SlicePermit<'_> {
    fn drop(&mut self) {
        // The final reader releases after restoring the inactive root.
        self.0.fetch_sub(1, Ordering::Release);
    }
}

#[must_use]
pub(super) struct SpawnPermit<'a>(&'a AtomicUsize, PhantomData<*const ()>);

impl Drop for SpawnPermit<'_> {
    fn drop(&mut self) {
        // No reader can join while EDITING. Publish even failed admission
        // only after all provisional aliases were restored.
        self.0.store(0, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_slice_must_return_before_a_new_edit() {
        let domain = DirectMap::<2>::new();
        let first = domain.try_slice().unwrap();
        let second = domain.try_slice().unwrap();
        assert!(domain.try_slice().is_none());
        assert!(domain.try_spawn().is_none());
        drop(first);
        assert!(domain.try_spawn().is_none());
        drop(second);
        let editor = domain.try_spawn().unwrap();
        assert!(domain.try_slice().is_none());
        assert!(domain.try_spawn().is_none());
        drop(editor);
        assert!(domain.try_slice().is_some());
    }

    #[test]
    fn late_failure_retains_exclusion_through_rollback() {
        let domain = DirectMap::<2>::new();
        struct Rollback<'a>(&'a DirectMap<2>);
        impl Drop for Rollback<'_> {
            fn drop(&mut self) {
                assert!(self.0.try_slice().is_none());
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
        let active = domain.try_slice().unwrap();
        assert!(load().is_none());
        drop(active);
        assert!(load().is_none());
        assert_eq!(allocations, 1);
        assert!(domain.try_slice().is_some());
    }

    #[test]
    fn a_peer_observes_both_ends_of_the_execution_loan() {
        let domain = DirectMap::<2>::new();
        let step = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let peer = scope.spawn(|| {
                let slice = domain.try_slice().unwrap();
                step.wait();
                step.wait();
                drop(slice);
                step.wait();
                step.wait();
                domain.try_slice().is_none()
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
        assert!(domain.try_slice().is_some());
    }
}
