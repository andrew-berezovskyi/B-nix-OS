//! IRQ-serialized transactions over ordinary root reservation bookkeeping.
//!
//! The registry owns no Task, root pointer, allocator, or scheduler grant.
//! Every guard protects one bounded ledger operation and is released before
//! executing a Task, activating a root, reclaiming frames, or entering a
//! callback or I/O path. The enclosing ordinary scheduler still owns all
//! process admission and execution on the verified BSP.

use super::root_ledger::{Admission, Error, ExecutionPin, Reservation, Retirement, RootLedger};
use crate::arch::irq_lock::IrqLock;

pub(super) struct RootRegistry<Identity, Cpu, const N: usize> {
    ledger: IrqLock<RootLedger<Identity, Cpu, N>>,
}

impl<Identity: Copy + Eq + Send, Cpu: Copy + Eq + Send, const N: usize>
    RootRegistry<Identity, Cpu, N>
{
    pub(super) const fn new() -> Self {
        Self {
            ledger: IrqLock::new(RootLedger::new()),
        }
    }

    fn transact<T>(&self, operation: impl FnOnce(&mut RootLedger<Identity, Cpu, N>) -> T) -> T {
        // Only the fixed bookkeeping methods below enter this leaf lock.
        // Neither the guard nor a borrow of its contents may escape.
        loop {
            if let Some(mut ledger) = self.ledger.try_lock() {
                return operation(&mut ledger);
            }
            core::hint::spin_loop();
        }
    }

    pub(super) fn validate_unpublished(&self, root: Reservation<Identity>) -> Result<(), Error> {
        self.transact(|ledger| ledger.validate_unpublished(root))
    }

    pub(super) fn begin_admission(
        &self,
        slot: usize,
        root: Reservation<Identity>,
    ) -> Result<Admission<Identity>, Error> {
        self.transact(|ledger| ledger.begin_admission(slot, root))
    }

    pub(super) fn verify_admission(&self, admission: &Admission<Identity>) -> Result<(), Error> {
        self.transact(|ledger| ledger.verify_admission(admission))
    }

    pub(super) fn commit_admission(&self, admission: Admission<Identity>) -> Result<(), Error> {
        self.transact(|ledger| ledger.commit_admission(admission))
    }

    pub(super) fn abort_admission(&self, admission: Admission<Identity>) -> Result<(), Error> {
        self.transact(|ledger| ledger.abort_admission(admission))
    }

    pub(super) fn verify(&self, slot: usize, root: Reservation<Identity>) -> Result<(), Error> {
        self.transact(|ledger| ledger.verify(slot, root))
    }

    pub(super) fn pin(
        &self,
        slot: usize,
        root: Reservation<Identity>,
        cpu: Cpu,
        generation: u64,
    ) -> Result<ExecutionPin<Identity, Cpu>, Error> {
        self.transact(|ledger| ledger.pin(slot, root, cpu, generation))
    }

    pub(super) fn unpin(&self, pin: ExecutionPin<Identity, Cpu>, cpu: Cpu) -> Result<(), Error> {
        self.transact(|ledger| ledger.unpin(pin, cpu))
    }

    pub(super) fn begin_retirement(
        &self,
        slot: usize,
        root: Reservation<Identity>,
    ) -> Result<Retirement<Identity>, Error> {
        self.transact(|ledger| ledger.begin_retirement(slot, root))
    }

    pub(super) fn commit_retirement(&self, retirement: Retirement<Identity>) -> Result<(), Error> {
        self.transact(|ledger| ledger.commit_retirement(retirement))
    }

    pub(super) fn is_empty(&self) -> bool {
        self.transact(|ledger| ledger.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arch::irq_lock::test_interrupts_enabled;
    use std::sync::Barrier;

    type Identity = (u64, u64);

    fn root(physical: u64, lifetime: u64, frames: usize) -> Reservation<Identity> {
        Reservation::new((physical, lifetime), physical, frames)
    }

    #[test]
    fn contending_registry_handles_restore_local_if_and_keep_tokens_outside_the_lock() {
        let registry = RootRegistry::<_, usize, 2>::new();
        let first = root(0x1000, 1, 7);
        let admission = registry.begin_admission(0, first).unwrap();
        registry.commit_admission(admission).unwrap();
        let held = registry.ledger.try_lock().unwrap();
        assert!(!test_interrupts_enabled());
        let attempted = Barrier::new(2);
        std::thread::scope(|scope| {
            let peer = scope.spawn(|| {
                assert!(test_interrupts_enabled());
                assert!(registry.ledger.try_lock().is_none());
                assert!(test_interrupts_enabled());
                attempted.wait();
                let pin = registry.pin(0, first, 0, 1).unwrap();
                assert!(test_interrupts_enabled());
                assert!(registry.ledger.try_lock().is_some());
                assert_eq!(registry.begin_retirement(0, first), Err(Error::Pinned));
                registry.unpin(pin, 0).unwrap();
                let retirement = registry.begin_retirement(0, first).unwrap();
                assert!(test_interrupts_enabled());
                assert!(registry.ledger.try_lock().is_some());
                assert_eq!(registry.verify(0, first), Err(Error::Closing));
                registry.commit_retirement(retirement).unwrap();
                assert!(test_interrupts_enabled());
            });
            attempted.wait();
            assert!(!test_interrupts_enabled());
            drop(held);
            assert!(test_interrupts_enabled());
            peer.join().unwrap();
        });
        assert!(registry.is_empty());
        assert!(test_interrupts_enabled());
    }

    #[test]
    fn separate_reservations_progress_concurrently_and_close_before_physical_reuse() {
        let registry = RootRegistry::<_, usize, 2>::new();
        let phase = Barrier::new(2);
        std::thread::scope(|scope| {
            for slot in 0..2 {
                let registry = &registry;
                let phase = &phase;
                scope.spawn(move || {
                    let physical = (slot as u64 + 1) * 0x1000;
                    for generation in 1..=64 {
                        let initial = root(physical, generation, 8);
                        let reused = root(physical, generation + 64, 9);
                        registry.validate_unpublished(initial).unwrap();
                        let admission = registry.begin_admission(slot, initial).unwrap();
                        registry.verify_admission(&admission).unwrap();
                        assert!(test_interrupts_enabled());
                        phase.wait();
                        assert_eq!(registry.verify(slot, initial), Err(Error::Pending));
                        registry.commit_admission(admission).unwrap();
                        let pin = registry.pin(slot, initial, slot, generation).unwrap();
                        assert!(test_interrupts_enabled());
                        phase.wait();
                        assert!(matches!(
                            registry.pin(slot, initial, slot, generation),
                            Err(Error::Pinned)
                        ));
                        registry.unpin(pin, slot).unwrap();
                        let retirement = registry.begin_retirement(slot, initial).unwrap();
                        assert!(test_interrupts_enabled());
                        assert_eq!(registry.begin_admission(slot, reused), Err(Error::Occupied));
                        phase.wait();
                        assert_eq!(registry.verify(slot, initial), Err(Error::Closing));
                        registry.commit_retirement(retirement).unwrap();
                        let admission = registry.begin_admission(slot, reused).unwrap();
                        assert_eq!(registry.verify(slot, initial), Err(Error::Mismatch));
                        registry.verify_admission(&admission).unwrap();
                        registry.abort_admission(admission).unwrap();
                        assert!(test_interrupts_enabled());
                        phase.wait();
                    }
                });
            }
        });
        assert!(registry.is_empty());
    }
}
