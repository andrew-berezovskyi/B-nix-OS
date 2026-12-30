//! Single-use shared-root invalidation before the secondary timer phase.
//! A private queue per topology slot keeps its generation independent of
//! registration, local timer authority and the VM range exercise.

use super::control::Queue;
use core::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};

const NEW: u8 = 0;
const PREPARING: u8 = 1;
const POSTED: u8 = 2;
const FAILED: u8 = 3;
const JOINED: u8 = 4;
pub(super) const GENERATION: u64 = 1;

pub(super) struct Barrier<const N: usize> {
    phase: AtomicU8,
    bsp: AtomicUsize,
    root: AtomicU64,
    window: AtomicU64,
    direct: AtomicU64,
    owner: [AtomicU32; N],
    queues: [Queue; N],
}

impl<const N: usize> Barrier<N> {
    pub(super) const fn new() -> Self {
        Self {
            phase: AtomicU8::new(NEW),
            bsp: AtomicUsize::new(usize::MAX),
            root: AtomicU64::new(0),
            window: AtomicU64::new(0),
            direct: AtomicU64::new(0),
            owner: [const { AtomicU32::new(u32::MAX) }; N],
            queues: [const { Queue::new() }; N],
        }
    }

    /// The sole BSP supplies the original validated topology, including
    /// itself, and the addresses from the detached probe mapping.
    pub(super) fn publish(
        &self,
        ids: &[u32],
        bsp: usize,
        root: u64,
        window: u64,
        direct: u64,
    ) -> bool {
        if ids.len() > N
            || bsp >= ids.len()
            || root == 0
            || root & 4095 != 0
            || window == direct
            || [window, direct]
                .iter()
                .any(|&page| page < 0xffff_8000_0000_0000 || page & 4095 != 0)
            || ids
                .iter()
                .enumerate()
                .any(|(i, &id)| id >= 255 || ids[..i].contains(&id))
            || self
                .phase
                .compare_exchange(NEW, PREPARING, Ordering::Acquire, Ordering::Relaxed)
                .is_err()
        {
            return false;
        }
        self.bsp.store(bsp, Ordering::Relaxed);
        self.root.store(root, Ordering::Relaxed);
        self.window.store(window, Ordering::Relaxed);
        self.direct.store(direct, Ordering::Relaxed);
        for (slot, &id) in ids.iter().enumerate() {
            self.owner[slot].store(id, Ordering::Relaxed);
            if slot != bsp && !self.queues[slot].publish(slot, GENERATION) {
                self.phase.store(FAILED, Ordering::Release);
                return false;
            }
        }
        // Publish the BSP's paging writes and the complete target set together.
        self.phase.store(POSTED, Ordering::Release);
        true
    }

    pub(super) fn posted(&self) -> bool {
        self.phase.load(Ordering::Acquire) == POSTED
    }

    /// A peer executes the hardware operation itself, with no guard or
    /// borrowed boot record. Neither a claim nor timeout is a receipt.
    pub(super) fn serve(
        &self,
        slot: usize,
        lapic: u32,
        root: u64,
        invalidate: impl FnOnce(u64, u64) -> bool,
    ) -> bool {
        if !self.posted()
            || slot >= N
            || self.owner[slot].load(Ordering::Relaxed) != lapic
            || self.root.load(Ordering::Relaxed) != root
            || !self.queues[slot].claim(slot, GENERATION)
        {
            return false;
        }
        let window = self.window.load(Ordering::Relaxed);
        let direct = self.direct.load(Ordering::Relaxed);
        if !invalidate(window, direct) {
            self.fail();
            return false;
        }
        self.posted() && self.queues[slot].retire(slot, GENERATION)
    }

    /// A missing target can never be collapsed into a smaller successful
    /// cohort. An unclaimed row is cancellable, a claimed one stays charged.
    pub(super) fn fail(&self) {
        if self
            .phase
            .compare_exchange(POSTED, FAILED, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            for (slot, row) in self.queues.iter().enumerate() {
                row.cancel_unclaimed(slot, GENERATION);
            }
        }
    }

    fn acknowledgments(&self) -> usize {
        self.queues
            .iter()
            .enumerate()
            .filter(|(slot, row)| row.retired(*slot, GENERATION))
            .count()
    }

    /// Failure also ends the bounded wait, but can never pass seal.
    pub(super) fn wait_done(&self, aps: usize) -> bool {
        match self.phase.load(Ordering::Acquire) {
            POSTED => self.acknowledgments() == aps,
            FAILED => true,
            _ => false,
        }
    }

    /// Recover the firmware population independently of the descriptor
    /// registry. JOINED publishes exactly one retired row per secondary.
    /// This is a boot receipt, never authority to send to a live receiver.
    pub(super) fn sealed_population(&self, bsp: usize, lapic: u32, root: u64) -> Option<usize> {
        if self.phase.load(Ordering::Acquire) != JOINED
            || self.bsp.load(Ordering::Relaxed) != bsp
            || self.owner.get(bsp)?.load(Ordering::Relaxed) != lapic
            || self.root.load(Ordering::Relaxed) != root
        {
            return None;
        }
        Some(1 + self.acknowledgments())
    }

    /// The BSP sealed the entire firmware cohort against every exact
    /// retirement. No descriptor, caller-supplied command or dense AP ordinal
    /// can replace that immutable hardware identity.
    pub(super) fn sealed_peer(&self, slot: usize, root: u64) -> Option<u32> {
        if self.phase.load(Ordering::Acquire) != JOINED
            || self.root.load(Ordering::Relaxed) != root
            || self.bsp.load(Ordering::Relaxed) == slot
            || !self.queues.get(slot)?.retired(slot, GENERATION)
        {
            return None;
        }
        let id = self.owner[slot].load(Ordering::Relaxed);
        (id < u32::from(u8::MAX)).then_some(id)
    }

    pub(super) fn seal(&self, ids: &[u32], bsp: usize) -> Option<usize> {
        if !self.posted()
            || bsp != self.bsp.load(Ordering::Relaxed)
            || bsp >= ids.len()
            || ids.len() > N
            || self.owner.iter().enumerate().any(|(slot, owner)| {
                let expected = ids.get(slot).copied().unwrap_or(u32::MAX);
                let target = slot < ids.len() && slot != bsp;
                owner.load(Ordering::Relaxed) != expected
                    || self.queues[slot].retired(slot, GENERATION) != target
            })
        {
            return None;
        }
        let count = self.acknowledgments();
        self.phase
            .compare_exchange(POSTED, JOINED, Ordering::AcqRel, Ordering::Acquire)
            .ok()?;
        Some(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;

    const ROOT: u64 = 0x7000;
    const WINDOW: u64 = 0xffff_fe00_0000_0000;
    const ALIAS: u64 = 0xffff_8000_0032_1000;
    const IDS: [u32; 4] = [29, 41, 3, 77];
    const BSP: usize = 2;

    #[test]
    fn one_processor_has_no_remote_authority_and_no_targets() {
        let batch = Barrier::<8>::new();
        assert!(batch.publish(&[42], 0, ROOT, WINDOW, ALIAS));
        assert!(!batch.serve(0, 42, ROOT, |_, _| panic!("BSP is not a target")));
        assert!(batch.wait_done(0));
        assert_eq!(batch.seal(&[42], 0), Some(0));
        assert_eq!(batch.sealed_population(0, 42, ROOT), Some(1));
        assert_eq!(batch.sealed_peer(0, ROOT), None);
        assert_eq!(batch.sealed_peer(1, ROOT), None);
        assert_eq!(batch.seal(&[42], 0), None);
        assert!(!batch.publish(&[42], 0, ROOT, WINDOW, ALIAS));
    }

    #[test]
    fn every_exact_peer_must_finish_both_aliases_before_reuse() {
        let batch = Barrier::<8>::new();
        assert_eq!(batch.seal(&IDS, BSP), None);
        assert!(batch.publish(&IDS, BSP, ROOT, WINDOW, ALIAS));
        let count = Cell::new(0usize);
        for slot in [3, 1, 0] {
            assert!(!batch.wait_done(3));
            assert_eq!(batch.seal(&IDS, BSP), None);
            assert!(batch.serve(slot, IDS[slot], ROOT, |window, direct| {
                assert_eq!((window, direct), (WINDOW, ALIAS));
                assert_eq!(batch.seal(&IDS, BSP), None);
                count.set(count.get() + 1);
                true
            }));
            assert!(!batch.serve(slot, IDS[slot], ROOT, |_, _| panic!("duplicate")));
        }
        assert_eq!(count.get(), 3);
        assert!(batch.wait_done(3));
        assert_eq!(batch.seal(&IDS[..3], BSP), None);
        assert_eq!(batch.seal(&IDS, 1), None);
        assert_eq!(batch.seal(&[29, 41, 3, 76], BSP), None);
        // Even an individually retired row needs a sealed cohort.
        assert_eq!(batch.sealed_peer(1, ROOT), None);
        assert_eq!(batch.seal(&IDS, BSP), Some(3));
        for slot in [0, 1, 3] {
            assert_eq!(batch.sealed_peer(slot, ROOT), Some(IDS[slot]));
        }
        for slot in [BSP, IDS.len(), usize::MAX] {
            assert_eq!(batch.sealed_peer(slot, ROOT), None);
        }
        assert_eq!(batch.sealed_peer(1, ROOT + 0x1000), None);
        assert!(!batch.publish(&IDS, BSP, ROOT, WINDOW, ALIAS));
    }

    #[test]
    fn early_foreign_duplicate_and_wrong_root_requests_are_refused() {
        let batch = Barrier::<8>::new();
        let denied = |_, _| panic!("invalid target executed");
        assert!(!batch.serve(1, IDS[1], ROOT, denied));
        assert!(batch.publish(&IDS, BSP, ROOT, WINDOW, ALIAS));
        for (slot, id, root) in [
            (1, IDS[3], ROOT),
            (BSP, IDS[BSP], ROOT),
            (1, IDS[1], ROOT + 4096),
            (4, 0, ROOT),
            (usize::MAX, 1, ROOT),
        ] {
            assert!(!batch.serve(slot, id, root, denied));
        }
        assert!(!batch.queues[1].claim(1, GENERATION + 1));
        assert!(batch.serve(1, IDS[1], ROOT, |_, _| true));
        assert!(!batch.wait_done(3));
        batch.fail();
        assert_eq!(batch.seal(&IDS, BSP), None);
        assert!(!batch.serve(3, IDS[3], ROOT, denied));
        assert!(!batch.publish(&IDS, BSP, ROOT, WINDOW, ALIAS));
    }

    #[test]
    fn missing_or_failed_local_operation_keeps_release_closed() {
        let batch = Barrier::<2>::new();
        assert!(batch.publish(&IDS[..2], 0, ROOT, WINDOW, ALIAS));
        assert!(!batch.serve(1, IDS[1], ROOT, |_, _| false));
        assert!(!batch.posted());
        assert!(!batch.queues[1].retired(1, GENERATION));
        assert_eq!(batch.seal(&IDS[..2], 0), None);
        let late = Barrier::<2>::new();
        assert!(late.publish(&IDS[..2], 0, ROOT, WINDOW, ALIAS));
        assert!(!late.serve(1, IDS[1], ROOT, |_, _| {
            late.fail();
            true
        }));
        assert_eq!(late.seal(&IDS[..2], 0), None);
        assert!(!late.queues[1].retired(1, GENERATION));
    }

    #[test]
    fn timeout_during_a_claim_keeps_the_entire_batch_unreusable() {
        use std::sync::Barrier as Rendezvous;
        let batch = Barrier::<4>::new();
        let claimed = Rendezvous::new(2);
        let timed_out = Rendezvous::new(2);
        assert!(!batch.wait_done(0));
        assert!(batch.publish(&IDS, BSP, ROOT, WINDOW, ALIAS));
        std::thread::scope(|scope| {
            let peer = scope.spawn(|| {
                batch.serve(0, IDS[0], ROOT, |window, direct| {
                    claimed.wait();
                    timed_out.wait();
                    (window, direct) == (WINDOW, ALIAS)
                })
            });
            claimed.wait();
            assert!(batch.queues[0].running(0, GENERATION));
            assert!(batch.serve(3, IDS[3], ROOT, |_, _| true));
            assert!(!batch.wait_done(3));
            batch.fail();
            timed_out.wait();
            assert!(!peer.join().unwrap());
        });
        assert!(batch.wait_done(3));
        assert!(batch.queues[0].running(0, GENERATION));
        assert!(batch.queues[3].retired(3, GENERATION));
        assert!(!batch.serve(1, IDS[1], ROOT, |_, _| panic!("late grant")));
        assert_eq!(batch.seal(&IDS, BSP), None);
        assert_eq!(batch.sealed_population(BSP, IDS[BSP], ROOT), None);
        assert!(!batch.publish(&IDS, BSP, ROOT, WINDOW, ALIAS));
    }

    #[test]
    fn scheduler_population_requires_the_sealed_bootstrap_identity_and_root() {
        for (bsp, &bootstrap_id) in IDS.iter().enumerate() {
            let batch = Barrier::<8>::new();
            let population = || batch.sealed_population(bsp, bootstrap_id, ROOT);
            assert_eq!(population(), None);
            assert!(batch.publish(&IDS, bsp, ROOT, WINDOW, ALIAS));
            for (slot, &lapic) in IDS.iter().enumerate() {
                if slot != bsp {
                    assert!(batch.serve(slot, lapic, ROOT, |_, _| true));
                }
            }
            // Retired rows alone do not attest the BSP's final inspection.
            assert_eq!(population(), None);
            assert_eq!(batch.seal(&IDS, bsp), Some(IDS.len() - 1));
            let other = (bsp + 1) % IDS.len();
            assert_eq!(batch.sealed_population(other, IDS[other], ROOT), None);
            assert_eq!(batch.sealed_population(bsp, IDS[other], ROOT), None);
            assert_eq!(
                batch.sealed_population(bsp, bootstrap_id, ROOT + 4096),
                None
            );
            assert_eq!(
                batch.sealed_population(usize::MAX, bootstrap_id, ROOT),
                None
            );
            assert_eq!(population(), Some(IDS.len()));
        }
    }

    #[test]
    fn bad_cohort_and_aliased_or_unaligned_requests_never_publish() {
        let batch = Barrier::<4>::new();
        for (ids, bsp) in [
            (&[][..], 0),
            (&[3, 4, 3][..], 0),
            (&[255][..], 0),
            (&[3, 4, 5, 6, 7][..], 0),
            (&IDS[..], 4),
        ] {
            assert!(!batch.publish(ids, bsp, ROOT, WINDOW, ALIAS));
        }
        for (root, window, direct) in [
            (ROOT, WINDOW, WINDOW),
            (ROOT, WINDOW + 1, ALIAS),
            (ROOT, WINDOW, ALIAS + 1),
            (0, WINDOW, ALIAS),
            (ROOT + 1, WINDOW, ALIAS),
            (ROOT, WINDOW, 0),
        ] {
            assert!(!batch.publish(&IDS, BSP, root, window, direct));
        }
        assert!(!batch.posted());
    }
}
