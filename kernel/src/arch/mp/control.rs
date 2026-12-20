//! Bounded CPU control handoff. This queue owns supervisor registration jobs.
//!
//! One BSP publishes to each CPU-local queue. The hardware-registered AP
//! claims and retires only its exact owner and generation. No user task or
//! address-space ownership is transferred by this queue.

use core::sync::atomic::{AtomicU64, Ordering};

const READY: u64 = 1;
const RUNNING: u64 = 2;
const RETIRED: u64 = 3;
#[cfg(any(not(feature = "vm-test"), test))]
const CANCELLED: u64 = 4;
const MAX_GENERATION: u64 = u64::MAX >> 16;

pub(super) struct Queue(AtomicU64);

impl Queue {
    pub(super) const fn new() -> Self {
        Self(AtomicU64::new(0))
    }

    fn state(owner: usize, generation: u64, phase: u64) -> Option<u64> {
        if owner >= u8::MAX as usize || !(1..=MAX_GENERATION).contains(&generation) {
            return None;
        }
        Some((generation << 16) | ((owner as u64) << 8) | phase)
    }

    pub(super) fn publish(&self, owner: usize, generation: u64) -> bool {
        let Some(next) = Self::state(owner, generation, READY) else {
            return false;
        };
        let previous = if generation == 1 {
            0
        } else {
            Self::state(owner, generation - 1, RETIRED).expect("valid preceding generation")
        };
        self.0
            .compare_exchange(previous, next, Ordering::Release, Ordering::Relaxed)
            .is_ok()
    }

    pub(super) fn claim(&self, owner: usize, generation: u64) -> bool {
        let Some(ready) = Self::state(owner, generation, READY) else {
            return false;
        };
        self.0
            .compare_exchange(
                ready,
                ready + RUNNING - READY,
                Ordering::AcqRel,
                Ordering::Relaxed,
            )
            .is_ok()
    }

    pub(super) fn retire(&self, owner: usize, generation: u64) -> bool {
        let Some(running) = Self::state(owner, generation, RUNNING) else {
            return false;
        };
        self.0
            .compare_exchange(
                running,
                running + RETIRED - RUNNING,
                Ordering::Release,
                Ordering::Relaxed,
            )
            .is_ok()
    }

    /// Cancel only an unclaimed grant. Cancellation is terminal for this
    /// boot queue and cannot be mistaken for executed retirement.
    #[cfg(any(not(feature = "vm-test"), test))]
    pub(super) fn cancel_unclaimed(&self, owner: usize, generation: u64) -> bool {
        let Some(ready) = Self::state(owner, generation, READY) else {
            return false;
        };
        self.0
            .compare_exchange(
                ready,
                ready + CANCELLED - READY,
                Ordering::AcqRel,
                Ordering::Relaxed,
            )
            .is_ok()
    }

    pub(super) fn running(&self, owner: usize, generation: u64) -> bool {
        Self::state(owner, generation, RUNNING)
            .is_some_and(|expected| self.0.load(Ordering::Acquire) == expected)
    }

    pub(super) fn retired(&self, owner: usize, generation: u64) -> bool {
        Self::state(owner, generation, RETIRED)
            .is_some_and(|expected| self.0.load(Ordering::Acquire) == expected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exactly_one_owner_claims_and_retires_in_order() {
        let q = Queue::new();
        assert!(!q.publish(2, 0));
        assert!(!q.publish(2, 2));
        assert!(!q.claim(2, 1));
        assert!(q.publish(2, 1));
        assert!(!q.publish(2, 1));
        assert!(!q.publish(2, 2));
        assert!(!q.claim(3, 1));
        assert!(!q.retire(2, 1));
        let (left, right) = std::thread::scope(|scope| {
            let left = scope.spawn(|| q.claim(2, 1));
            let right = scope.spawn(|| q.claim(2, 1));
            (left.join().unwrap(), right.join().unwrap())
        });
        assert_ne!(left, right);
        assert!(q.running(2, 1));
        assert!(!q.running(3, 1));
        assert!(!q.running(2, 2));
        assert!(!q.claim(2, 1));
        assert!(!q.retire(3, 1));
        assert!(q.retire(2, 1));
        assert!(q.retired(2, 1));
        assert!(!q.running(2, 1));
        assert!(!q.retire(2, 1));
        assert!(!q.publish(3, 2));
        assert!(q.publish(2, 2));
        assert!(!q.retired(2, 1));
        assert!(!q.claim(2, 1));
        assert!(!q.retire(2, 1));
        assert!(q.claim(2, 2));
        assert!(q.retire(2, 2));
        assert!(q.retired(2, 2));
    }

    #[test]
    fn cancellation_cannot_retire_or_reanimate_an_unclaimed_generation() {
        let q = Queue::new();
        assert!(q.publish(1, 1));
        assert!(!q.cancel_unclaimed(2, 1));
        assert!(!q.cancel_unclaimed(1, 2));
        assert!(q.claim(1, 1));
        assert!(!q.cancel_unclaimed(1, 1));
        assert!(q.retire(1, 1));
        assert!(q.publish(1, 2));
        assert!(q.cancel_unclaimed(1, 2));
        assert!(!q.claim(1, 2));
        assert!(!q.running(1, 2));
        assert!(!q.retired(1, 2));
        assert!(!q.retire(1, 2));
        assert!(!q.cancel_unclaimed(1, 2));
        assert!(!q.publish(1, 3));
    }

    #[test]
    fn invalid_owner_and_exhausted_generation_never_alias() {
        let q = Queue(AtomicU64::new(
            Queue::state(7, MAX_GENERATION, RETIRED).unwrap(),
        ));
        assert!(q.retired(7, MAX_GENERATION));
        assert!(!q.publish(7, MAX_GENERATION + 1));
        assert!(!q.publish(7, 1));
        assert!(!q.publish(7 + 256, MAX_GENERATION));
        assert!(!q.claim(7 + 256, MAX_GENERATION));
        assert!(q.retired(7, MAX_GENERATION));
    }
}
