//! Exclude native ELF construction, rollback and terminal reduction from an active
//! slice's use of the shared upper-half direct map. This is an admission
//! interlock, not a page-table lock or a remote TLB invalidation protocol.
//! Shutdown drain still needs the single BSP's separate cleanup phase.

use core::{
    marker::PhantomData,
    sync::atomic::{AtomicUsize, Ordering},
};

// The top bit closes admission. Lower bits always count the actual loans,
// including while an editor holds an unfulfilled request.
const CLOSED: usize = 1 << (usize::BITS - 1);

/// The reader limit cannot consume the gate bit. Closing and acquiring a
/// slice use the same atomic order, including before a Run is issued.
pub(super) struct DirectMap<const CPUS: usize>(AtomicUsize);

impl<const CPUS: usize> DirectMap<CPUS> {
    pub(super) const fn new() -> Self {
        assert!(CPUS != 0 && CPUS < CLOSED);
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

/// Keep only a local charge, with no IRQ or queue guard across user entry.
#[must_use]
pub(super) struct SlicePermit<'a>(&'a AtomicUsize, PhantomData<*const ()>);

impl Drop for SlicePermit<'_> {
    fn drop(&mut self) {
        // The final reader releases after restoring the inactive root.
        self.0.fetch_sub(1, Ordering::Release);
    }
}

/// This local request can prevent another admission but cannot edit.
#[must_use]
pub(super) struct PendingEdit<'a>(&'a AtomicUsize, PhantomData<*const ()>);

impl<'a> PendingEdit<'a> {
    /// One observation, no waiting. Only this token can reopen the gate,
    /// so once the last reader releases, the zero count is stable. Acquire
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
        // count. A completed editor publishes its changes the same way.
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
    fn terminal_editor_closes_admission_until_both_readers_return() {
        let domain = DirectMap::<3>::new();
        let mut readers = [domain.try_slice().unwrap(), domain.try_slice().unwrap()].into_iter();
        let permit = domain.terminal_edit(|| {
            assert!(domain.try_slice().is_none());
            assert!(domain.try_spawn().is_none());
            drop(readers.next().expect("idle only while a reader remains"));
        });
        assert_eq!(readers.len(), 0);
        assert!(domain.try_slice().is_none());
        drop(permit);
        assert!(domain.try_slice().is_some());
    }

    #[test]
    fn terminal_editor_waits_for_an_existing_edit_and_releases_on_error() {
        let domain = DirectMap::<1>::new();
        let mut writer = domain.try_spawn();
        let mut retire = || {
            let _edit = domain.terminal_edit(|| drop(writer.take().expect("one wait")));
            assert!(domain.try_slice().is_none());
            Err::<(), _>("service failure")
        };
        assert_eq!(retire(), Err("service failure"));
        assert!(writer.is_none());
        let permit = domain.terminal_edit(|| panic!("uncontended edit must not sleep"));
        drop(permit);
        assert!(domain.try_slice().is_some());
    }

    #[test]
    fn only_the_pending_editor_can_upgrade_after_the_last_return() {
        let domain = DirectMap::<3>::new();
        let first = domain.try_slice().unwrap();
        let second = domain.try_slice().unwrap();
        let pending = domain.try_close().unwrap();
        assert!(domain.try_close().is_none());
        assert!(domain.try_slice().is_none());
        let Err(pending) = pending.try_upgrade() else {
            panic!("an edit overlapped two live slices");
        };
        drop(first);
        assert!(domain.try_spawn().is_none());
        let Err(pending) = pending.try_upgrade() else {
            panic!("an edit overlapped the last live slice");
        };
        drop(second);
        assert!(domain.try_slice().is_none());
        assert!(domain.try_close().is_none());
        let Ok(editor) = pending.try_upgrade() else {
            panic!("the inactive map retained a slice");
        };
        assert!(domain.try_close().is_none());
        assert!(domain.try_slice().is_none());
        drop(editor);
        assert!(domain.try_slice().is_some());
    }

    #[test]
    fn cancelling_a_request_preserves_the_live_count_across_a_peer_return() {
        let domain = DirectMap::<2>::new();
        let retained = domain.try_slice().unwrap();
        let step = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let peer = scope.spawn(|| {
                let active = domain.try_slice().unwrap();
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
        let replacement = domain.try_slice().unwrap();
        assert!(domain.try_slice().is_none());
        assert!(domain.try_spawn().is_none());
        drop(replacement);
        assert!(domain.try_spawn().is_none());
        drop(retained);
        assert!(domain.try_spawn().is_some());
    }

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
