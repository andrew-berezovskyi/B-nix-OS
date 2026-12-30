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
    const WAKE_EXPIRED: u64 = 18;
    const WAKE_UNCONFIRMED: u64 = 19;

    fn successor(&self, owner: usize, generation: u64, required: u64, phase: u64) -> bool {
        let Some(previous) = generation
            .checked_sub(1)
            .and_then(|prior| Self::state(owner, prior, required))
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

    /// A receiver sealing an unclaimed successor does not revoke the
    /// completed masked handoff. Only exact, unspent ACKs can be offered.
    pub(super) fn handoff_observed(&self, owner: usize, generation: u64) -> bool {
        self.acknowledged(owner, generation)
            || generation
                .checked_add(1)
                .is_some_and(|next| self.matches(owner, next, Self::WAKE_EXPIRED))
    }

    /// The boot CPU must have acquired every physical predecessor on the
    /// same firmware snapshot. Missing peers and non-selected targets cannot
    /// consume an ACK. Only the selected receiver may race this final CAS.
    pub(super) fn offer_after_handoff(
        cohort: &[Self],
        bsp: usize,
        target: usize,
        generation: u64,
    ) -> bool {
        let Some(prior) = generation.checked_sub(1) else {
            return false;
        };
        cohort.len() > 1
            && bsp < cohort.len()
            && target == usize::from(bsp == 0)
            && cohort
                .iter()
                .enumerate()
                .all(|(owner, queue)| owner == bsp || queue.acknowledged(owner, prior))
            && cohort[target].offer_wake(target, generation)
    }

    /// The IF-clear receiver exhausted the existing bounded grant poll.
    /// A concurrent BSP offer can only change ACK to READY, so either CAS
    /// seals the exact grant without creating a live listening window.
    pub(super) fn expire_offer(&self, owner: usize, generation: u64) -> bool {
        self.successor(owner, generation, Self::PARK_ACK, Self::WAKE_EXPIRED)
            || self.change(owner, generation, Self::WAKE_READY, Self::WAKE_EXPIRED)
    }

    /// Closing LISTENING excludes the BSP's send CAS. If the sender has
    /// already claimed the command, it may be in flight. Seal that case
    /// separately: a late publication can never certify a masked receiver.
    pub(super) fn expire_listener(&self, owner: usize, generation: u64) -> bool {
        self.change(owner, generation, Self::WAKE_LISTENING, Self::WAKE_EXPIRED)
            || self.change(
                owner,
                generation,
                Self::WAKE_SENDING,
                Self::WAKE_UNCONFIRMED,
            )
            || self.change(owner, generation, Self::WAKE_ISSUED, Self::WAKE_UNCONFIRMED)
    }

    pub(super) fn expired(&self, owner: usize, generation: u64) -> bool {
        self.matches(owner, generation, Self::WAKE_EXPIRED)
            || self.matches(owner, generation, Self::WAKE_UNCONFIRMED)
    }

    fn offer_wake(&self, owner: usize, generation: u64) -> bool {
        self.successor(owner, generation, Self::PARK_ACK, Self::WAKE_READY)
    }

    pub(super) fn skip_wake(&self, owner: usize, generation: u64) -> bool {
        self.successor(owner, generation, Self::PARK_ACK, Self::WAKE_SKIPPED)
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

    #[cfg(test)]
    pub(super) fn wake_done(&self, owner: usize, generation: u64) -> bool {
        self.matches(owner, generation, Self::WAKE_DONE)
    }
}

/// A successful directed grant carries one conditional kernel-only successor.
/// Sender readback and a guarded receiver can finish in either order. Neither
/// side may retire work alone.
#[cfg(any(not(feature = "vm-test"), test))]
impl Queue {
    const IDLE_PREP: u64 = 20;
    const IDLE_READY: u64 = 21;
    const IDLE_SENDING: u64 = 22;
    const IDLE_SENT: u64 = 23;
    const IDLE_REPARKED: u64 = 24;
    const IDLE_JOINED: u64 = 25;
    const IDLE_EXPIRED: u64 = 26;
    const IDLE_UNCONFIRMED: u64 = 27;
    const IDLE_OFFER: u64 = 28;
    const IDLE_MISSED: u64 = 29;
    const IDLE_PREP_FAILED: u64 = 30;
    // Like IDLE_REPARKED and IDLE_JOINED, except this receiver is leaving
    // the control loop permanently. Neither state is a successor authority.
    const FINAL_REPARKED: u64 = 31;
    const FINAL_JOINED: u64 = 32;

    /// A single acquire avoids passing over a short-lived predecessor during
    /// its transition to the next job. Only this one successor carries proof.
    pub(super) fn observed_wake_done(&self, owner: usize, generation: u64) -> bool {
        let observed = self.0.load(Ordering::Acquire);
        if Self::state(owner, generation, Self::WAKE_DONE) == Some(observed) {
            return true;
        }
        let phase = observed & 0xff;
        (Self::IDLE_PREP..=Self::IDLE_PREP_FAILED).contains(&phase)
            && generation
                .checked_add(1)
                .and_then(|next| Self::state(owner, next, phase))
                == Some(observed)
    }

    /// The BSP must have consumed the first delivery before the AP starts
    /// its local watchdog. An offer is not permission to send the next IPI.
    pub(super) fn offer_idle(&self, owner: usize, generation: u64) -> bool {
        self.successor(owner, generation, Self::WAKE_DONE, Self::IDLE_OFFER)
    }

    /// A request can replace only an exact joined predecessor. Neither
    /// local restoration nor command readback alone allows another offer.
    pub(super) fn offer_alias(&self, owner: usize, generation: u64) -> bool {
        matches!(generation, 7 | 8) && self.offer_after_join(owner, generation)
    }

    /// Reserve only the command channel. A successor is never an IRQ grant.
    /// The AP must independently arm its tagged receipt, prove the vector
    /// banks empty and start a live watchdog before it can publish READY.
    /// No ordinary sender currently offers a generation beyond boot aliases.
    pub(super) fn offer_after_join(&self, owner: usize, generation: u64) -> bool {
        (7..=u64::from(u32::MAX)).contains(&generation)
            && self.successor(owner, generation, Self::IDLE_JOINED, Self::IDLE_OFFER)
    }

    /// A receiver that misses the bounded offer races against publication.
    /// Only boot aliases have bounded polling before publication. A future
    /// idle timeout must never destroy the last JOIN while waiting for work.
    pub(super) fn expire_joined_offer(&self, owner: usize, generation: u64) -> bool {
        (matches!(generation, 7 | 8)
            && self.successor(owner, generation, Self::IDLE_JOINED, Self::IDLE_MISSED))
            || ((7..=u64::from(u32::MAX)).contains(&generation)
                && self.change(owner, generation, Self::IDLE_OFFER, Self::IDLE_MISSED))
    }

    pub(super) fn claim_idle(&self, owner: usize, generation: u64) -> bool {
        self.matches(owner, generation, Self::IDLE_OFFER)
            && self.change(owner, generation, Self::IDLE_OFFER, Self::IDLE_PREP)
    }

    pub(super) fn expire_idle_offer(&self, owner: usize, generation: u64) -> bool {
        self.successor(owner, generation, Self::WAKE_DONE, Self::IDLE_MISSED)
            || self.change(owner, generation, Self::IDLE_OFFER, Self::IDLE_MISSED)
    }

    pub(super) fn arm_idle(&self, owner: usize, generation: u64) -> bool {
        self.change(owner, generation, Self::IDLE_PREP, Self::IDLE_READY)
    }

    pub(super) fn idle_ready(&self, owner: usize, generation: u64) -> bool {
        self.matches(owner, generation, Self::IDLE_READY)
    }

    pub(super) fn owns_idle(&self, owner: usize, generation: u64) -> bool {
        self.matches(owner, generation, Self::IDLE_PREP)
            || self.idle_ready(owner, generation)
            || self.idle_command_live(owner, generation)
    }

    pub(super) fn begin_idle_send(&self, owner: usize, generation: u64) -> bool {
        self.change(owner, generation, Self::IDLE_READY, Self::IDLE_SENDING)
    }

    /// The IRQ may win the race with the BSP's ICR completion readback.
    pub(super) fn idle_command_live(&self, owner: usize, generation: u64) -> bool {
        self.matches(owner, generation, Self::IDLE_SENDING)
            || self.matches(owner, generation, Self::IDLE_SENT)
    }

    /// Only the AP after a validated directed frame, EOI and a complete
    /// IF-masked local restoration can contribute the receiver's half.
    pub(super) fn idle_reparked(&self, owner: usize, generation: u64) -> bool {
        self.change(owner, generation, Self::IDLE_SENDING, Self::IDLE_REPARKED)
            || self.change(owner, generation, Self::IDLE_SENT, Self::IDLE_JOINED)
    }

    /// The second alias is the final job before the current AP masks and
    /// halts forever. Seal admission in the receiver's own CAS, even if the
    /// sender has yet to finish. Publishing a reusable JOIN then closing it
    /// would briefly allow an offer to a CPU that is already leaving.
    pub(super) fn alias_reparked(&self, owner: usize, generation: u64) -> bool {
        match generation {
            7 => self.idle_reparked(owner, generation),
            8 => {
                self.change(owner, generation, Self::IDLE_SENDING, Self::FINAL_REPARKED)
                    || self.change(owner, generation, Self::IDLE_SENT, Self::FINAL_JOINED)
            }
            _ => false,
        }
    }

    /// Only the BSP after its one physical send and local register readback
    /// can contribute the sender's half. No CAS reissues a hardware command.
    pub(super) fn idle_sent(&self, owner: usize, generation: u64) -> bool {
        self.change(owner, generation, Self::IDLE_SENDING, Self::IDLE_SENT)
            || self.change(owner, generation, Self::IDLE_REPARKED, Self::IDLE_JOINED)
            || (generation == 8
                && self.change(owner, generation, Self::FINAL_REPARKED, Self::FINAL_JOINED))
    }

    fn reusable_joined(&self, owner: usize, generation: u64) -> bool {
        self.matches(owner, generation, Self::IDLE_JOINED)
    }

    /// Boot needs the sealed receiver for the last alias. A reusable JOIN
    /// could still be consumed by another sender just after observation.
    pub(super) fn idle_joined(&self, owner: usize, generation: u64) -> bool {
        if generation == 8 {
            self.matches(owner, generation, Self::FINAL_JOINED)
        } else {
            self.reusable_joined(owner, generation)
        }
    }

    /// Reject a failed local preparation before it can publish READY.
    /// Closing READY excludes a sender. After the send claim we cannot
    /// prove non-delivery. No expiry can stand in for a directed receipt.
    pub(super) fn expire_idle(&self, owner: usize, generation: u64) -> bool {
        self.change(owner, generation, Self::IDLE_PREP, Self::IDLE_PREP_FAILED)
            || self.change(owner, generation, Self::IDLE_READY, Self::IDLE_EXPIRED)
            || self.change(
                owner,
                generation,
                Self::IDLE_SENDING,
                Self::IDLE_UNCONFIRMED,
            )
            || self.change(owner, generation, Self::IDLE_SENT, Self::IDLE_UNCONFIRMED)
    }

    pub(super) fn idle_failed(&self, owner: usize, generation: u64) -> bool {
        self.idle_failure(owner, generation).is_some()
    }

    pub(super) fn idle_failure(&self, owner: usize, generation: u64) -> Option<&'static str> {
        let word = self.0.load(Ordering::Acquire);
        let phase = word & 0xff;
        if Self::state(owner, generation, phase) != Some(word) {
            return None;
        }
        match phase {
            Self::IDLE_MISSED => Some("post-wake offer missed the masked receiver"),
            Self::IDLE_PREP_FAILED => Some("post-wake preparation failed before READY"),
            Self::IDLE_EXPIRED => Some("post-wake receiver expired after READY before send"),
            Self::IDLE_UNCONFIRMED => Some("post-wake delivery unconfirmed after send claim"),
            _ => None,
        }
    }
}

/// A single immutable BSP publication. The heap owns both backing frames
/// for its full lifetime. A missing, abandoned or late operation never makes
/// this mailbox reusable, and an IRQ alone cannot publish an acknowledgment.
#[cfg(any(not(feature = "vm-test"), test))]
pub(super) struct AliasBatch {
    phase: core::sync::atomic::AtomicU8,
    slot: core::sync::atomic::AtomicUsize,
    lapic: core::sync::atomic::AtomicU32,
    root: AtomicU64,
    pages: [AtomicU64; 2],
}

#[cfg(any(not(feature = "vm-test"), test))]
impl AliasBatch {
    pub(super) const fn new() -> Self {
        use core::sync::atomic::{AtomicU8, AtomicU32, AtomicUsize};
        Self {
            phase: AtomicU8::new(0),
            slot: AtomicUsize::new(usize::MAX),
            lapic: AtomicU32::new(u32::MAX),
            root: AtomicU64::new(0),
            pages: [const { AtomicU64::new(0) }; 2],
        }
    }

    pub(super) fn publish(&self, slot: usize, lapic: u32, root: u64, pages: [u64; 2]) -> bool {
        if slot >= 255
            || lapic >= 255
            || root == 0
            || root & 4095 != 0
            || pages[0] == pages[1]
            || pages
                .iter()
                .any(|&page| page < 0xffff_8000_0000_0000 || page & 4095 != 0)
            || self
                .phase
                .compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed)
                .is_err()
        {
            return false;
        }
        self.slot.store(slot, Ordering::Relaxed);
        self.lapic.store(lapic, Ordering::Relaxed);
        self.root.store(root, Ordering::Relaxed);
        for (word, page) in self.pages.iter().zip(pages) {
            word.store(page, Ordering::Relaxed);
        }
        self.phase.store(2, Ordering::Release);
        true
    }

    fn phases(generation: u64) -> Option<(u8, usize)> {
        match generation {
            7 => Some((2, 0)),
            8 => Some((4, 1)),
            _ => None,
        }
    }

    fn matches(&self, slot: usize, lapic: u32, root: u64) -> bool {
        self.slot.load(Ordering::Relaxed) == slot
            && self.lapic.load(Ordering::Relaxed) == lapic
            && self.root.load(Ordering::Relaxed) == root
    }

    pub(super) fn pending(&self, slot: usize, lapic: u32, root: u64, generation: u64) -> bool {
        Self::phases(generation).is_some_and(|(before, _)| {
            self.phase.load(Ordering::Acquire) == before && self.matches(slot, lapic, root)
        })
    }

    /// The supervisor calls this only after the guarded wake has returned
    /// with IF clear, its exact masked retirement and registered owner intact.
    pub(super) fn apply(
        &self,
        slot: usize,
        lapic: u32,
        root: u64,
        generation: u64,
        invalidate: impl FnOnce(u64) -> bool,
    ) -> bool {
        let Some((before, index)) = Self::phases(generation) else {
            return false;
        };
        if !self.pending(slot, lapic, root, generation)
            || self
                .phase
                .compare_exchange(before, before + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            return false;
        }
        let page = self.pages[index].load(Ordering::Relaxed);
        if !invalidate(page) {
            // A failed operation stays in-flight. No retry or successor.
            return false;
        }
        self.phase.store(before + 2, Ordering::Release);
        true
    }

    /// Two local operations cannot attest the sender's final readback.
    /// Only the exact joined second alias can qualify a parked peer.
    pub(super) fn joined_for(&self, queue: &Queue, slot: usize, lapic: u32, root: u64) -> bool {
        queue.idle_joined(slot, 8) && self.applied_count(slot, lapic, root) == Some(2)
    }

    /// AP-local payload history alone never attests BSP readback or closure.
    pub(super) fn applied_count(&self, slot: usize, lapic: u32, root: u64) -> Option<usize> {
        let count = match self.phase.load(Ordering::Acquire) {
            2 => 0,
            4 => 1,
            6 => 2,
            _ => return None,
        };
        self.matches(slot, lapic, root).then_some(count)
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
        assert!(!q.wake_done(1, 4));
        assert!(!q.wake_done(1, 6));
        assert!(!q.wake_done(2, 5));
        assert!(!q.expire_listener(1, 5));
        assert!(!q.expire_offer(1, 5));
        assert!(!q.issued(1, 5));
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

    fn handoff(q: &Queue, owner: usize) {
        for generation in [1, 2] {
            assert!(q.publish(owner, generation));
            assert!(q.claim(owner, generation));
            assert!(q.retire(owner, generation));
        }
        assert!(q.offer_pair(owner, 3));
        assert!(q.claim_pair(owner, 3));
        assert!(q.resolve_pair(owner, 3, true));
        assert!(q.claim_parked(owner, 4));
        assert!(q.acknowledge_parked(owner, 4));
    }

    #[test]
    fn a_missing_receiver_or_partial_peer_never_consumes_an_ack() {
        let slots = [const { Queue::new() }; 4];
        assert!(!Queue::offer_after_handoff(&[], 0, 1, 5));
        assert!(!Queue::offer_after_handoff(&slots[..1], 0, 1, 5));
        handoff(&slots[2], 2);
        handoff(&slots[3], 3);
        assert!(!Queue::offer_after_handoff(&slots, 0, 1, 5));
        assert!(!Queue::offer_after_handoff(&slots, 0, 2, 5));
        handoff(&slots[1], 1);
        assert!(!Queue::offer_after_handoff(&slots, 4, 1, 5));
        assert!(!Queue::offer_after_handoff(&slots, 0, 2, 5));
        assert!(!Queue::offer_after_handoff(&slots, 0, 1, 4));
        assert!(!Queue::offer_after_handoff(&slots, 0, 1, 6));
        for (owner, q) in slots.iter().enumerate().skip(1) {
            assert!(q.acknowledged(owner, 4));
        }
        assert!(Queue::offer_after_handoff(&slots, 0, 1, 5));
        assert!(!Queue::offer_after_handoff(&slots, 0, 1, 5));
        assert!(slots[1].claim_wake(1, 5));
        assert!(!slots[2].claim_wake(2, 5));
        assert!(slots[3].acknowledged(3, 4));
    }

    #[test]
    fn publication_uses_the_first_secondary_even_with_a_nonzero_boot_owner() {
        for count in [2, 4, 8] {
            for bsp in 0..count {
                let slots = [const { Queue::new() }; 8];
                let cohort = &slots[..count];
                for (owner, q) in cohort.iter().enumerate() {
                    if owner != bsp {
                        handoff(q, owner);
                    }
                }
                let secondary = (0..count).find(|&index| index != bsp).unwrap();
                assert!(!Queue::offer_after_handoff(cohort, bsp, bsp, 5));
                assert!(Queue::offer_after_handoff(cohort, bsp, secondary, 5));
                assert!(slots[secondary].claim_wake(secondary, 5));
            }
        }
    }

    #[test]
    fn last_poll_racing_an_offer_cannot_leave_a_grant_for_an_absent_peer() {
        for offered in [false, true] {
            let slots = [Queue::new(), Queue::new()];
            let target = &slots[1];
            handoff(target, 1);
            if offered {
                assert!(Queue::offer_after_handoff(&slots, 0, 1, 5));
            }
            assert!(!target.expire_offer(0, 5));
            assert!(!target.expire_offer(1, 6));
            assert!(target.expire_offer(1, 5));
            assert!(target.expired(1, 5));
            assert!(target.handoff_observed(1, 4));
            assert!(!target.acknowledged(1, 4));
            assert!(!target.handoff_observed(2, 4));
            assert!(!target.handoff_observed(1, 5));
            assert!(!Queue::offer_after_handoff(&slots, 0, 1, 5));
            assert!(!target.claim_wake(1, 5));
            assert!(!target.listen(1, 5));
            assert!(!target.begin_send(1, 5));
            assert!(!target.issued(1, 5));
            assert!(!target.finish_wake(1, 5));
            assert!(!target.wake_done(1, 5));
        }
    }

    #[test]
    fn no_send_after_listener_expiry_and_no_receipt_for_an_inflight_timeout() {
        for prior in [
            Queue::WAKE_LISTENING,
            Queue::WAKE_SENDING,
            Queue::WAKE_ISSUED,
        ] {
            let slots = [Queue::new(), Queue::new()];
            let q = &slots[1];
            handoff(q, 1);
            assert!(Queue::offer_after_handoff(&slots, 0, 1, 5));
            assert!(q.claim_wake(1, 5));
            assert!(q.listen(1, 5));
            if prior != Queue::WAKE_LISTENING {
                assert!(q.begin_send(1, 5));
            }
            if prior == Queue::WAKE_ISSUED {
                assert!(q.issued(1, 5));
            }
            assert!(!q.expire_listener(1, 4));
            assert!(!q.expire_listener(0, 5));
            assert!(q.expire_listener(1, 5));
            assert_eq!(
                q.matches(1, 5, Queue::WAKE_EXPIRED),
                prior == Queue::WAKE_LISTENING
            );
            assert!(q.expired(1, 5));
            assert!(!q.listening(1, 5));
            assert!(!q.begin_send(1, 5));
            assert!(!q.issued(1, 5));
            assert!(!q.sent(1, 5));
            assert!(!q.finish_wake(1, 5));
            assert!(!q.wake_done(1, 5));
        }
    }

    fn finished_directed(q: &Queue) {
        handoff(q, 1);
        assert!(!q.claim_idle(1, 5));
        assert!(q.offer_wake(1, 5));
        assert!(q.claim_wake(1, 5));
        assert!(q.listen(1, 5));
        assert!(q.begin_send(1, 5));
        assert!(q.issued(1, 5));
        assert!(!q.observed_wake_done(1, 5));
        assert!(!q.claim_idle(1, 6));
        assert!(q.finish_wake(1, 5));
        assert!(q.observed_wake_done(1, 5));
        assert!(!q.claim_idle(1, 6));
    }

    #[test]
    fn absent_or_late_sender_never_starts_the_watchdog_or_opens_delivery() {
        for offered in [false, true] {
            let q = Queue::new();
            finished_directed(&q);
            if offered {
                assert!(q.offer_idle(1, 6));
            }
            assert!(!q.expire_idle_offer(0, 6));
            assert!(!q.expire_idle_offer(1, 7));
            assert!(q.expire_idle_offer(1, 6));
            assert!(q.observed_wake_done(1, 5));
            assert!(q.idle_failed(1, 6));
            assert_eq!(
                q.idle_failure(1, 6),
                Some("post-wake offer missed the masked receiver")
            );
            assert_eq!(q.idle_failure(2, 6), None);
            assert_eq!(q.idle_failure(1, 5), None);
            assert!(!q.offer_idle(1, 6));
            assert!(!q.claim_idle(1, 6));
            assert!(!q.arm_idle(1, 6));
            assert!(!q.begin_idle_send(1, 6));
        }
    }

    fn preparing_idle(q: &Queue) {
        finished_directed(q);
        assert!(!q.offer_idle(2, 6));
        assert!(!q.offer_idle(1, 7));
        assert!(q.offer_idle(1, 6));
        assert!(!q.offer_idle(1, 6));
        assert!(!q.owns_idle(1, 6));
        assert!(!q.begin_idle_send(1, 6));
        for (owner, generation) in [(0, 6), (2, 6), (1, 5), (1, 7), (1, 0), (1, u64::MAX)] {
            assert!(!q.claim_idle(owner, generation));
        }
        assert!(q.claim_idle(1, 6));
        assert!(q.owns_idle(1, 6));
        assert!(!q.owns_idle(2, 6));
        assert!(!q.claim_idle(1, 6));
        assert!(q.observed_wake_done(1, 5));
        assert!(!q.observed_wake_done(0, 5));
        assert!(!q.observed_wake_done(1, 4));
        assert!(!q.observed_wake_done(1, 6));
        assert!(!q.begin_idle_send(1, 6));
        assert!(!q.idle_reparked(1, 6));
        assert!(!q.idle_sent(1, 6));
    }

    #[test]
    fn alias_delivery_requires_each_prior_join_and_can_never_reuse_a_failed_command() {
        for peer_first in [true, false] {
            let q = Queue::new();
            preparing_idle(&q);
            assert!(q.arm_idle(1, 6));
            assert!(q.begin_idle_send(1, 6));
            for current in 6..=8 {
                let next = current + 1;
                let repark: fn(&Queue, usize, u64) -> bool = if current == 6 {
                    Queue::idle_reparked
                } else {
                    Queue::alias_reparked
                };
                let first = if peer_first { repark } else { Queue::idle_sent };
                let last = if peer_first { Queue::idle_sent } else { repark };
                assert!(!q.offer_alias(1, next));
                assert!(first(&q, 1, current));
                assert!(!q.offer_alias(1, next));
                assert!(last(&q, 1, current));
                assert!(q.idle_joined(1, current));
                assert!(!q.offer_alias(2, next));
                if next == 9 {
                    assert!(!q.offer_alias(1, next));
                    break;
                }
                assert!(q.offer_alias(1, next));
                assert!(!q.offer_alias(1, next));
                assert!(q.claim_idle(1, next));
                assert!(!q.begin_idle_send(1, next));
                assert!(q.arm_idle(1, next));
                assert!(!q.begin_idle_send(1, current));
                assert!(q.begin_idle_send(1, next));
            }
        }
        for claimed in [false, true] {
            let q = Queue::new();
            preparing_idle(&q);
            assert!(q.arm_idle(1, 6));
            assert!(q.begin_idle_send(1, 6));
            assert!(q.idle_sent(1, 6));
            assert!(q.idle_reparked(1, 6));
            if claimed {
                assert!(q.offer_alias(1, 7));
            }
            assert!(q.expire_joined_offer(1, 7));
            assert!(!q.offer_alias(1, 7));
            assert!(!q.claim_idle(1, 7));
            assert!(!q.offer_alias(1, 8));
        }
    }

    #[test]
    fn repeated_idle_rearm_requires_the_same_peer_and_both_exact_receipts() {
        for peer_first in [false, true] {
            let q = Queue::new();
            preparing_idle(&q);
            assert!(q.arm_idle(1, 6));
            assert!(q.begin_idle_send(1, 6));
            for generation in 6..=10 {
                let next = generation + 1;
                type Half = fn(&Queue, usize, u64) -> bool;
                let (first, last): (Half, Half) = if peer_first {
                    (Queue::idle_reparked, Queue::idle_sent)
                } else {
                    (Queue::idle_sent, Queue::idle_reparked)
                };
                assert!(!q.offer_after_join(1, next));
                assert!(first(&q, 1, generation));
                assert!(!q.offer_after_join(1, next));
                assert!(last(&q, 1, generation));
                assert!(!q.offer_after_join(2, next));
                assert!(!q.offer_after_join(1, next + 1));
                assert!(q.offer_after_join(1, next));
                assert!(!q.offer_after_join(1, next));
                assert!(!q.claim_idle(1, generation));
                assert!(q.claim_idle(1, next));
                assert!(!q.begin_idle_send(1, next));
                assert!(q.arm_idle(1, next));
                assert!(!q.begin_idle_send(2, next));
                assert!(q.begin_idle_send(1, next));
                assert!(!q.idle_sent(1, generation));
                assert!(!q.idle_reparked(1, generation));
            }
        }
    }

    #[test]
    fn recall_failure_is_terminal_and_cannot_consume_a_wrapped_generation() {
        let joined = |generation| {
            Queue(AtomicU64::new(
                Queue::state(1, generation, Queue::IDLE_JOINED).unwrap(),
            ))
        };
        for stop in 0..=4 {
            let q = joined(8);
            assert!(!q.offer_after_join(1, 0));
            assert!(!q.offer_after_join(1, u64::MAX));
            assert!(!q.expire_joined_offer(1, 9));
            assert!(q.reusable_joined(1, 8));
            if stop == 0 {
                assert!(q.offer_after_join(1, 9));
                assert!(q.expire_joined_offer(1, 9));
            } else {
                assert!(q.offer_after_join(1, 9));
                assert!(q.claim_idle(1, 9));
                if stop >= 2 {
                    assert!(q.arm_idle(1, 9));
                }
                if stop >= 3 {
                    assert!(q.begin_idle_send(1, 9));
                }
                if stop >= 4 {
                    assert!(q.idle_sent(1, 9));
                }
                assert!(q.expire_idle(1, 9));
            }
            assert!(q.idle_failed(1, 9));
            assert!(!q.idle_joined(1, 9));
            assert!(!q.idle_reparked(1, 9));
            assert!(!q.idle_sent(1, 9));
            assert!(!q.offer_after_join(1, 10));
        }
        let max = u64::from(u32::MAX);
        let q = joined(max - 1);
        assert!(q.offer_after_join(1, max));
        assert!(q.claim_idle(1, max));
        assert!(q.arm_idle(1, max));
        assert!(q.begin_idle_send(1, max));
        assert!(q.idle_sent(1, max));
        assert!(q.idle_reparked(1, max));
        assert!(!q.offer_after_join(1, max + 1));
        assert!(!q.expire_joined_offer(1, max + 1));
        assert!(q.idle_joined(1, max));
    }

    fn sending_last_alias() -> Queue {
        let q = Queue::new();
        preparing_idle(&q);
        assert!(q.arm_idle(1, 6));
        assert!(q.begin_idle_send(1, 6));
        assert!(q.idle_reparked(1, 6));
        assert!(q.idle_sent(1, 6));
        for generation in [7, 8] {
            assert!(q.offer_alias(1, generation));
            assert!(q.claim_idle(1, generation));
            assert!(q.arm_idle(1, generation));
            assert!(q.begin_idle_send(1, generation));
            if generation == 7 {
                assert!(q.idle_sent(1, generation));
                assert!(q.alias_reparked(1, generation));
            }
        }
        q
    }

    fn sealed_eighth(q: &Queue) {
        assert!(q.idle_joined(1, 8));
        assert!(!q.reusable_joined(1, 8));
        assert!(!q.idle_joined(2, 8));
        assert!(!q.idle_joined(1, 9));
        assert!(!q.idle_sent(1, 8));
        assert!(!q.alias_reparked(1, 8));
        assert!(!q.expire_idle(1, 8));
        assert!(!q.expire_joined_offer(1, 9));
        assert!(!q.offer_after_join(1, 9));
        assert!(!q.claim_idle(1, 9));
        assert!(!q.arm_idle(1, 9));
        assert!(!q.begin_idle_send(1, 9));
        assert!(q.idle_joined(1, 8));
    }

    #[test]
    fn final_park_closes_the_channel_in_either_join_order_and_needs_both_halves() {
        for receiver_first in [true, false] {
            let q = sending_last_alias();
            assert!(!q.alias_reparked(2, 8));
            assert!(!q.alias_reparked(1, 7));
            assert!(!q.alias_reparked(1, 9));
            if receiver_first {
                assert!(q.alias_reparked(1, 8));
            } else {
                assert!(q.idle_sent(1, 8));
            }
            assert!(!q.idle_joined(1, 8));
            assert!(!q.offer_after_join(1, 9));
            if receiver_first {
                assert!(q.idle_sent(1, 8));
            } else {
                assert!(q.alias_reparked(1, 8));
            }
            sealed_eighth(&q);
        }
    }

    #[test]
    fn competing_successor_cannot_capture_a_transient_open_join_before_halt() {
        let q = sending_last_alias();
        let gate = std::sync::Barrier::new(3);
        std::thread::scope(|scope| {
            let bsp = scope.spawn(|| {
                gate.wait();
                q.idle_sent(1, 8)
            });
            let peer = scope.spawn(|| {
                gate.wait();
                q.alias_reparked(1, 8)
            });
            gate.wait();
            assert!(!q.offer_after_join(1, 9));
            assert!(bsp.join().unwrap());
            assert!(peer.join().unwrap());
        });
        sealed_eighth(&q);
    }

    #[test]
    fn a_reusable_join_with_both_local_invalidations_is_not_a_halted_boot_route() {
        const ROOT: u64 = 0x4000;
        let pages = [0xffff_8000_0000_9000, 0xffff_8000_0102_3000];
        let q = sending_last_alias();
        let batch = AliasBatch::new();
        assert!(batch.publish(1, 19, ROOT, pages));
        for (generation, expected) in [(7, pages[0]), (8, pages[1])] {
            assert!(batch.apply(1, 19, ROOT, generation, |page| page == expected));
        }
        assert!(q.idle_sent(1, 8));
        assert!(q.idle_reparked(1, 8));
        assert!(q.reusable_joined(1, 8));
        assert_eq!(batch.applied_count(1, 19, ROOT), Some(2));
        assert!(!q.idle_joined(1, 8));
        assert!(!batch.joined_for(&q, 1, 19, ROOT));
        assert!(q.offer_after_join(1, 9));
        assert!(!batch.joined_for(&q, 1, 19, ROOT));
    }

    #[test]
    fn finished_payload_cannot_replace_the_second_physical_send_confirmation() {
        const ROOT: u64 = 0x4000;
        let pages = [0xffff_8000_0000_9000, 0xffff_8000_0102_3000];
        for (receiver_first, confirmed) in [(false, false), (true, false), (true, true)] {
            let q = Queue::new();
            let batch = AliasBatch::new();
            preparing_idle(&q);
            assert!(q.arm_idle(1, 6));
            assert!(q.begin_idle_send(1, 6));
            assert!(q.idle_sent(1, 6));
            assert!(q.idle_reparked(1, 6));
            assert!(q.idle_joined(1, 6));
            assert!(batch.publish(1, 19, ROOT, pages));
            for (generation, address) in [(7, pages[0]), (8, pages[1])] {
                assert!(q.offer_alias(1, generation));
                assert!(q.claim_idle(1, generation));
                assert!(q.arm_idle(1, generation));
                assert!(q.begin_idle_send(1, generation));
                assert!(batch.apply(1, 19, ROOT, generation, |page| page == address));
                if generation == 7 {
                    assert!(q.idle_sent(1, 7));
                    assert!(q.idle_reparked(1, 7));
                    assert!(q.idle_joined(1, 7));
                    assert_eq!(batch.applied_count(1, 19, ROOT), Some(1));
                }
            }
            // The peer completed both payloads while the second ICR sender
            // still lacked its readback. Even a complete AP half is not JOIN.
            assert_eq!(batch.applied_count(1, 19, ROOT), Some(2));
            assert!(!batch.joined_for(&q, 1, 19, ROOT));
            if receiver_first {
                assert!(q.alias_reparked(1, 8));
                assert!(!batch.joined_for(&q, 1, 19, ROOT));
            }
            if confirmed {
                assert!(q.idle_sent(1, 8));
            } else {
                // Mirror the sender error path. Failure to expire an already
                // reparked peer cannot supply the missing sender proof.
                assert_eq!(q.expire_idle(1, 8), !receiver_first);
                assert!(!q.alias_reparked(1, 8));
                assert!(!q.begin_idle_send(1, 8));
                assert!(!q.offer_alias(1, 8));
            }
            assert_eq!(q.idle_joined(1, 8), confirmed);
            assert_eq!(batch.joined_for(&q, 1, 19, ROOT), confirmed);
            assert!(!batch.joined_for(&q, 1, 0, ROOT));
            assert!(!batch.joined_for(&q, 1, 18, ROOT));
            assert!(!batch.joined_for(&q, 1, 19, ROOT + 0x1000));
            assert!(!batch.joined_for(&q, 2, 19, ROOT));
            assert_eq!(batch.applied_count(1, 19, ROOT), Some(2));
        }
    }

    #[test]
    fn a_heap_alias_request_has_an_immutable_peer_root_and_ordered_local_payload() {
        let batch = AliasBatch::new();
        let pages = [0xffff_8000_0000_9000, 0xffff_8000_0102_3000];
        let denied = |_| panic!("no foreign operation");
        assert_eq!(batch.applied_count(1, 19, 0x4000), None);
        assert!(!batch.publish(1, 19, 0x4000, [pages[0]; 2]));
        assert!(!batch.publish(1, 19, 0x4000, [1, pages[1]]));
        assert!(!batch.publish(1, 19, 0, pages));
        assert!(!batch.publish(1, 255, 0x4000, pages));
        assert!(batch.publish(1, 19, 0x4000, pages));
        assert!(!batch.publish(1, 19, 0x4000, pages));
        for (slot, id, root, generation) in [
            (1, 19, 0x4000, 6),
            (1, 19, 0x4000, 8),
            (1, 19, 0x6000, 7),
            (1, 18, 0x4000, 7),
            (2, 19, 0x4000, 7),
            (1, 19, 0x4000, u64::MAX),
        ] {
            assert!(!batch.apply(slot, id, root, generation, denied));
        }
        assert_eq!(batch.applied_count(1, 19, 0x4000), Some(0));
        for (i, page) in pages.into_iter().enumerate() {
            let generation = 7 + i as u64;
            assert!(batch.pending(1, 19, 0x4000, generation));
            assert!(batch.apply(1, 19, 0x4000, generation, |address| {
                assert_eq!(address, page);
                assert_eq!(batch.applied_count(1, 19, 0x4000), None);
                assert!(!batch.apply(1, 19, 0x4000, generation, denied));
                true
            }));
            assert!(!batch.apply(1, 19, 0x4000, generation, denied));
            assert_eq!(batch.applied_count(1, 19, 0x4000), Some(i + 1));
            assert_eq!(batch.applied_count(1, 18, 0x4000), None);
        }
        assert_eq!(batch.applied_count(2, 19, 0x4000), None);
        assert_eq!(batch.applied_count(1, 19, 0x5000), None);
        let failed = AliasBatch::new();
        assert!(failed.publish(1, 19, 0x4000, pages));
        assert!(!failed.apply(1, 19, 0x4000, 7, |_| false));
        assert!(!failed.apply(1, 19, 0x4000, 7, denied));
        assert!(!failed.apply(1, 19, 0x4000, 8, denied));
        assert_eq!(failed.applied_count(1, 19, 0x4000), None);
    }

    #[test]
    fn failed_preparation_is_visible_before_ready_and_denies_late_send() {
        let q = Queue::new();
        preparing_idle(&q);
        assert!(!q.expire_idle(2, 6));
        assert!(!q.expire_idle(1, 5));
        assert!(!q.idle_failed(1, 6));
        assert!(!q.idle_ready(1, 6));
        assert!(q.expire_idle(1, 6));
        // The BSP's READY-or-failure wait can now terminate immediately.
        assert!(q.idle_failed(1, 6));
        assert!(q.matches(1, 6, Queue::IDLE_PREP_FAILED));
        assert_eq!(
            q.idle_failure(1, 6),
            Some("post-wake preparation failed before READY")
        );
        assert!(!q.idle_ready(1, 6));
        assert!(!q.owns_idle(1, 6));
        assert!(!q.arm_idle(1, 6));
        assert!(!q.begin_idle_send(1, 6));
        assert!(!q.idle_command_live(1, 6));
        assert!(!q.idle_sent(1, 6));
        assert!(!q.idle_reparked(1, 6));
        assert!(!q.idle_joined(1, 6));
        assert!(!q.claim_idle(1, 6));
        assert!(!q.expire_idle(1, 6));
        assert!(q.observed_wake_done(1, 5));
        assert!(!q.observed_wake_done(2, 5));
    }

    fn after_directed(q: &Queue) {
        preparing_idle(q);
        assert!(q.arm_idle(1, 6));
        assert!(q.idle_ready(1, 6));
        assert!(q.observed_wake_done(1, 5));
        assert!(!q.idle_command_live(1, 6));
        assert!(!q.idle_sent(1, 6));
        assert!(!q.idle_reparked(1, 6));
    }

    #[test]
    fn completion_needs_two_independent_owners_in_either_order() {
        for first_sender in [false, true] {
            let q = Queue::new();
            after_directed(&q);
            assert!(!q.begin_idle_send(2, 6));
            assert!(!q.begin_idle_send(1, 5));
            assert!(q.begin_idle_send(1, 6));
            assert!(q.idle_command_live(1, 6));
            assert!(!q.begin_idle_send(1, 6));
            assert!(!q.retire(1, 6));
            assert!(!q.publish(1, 6));
            assert!(q.observed_wake_done(1, 5));
            assert!(!q.idle_sent(1, 5));
            assert!(!q.idle_reparked(2, 6));
            if first_sender {
                assert!(q.idle_sent(1, 6));
                assert!(!q.idle_sent(1, 6));
                assert!(q.idle_command_live(1, 6));
            } else {
                assert!(q.idle_reparked(1, 6));
                assert!(!q.idle_reparked(1, 6));
                assert!(!q.idle_command_live(1, 6));
            }
            assert!(q.observed_wake_done(1, 5));
            assert!(!q.idle_joined(1, 6));
            assert!(!q.idle_failed(1, 6));
            assert!(!q.idle_joined(2, 6));
            if first_sender {
                assert!(q.idle_reparked(1, 6));
            } else {
                assert!(q.idle_sent(1, 6));
            }
            assert!(q.idle_joined(1, 6));
            assert!(!q.owns_idle(1, 6));
            assert!(q.observed_wake_done(1, 5));
            assert!(!q.expire_idle(1, 6));
            assert!(!q.claim_idle(1, 7));
            assert!(!q.publish(1, 7));
            assert!(!q.idle_sent(1, 6));
            assert!(!q.idle_reparked(1, 6));
            assert!(!q.idle_command_live(1, 6));
        }
    }

    #[test]
    fn watchdog_expiry_before_or_after_issue_preserves_only_the_first_receipt() {
        for phase in [Queue::IDLE_READY, Queue::IDLE_SENDING, Queue::IDLE_SENT] {
            let q = Queue::new();
            after_directed(&q);
            if phase != Queue::IDLE_READY {
                assert!(q.begin_idle_send(1, 6));
            }
            if phase == Queue::IDLE_SENT {
                assert!(q.idle_sent(1, 6));
            }
            assert!(!q.expire_idle(1, 5));
            assert!(!q.expire_idle(2, 6));
            assert!(q.expire_idle(1, 6));
            assert_eq!(
                q.matches(1, 6, Queue::IDLE_EXPIRED),
                phase == Queue::IDLE_READY
            );
            assert!(q.observed_wake_done(1, 5));
            assert!(q.idle_failed(1, 6));
            let reason = if phase == Queue::IDLE_READY {
                "post-wake receiver expired after READY before send"
            } else {
                "post-wake delivery unconfirmed after send claim"
            };
            assert_eq!(q.idle_failure(1, 6), Some(reason));
            assert!(!q.owns_idle(1, 6));
            assert!(!q.expire_idle(1, 6));
            assert!(!q.begin_idle_send(1, 6));
            assert!(!q.idle_sent(1, 6));
            assert!(!q.idle_reparked(1, 6));
            assert!(!q.idle_joined(1, 6));
            assert!(!q.idle_command_live(1, 6));
            assert!(!q.claim_idle(1, 6));
        }
    }

    #[test]
    fn sender_receiver_join_also_holds_under_concurrent_completion() {
        let q = Queue::new();
        after_directed(&q);
        assert!(q.begin_idle_send(1, 6));
        std::thread::scope(|scope| {
            let sender = scope.spawn(|| q.idle_sent(1, 6));
            let receiver = scope.spawn(|| q.idle_reparked(1, 6));
            assert!(sender.join().unwrap());
            assert!(receiver.join().unwrap());
        });
        assert!(q.idle_joined(1, 6));
        assert!(q.observed_wake_done(1, 5));
    }
}
