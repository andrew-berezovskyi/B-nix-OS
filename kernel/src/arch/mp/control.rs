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
        self.issue(owner, generation, READY)
    }

    fn issue(&self, owner: usize, generation: u64, phase: u64) -> bool {
        let Some(next) = Self::state(owner, generation, phase) else {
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
        self.change(owner, generation, READY, CANCELLED)
            || self.change(owner, generation, Self::PAIR_READY, CANCELLED)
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

/// An offered pair carries both the BSP's primary grant and one conditional
/// successor. Plain retirement can neither produce nor acknowledge a pair.
/// Distinct phases occupy the existing low byte, without a second mailbox.
#[cfg(any(not(feature = "vm-test"), test))]
impl Queue {
    const PAIR_READY: u64 = 5;
    const PAIR_RUNNING: u64 = 6;
    const REFUSED: u64 = 7;
    const PARK_READY: u64 = 8;
    const PARK_RUNNING: u64 = 9;
    const PARK_ACK: u64 = 10;

    fn change(&self, owner: usize, generation: u64, from: u64, to: u64) -> bool {
        let Some(current) = Self::state(owner, generation, from) else {
            return false;
        };
        self.0
            .compare_exchange(
                current,
                current - from + to,
                Ordering::AcqRel,
                Ordering::Relaxed,
            )
            .is_ok()
    }

    fn matches(&self, owner: usize, generation: u64, phase: u64) -> bool {
        Self::state(owner, generation, phase)
            .is_some_and(|state| self.0.load(Ordering::Acquire) == state)
    }

    /// Pre-authorize both generations before the BSP releases any AP.
    /// The successor need not wait behind other CPUs' acknowledgement loops.
    pub(super) fn offer_pair(&self, owner: usize, generation: u64) -> bool {
        generation < MAX_GENERATION && self.issue(owner, generation, Self::PAIR_READY)
    }

    pub(super) fn claim_pair(&self, owner: usize, generation: u64) -> bool {
        self.change(owner, generation, Self::PAIR_READY, Self::PAIR_RUNNING)
    }

    pub(super) fn pair_running(&self, owner: usize, generation: u64) -> bool {
        self.matches(owner, generation, Self::PAIR_RUNNING)
    }

    /// An unsuccessful prerequisite is terminal. A successful AP consumes
    /// the first grant and exposes only its pre-authorized immediate successor.
    pub(super) fn resolve_pair(&self, owner: usize, generation: u64, delivered: bool) -> bool {
        if !delivered {
            return self.change(owner, generation, Self::PAIR_RUNNING, Self::REFUSED);
        }
        let Some(active) = Self::state(owner, generation, Self::PAIR_RUNNING) else {
            return false;
        };
        let Some(next) = Self::state(owner, generation + 1, Self::PARK_READY) else {
            return false;
        };
        self.0
            .compare_exchange(active, next, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
    }

    pub(super) fn refused(&self, owner: usize, generation: u64) -> bool {
        self.matches(owner, generation, Self::REFUSED)
    }

    pub(super) fn claim_parked(&self, owner: usize, generation: u64) -> bool {
        self.change(owner, generation, Self::PARK_READY, Self::PARK_RUNNING)
    }

    pub(super) fn parked_running(&self, owner: usize, generation: u64) -> bool {
        self.matches(owner, generation, Self::PARK_RUNNING)
    }

    pub(super) fn acknowledge_parked(&self, owner: usize, generation: u64) -> bool {
        self.change(owner, generation, Self::PARK_RUNNING, Self::PARK_ACK)
    }

    pub(super) fn acknowledged(&self, owner: usize, generation: u64) -> bool {
        self.matches(owner, generation, Self::PARK_ACK)
    }

    // A post-park wake has one target, one sender and one command. These
    // phases cannot be acquired by ordinary queue publication or retirement.
    const WAKE_READY: u64 = 11;
    const WAKE_CLAIMED: u64 = 12;
    const WAKE_LISTENING: u64 = 13;
    const WAKE_ISSUED: u64 = 14;
    const WAKE_DONE: u64 = 15;
    const WAKE_SKIPPED: u64 = 16;
    const WAKE_SENDING: u64 = 17;

    fn after_ack(&self, owner: usize, generation: u64, phase: u64) -> bool {
        let Some(previous) = generation
            .checked_sub(1)
            .and_then(|prior| Self::state(owner, prior, Self::PARK_ACK))
        else {
            return false;
        };
        let Some(next) = Self::state(owner, generation, phase) else {
            return false;
        };
        self.0
            .compare_exchange(previous, next, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok()
    }

    pub(super) fn offer_wake(&self, owner: usize, generation: u64) -> bool {
        self.after_ack(owner, generation, Self::WAKE_READY)
    }

    pub(super) fn skip_wake(&self, owner: usize, generation: u64) -> bool {
        self.after_ack(owner, generation, Self::WAKE_SKIPPED)
    }

    pub(super) fn skipped_wake(&self, owner: usize, generation: u64) -> bool {
        self.matches(owner, generation, Self::WAKE_SKIPPED)
    }

    pub(super) fn claim_wake(&self, owner: usize, generation: u64) -> bool {
        self.change(owner, generation, Self::WAKE_READY, Self::WAKE_CLAIMED)
    }

    pub(super) fn listen(&self, owner: usize, generation: u64) -> bool {
        self.change(owner, generation, Self::WAKE_CLAIMED, Self::WAKE_LISTENING)
    }

    pub(super) fn listening(&self, owner: usize, generation: u64) -> bool {
        self.matches(owner, generation, Self::WAKE_LISTENING)
    }

    pub(super) fn begin_send(&self, owner: usize, generation: u64) -> bool {
        self.change(owner, generation, Self::WAKE_LISTENING, Self::WAKE_SENDING)
    }

    pub(super) fn issued(&self, owner: usize, generation: u64) -> bool {
        self.change(owner, generation, Self::WAKE_SENDING, Self::WAKE_ISSUED)
    }

    pub(super) fn sent(&self, owner: usize, generation: u64) -> bool {
        self.matches(owner, generation, Self::WAKE_ISSUED)
    }

    pub(super) fn wake_owner(&self, owner: usize, generation: u64) -> bool {
        self.matches(owner, generation, Self::WAKE_CLAIMED)
            || self.listening(owner, generation)
            || self.matches(owner, generation, Self::WAKE_SENDING)
            || self.sent(owner, generation)
    }

    pub(super) fn finish_wake(&self, owner: usize, generation: u64) -> bool {
        self.change(owner, generation, Self::WAKE_ISSUED, Self::WAKE_DONE)
    }

    pub(super) fn wake_done(&self, owner: usize, generation: u64) -> bool {
        self.matches(owner, generation, Self::WAKE_DONE)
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

    #[test]
    fn only_the_paired_owner_can_report_one_successor_ack() {
        let q = Queue::new();
        assert!(q.offer_pair(2, 1));
        assert!(!q.claim(2, 1));
        assert!(!q.claim_pair(1, 1));
        assert!(!q.resolve_pair(2, 1, true));
        assert!(q.claim_pair(2, 1));
        assert!(q.pair_running(2, 1));
        assert!(!q.cancel_unclaimed(2, 1));
        assert!(!q.retire(2, 1));
        assert!(!q.resolve_pair(1, 1, true));
        assert!(!q.resolve_pair(2, 2, true));
        assert!(q.resolve_pair(2, 1, true));
        assert!(!q.resolve_pair(2, 1, true));
        assert!(!q.claim(2, 2));
        assert!(!q.claim_parked(1, 2));
        assert!(!q.claim_parked(2, 1));
        assert!(!q.acknowledge_parked(2, 2));
        assert!(!q.parked_running(2, 2));
        assert!(q.claim_parked(2, 2));
        assert!(q.parked_running(2, 2));
        assert!(!q.parked_running(1, 2));
        assert!(!q.parked_running(2, 1));
        assert!(!q.claim_parked(2, 2));
        assert!(!q.retire(2, 2));
        assert!(!q.acknowledge_parked(1, 2));
        assert!(!q.acknowledged(2, 2));
        assert!(q.acknowledge_parked(2, 2));
        assert!(q.acknowledged(2, 2));
        assert!(!q.parked_running(2, 2));
        assert!(!q.acknowledge_parked(2, 2));
        assert!(!q.acknowledged(2, 1));
        assert!(!q.acknowledged(1, 2));
        assert!(!q.publish(2, 3));
    }

    #[test]
    fn plain_retirement_cancellation_or_failed_delivery_never_grants_a_parked_ack() {
        let plain = Queue::new();
        assert!(plain.publish(1, 1));
        assert!(plain.claim(1, 1));
        assert!(!plain.resolve_pair(1, 1, true));
        assert!(plain.retire(1, 1));
        assert!(plain.publish(1, 2));
        assert!(plain.claim(1, 2));
        assert!(plain.retire(1, 2));
        assert!(!plain.acknowledged(1, 2));

        for cancelled in [false, true] {
            let q = Queue::new();
            assert!(q.offer_pair(1, 1));
            if cancelled {
                assert!(q.cancel_unclaimed(1, 1));
                assert!(!q.claim_pair(1, 1));
            } else {
                assert!(q.claim_pair(1, 1));
                assert!(q.resolve_pair(1, 1, false));
                assert!(q.refused(1, 1));
            }
            assert!(!q.resolve_pair(1, 1, true));
            assert!(!q.publish(1, 2));
            assert!(!q.claim_parked(1, 2));
            assert!(!q.acknowledged(1, 2));
        }
    }

    #[test]
    fn paired_publication_must_fit_both_exact_generations() {
        let q = Queue(AtomicU64::new(
            Queue::state(4, MAX_GENERATION - 1, RETIRED).unwrap(),
        ));
        assert!(!q.offer_pair(4, MAX_GENERATION));
        assert!(!q.offer_pair(4, u64::MAX));
        assert!(!q.resolve_pair(4, u64::MAX, true));
        assert!(q.retired(4, MAX_GENERATION - 1));

        let last = Queue(AtomicU64::new(
            Queue::state(4, MAX_GENERATION - 2, RETIRED).unwrap(),
        ));
        assert!(last.offer_pair(4, MAX_GENERATION - 1));
        assert!(last.claim_pair(4, MAX_GENERATION - 1));
        assert!(last.resolve_pair(4, MAX_GENERATION - 1, true));
        assert!(last.claim_parked(4, MAX_GENERATION));
        assert!(last.acknowledge_parked(4, MAX_GENERATION));
        assert!(last.acknowledged(4, MAX_GENERATION));
    }

    #[test]
    fn a_late_bootstrap_observer_cannot_stall_other_cpu_handoffs() {
        let queues: [Queue; 4] = core::array::from_fn(|_| Queue::new());
        let slots = [3, 0, 2];
        for slot in slots {
            let q = &queues[slot];
            for generation in [1, 2] {
                assert!(q.publish(slot, generation));
                assert!(q.claim(slot, generation));
                assert!(!q.retired(slot, generation));
                assert!(q.retire(slot, generation));
            }
            assert!(q.offer_pair(slot, 3));
        }
        // Leave slot 3 unresolved until the other two owners have completed
        // the exact linked sequence. No BSP cooperation is needed in between.
        assert!(queues[3].claim_pair(3, 3));
        std::thread::scope(|scope| {
            for slot in [0, 2] {
                let q = &queues[slot];
                scope.spawn(move || {
                    assert!(q.claim_pair(slot, 3));
                    assert!(!q.cancel_unclaimed(slot, 3));
                    assert!(q.resolve_pair(slot, 3, true));
                    assert!(q.claim_parked(slot, 4));
                    assert!(!q.cancel_unclaimed(slot, 4));
                    assert!(q.acknowledge_parked(slot, 4));
                });
            }
        });
        assert!(!queues[3].acknowledged(3, 4));
        assert!(queues[3].pair_running(3, 3));
        assert!(!queues[3].cancel_unclaimed(3, 3));
        assert!(queues[3].resolve_pair(3, 3, true));
        assert!(queues[3].claim_parked(3, 4));
        assert!(queues[3].acknowledge_parked(3, 4));
        for slot in slots {
            assert!(queues[slot].acknowledged(slot, 4));
            assert!(!queues[1].acknowledged(slot, 4));
        }
    }

    #[test]
    fn a_post_acknowledgment_wake_needs_an_exact_armed_receiver_before_send() {
        let q = Queue::new();
        for generation in [1, 2] {
            assert!(q.publish(1, generation));
            assert!(q.claim(1, generation));
            assert!(q.retire(1, generation));
        }
        assert!(q.offer_pair(1, 3));
        assert!(q.claim_pair(1, 3));
        assert!(q.resolve_pair(1, 3, true));
        assert!(q.claim_parked(1, 4));
        assert!(!q.offer_wake(1, 5));
        assert!(q.acknowledge_parked(1, 4));
        assert!(!q.offer_wake(2, 5));
        assert!(!q.offer_wake(1, 4));
        assert!(!q.offer_wake(1, 6));
        assert!(!q.offer_wake(1, 0));
        assert!(!q.offer_wake(1, u64::MAX));
        assert!(q.offer_wake(1, 5));
        assert!(!q.claim(1, 5));
        assert!(!q.claim_wake(2, 5));
        assert!(!q.claim_wake(1, 4));
        assert!(!q.issued(1, 5));
        assert!(!q.wake_owner(1, 5));
        assert!(q.claim_wake(1, 5));
        assert!(!q.claim_wake(1, 5));
        assert!(q.wake_owner(1, 5));
        assert!(!q.issued(1, 5));
        assert!(q.listen(1, 5));
        assert!(q.listening(1, 5));
        assert!(!q.begin_send(2, 5));
        assert!(!q.issued(1, 5));
        assert!(q.begin_send(1, 5));
        assert!(!q.begin_send(1, 5));
        assert!(!q.issued(2, 5));
        assert!(!q.finish_wake(1, 5));
        assert!(!q.retire(1, 5));
        assert!(q.issued(1, 5));
        assert!(q.sent(1, 5));
        assert!(!q.issued(1, 5));
        assert!(!q.finish_wake(2, 5));
        assert!(!q.finish_wake(1, 4));
        assert!(q.finish_wake(1, 5));
        assert!(q.wake_done(1, 5));
        assert!(!q.wake_owner(1, 5));
        assert!(!q.finish_wake(1, 5));
        assert!(!q.offer_wake(1, 5));
        assert!(!q.publish(1, 6));
    }

    #[test]
    fn a_skipped_peer_cannot_be_claimed_or_counted_as_awake() {
        let q = Queue::new();
        assert!(q.offer_pair(2, 1));
        assert!(q.claim_pair(2, 1));
        assert!(q.resolve_pair(2, 1, true));
        assert!(q.claim_parked(2, 2));
        assert!(q.acknowledge_parked(2, 2));
        assert!(q.skip_wake(2, 3));
        assert!(q.skipped_wake(2, 3));
        assert!(!q.offer_wake(2, 3));
        assert!(!q.claim_wake(2, 3));
        assert!(!q.wake_done(2, 3));
    }
}
