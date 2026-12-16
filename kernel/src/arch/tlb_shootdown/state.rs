//! Bounded supervisor ranges and a single-target shootdown acknowledgment slot.

use core::sync::atomic::{AtomicU64, Ordering};

const PAGE: u64 = 4096;
const MAX_PAGES: usize = 8;
const MAX_EPOCH: u64 = u64::MAX >> 3;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Range {
    first: u64,
    pages: usize,
}

impl Range {
    pub(super) fn new(first: u64, pages: usize) -> Option<Self> {
        if first < 0xffff_8000_0000_0000
            || !first.is_multiple_of(PAGE)
            || !(1..=MAX_PAGES).contains(&pages)
        {
            return None;
        }
        first.checked_add((pages as u64 * PAGE) - 1)?;
        Some(Self { first, pages })
    }

    pub(super) fn pages(&self) -> impl Iterator<Item = u64> + '_ {
        (0..self.pages).map(|index| self.first + index as u64 * PAGE)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Epoch(u64);

impl Epoch {
    pub(super) fn new(value: u64) -> Option<Self> {
        (1..=MAX_EPOCH).contains(&value).then_some(Self(value))
    }

    pub(super) fn previous(self) -> Option<Self> {
        Self::new(self.0 - 1)
    }

    fn state(self, phase: Phase) -> u64 {
        (self.0 << 3) | phase as u64
    }
}

#[derive(Clone, Copy)]
pub(super) enum Phase {
    Published = 1,
    Warm,
    Armed,
    Serviced,
    Ack,
    Failed,
}

pub(super) struct Slot(AtomicU64);

impl Slot {
    pub(super) const fn new() -> Self {
        Self(AtomicU64::new(0))
    }

    // Only the root owner may publish a request, after pinning both backings.
    pub(super) fn publish(&self, epoch: Epoch) -> bool {
        let previous = epoch.previous().map_or(0, |prior| prior.state(Phase::Ack));
        self.0
            .compare_exchange(
                previous,
                epoch.state(Phase::Published),
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }

    pub(super) fn at(&self, epoch: Epoch, phase: Phase) -> bool {
        self.0.load(Ordering::Acquire) == epoch.state(phase)
    }

    fn step(&self, epoch: Epoch, before: Phase, after: Phase) -> bool {
        self.0
            .compare_exchange(
                epoch.state(before),
                epoch.state(after),
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }

    pub(super) fn warm(&self, epoch: Epoch) -> bool {
        self.step(epoch, Phase::Published, Phase::Warm)
    }

    pub(super) fn arm(&self, epoch: Epoch) -> bool {
        self.step(epoch, Phase::Warm, Phase::Armed)
    }

    pub(super) fn service(&self, epoch: Epoch) -> bool {
        self.step(epoch, Phase::Armed, Phase::Serviced)
    }

    pub(super) fn fail(&self, epoch: Epoch) {
        for phase in [Phase::Published, Phase::Warm, Phase::Armed, Phase::Serviced] {
            if self.step(epoch, phase, Phase::Failed) {
                break;
            }
        }
    }

    pub(super) fn armed_epoch(&self) -> Option<Epoch> {
        let current = self.0.load(Ordering::Acquire);
        if current & 7 != Phase::Armed as u64 {
            return None;
        }
        Epoch::new(current >> 3)
    }

    // Called by the AP after its root and IF state are safe for reclamation.
    pub(super) fn acknowledge(&self, epoch: Epoch) -> bool {
        self.step(epoch, Phase::Serviced, Phase::Ack)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_bounded_aligned_supervisor_ranges() {
        assert!(Range::new(0xffff_7fff_ffff_f000, 1).is_none());
        assert!(Range::new(0xffff_8000_0000_0001, 1).is_none());
        assert!(Range::new(0xffff_8000_0000_0000, 0).is_none());
        assert!(Range::new(0xffff_8000_0000_0000, 9).is_none());
        assert!(Range::new(0xffff_ffff_ffff_f000, 2).is_none());
        assert_eq!(
            Range::new(0xffff_ffff_ffff_e000, 2)
                .unwrap()
                .pages()
                .collect::<Vec<_>>(),
            [0xffff_ffff_ffff_e000, 0xffff_ffff_ffff_f000]
        );
        assert!(Epoch::new(0).is_none());
        assert!(Epoch::new(MAX_EPOCH + 1).is_none());
    }

    #[test]
    fn exact_epoch_acks_cannot_be_replayed_or_advance_work() {
        let slot = Slot::new();
        let first = Epoch::new(1).unwrap();
        let next = Epoch::new(2).unwrap();
        assert!(!slot.publish(next));
        assert!(slot.publish(first));
        assert!(slot.at(first, Phase::Published));
        assert!(!slot.acknowledge(first));
        assert!(!slot.publish(next));
        assert!(slot.warm(first));
        assert!(slot.arm(first));
        assert_eq!(slot.armed_epoch(), Some(first));
        assert!(slot.service(first));
        assert!(slot.acknowledge(first));
        assert!(!slot.acknowledge(first));
        assert!(slot.publish(next));
        assert!(!slot.acknowledge(first));
        assert!(slot.at(next, Phase::Published));
        slot.fail(next);
        assert!(slot.at(next, Phase::Failed));
        assert!(!slot.acknowledge(next));
        assert!(!slot.publish(Epoch::new(3).unwrap()));
    }
}
