//! IRQ-serialized transactions over ordinary root reservation bookkeeping.
//!
//! The registry owns no Task, root pointer, allocator, or scheduler grant.
//! Every guard protects one bounded ledger operation and is released before
//! executing a Task, activating a root, reclaiming frames, or entering a
//! callback or I/O path. The enclosing ordinary scheduler still owns all
//! process admission and execution on the verified BSP.

use super::root_ledger::{
    Admission, Error, ExecutionPin, Reservation, Retirement, RootLedger, Withdrawn,
};
use crate::arch::irq_lock::IrqLock;

/// A typed loan into the actual live table, not another task record.
/// Moving the record out of its Option is never part of dispatch.
#[must_use]
pub(super) struct Assigned<'a, Record, Identity, Cpu> {
    pub(super) record: &'a mut Record,
    pub(super) pin: ExecutionPin<Identity, Cpu>,
}

/// Exact detached record. Its slot remains charged and closed until the
/// caller completes counted retirement using this consuming token.
#[must_use]
pub(super) struct Detached<Record, Identity> {
    pub(super) record: Record,
    pub(super) reservation: Reservation<Identity>,
    pub(super) retirement: Retirement<Identity>,
}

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

    /// Borrow only the selected slot. The scheduler supplies its canonical
    /// index; the ledger independently requires the exact root at that index.
    /// The inspection runs before pinning and outside the leaf lock.
    pub(super) fn assign<'a, Record>(
        &self,
        entry: &'a mut Option<Record>,
        slot: usize,
        cpu: Cpu,
        generation: u64,
        inspect: impl FnOnce(&Record) -> Reservation<Identity>,
    ) -> Result<Assigned<'a, Record, Identity, Cpu>, Error> {
        if slot >= N {
            return Err(Error::InvalidSlot);
        }
        let record = entry.as_mut().ok_or(Error::Missing)?;
        let root = inspect(record);
        let pin = self.pin(slot, root, cpu, generation)?;
        Ok(Assigned { record, pin })
    }

    /// Borrow only the canonical retiring slot, as for assignment. The exact
    /// ledger reservation must match that index before taking its record.
    /// A rejected close leaves the entry intact and never borrows its peers.
    pub(super) fn detach<Record>(
        &self,
        entry: &mut Option<Record>,
        slot: usize,
        inspect: impl FnOnce(&Record) -> Reservation<Identity>,
    ) -> Result<Detached<Record, Identity>, Error> {
        if slot >= N {
            return Err(Error::InvalidSlot);
        }
        let reservation = inspect(entry.as_ref().ok_or(Error::Missing)?);
        let retirement = self.begin_retirement(slot, reservation)?;
        let record = entry.take().expect("exclusive occupied slot preflight");
        Ok(Detached {
            record,
            reservation,
            retirement,
        })
    }

    fn pin(
        &self,
        slot: usize,
        root: Reservation<Identity>,
        cpu: Cpu,
        generation: u64,
    ) -> Result<ExecutionPin<Identity, Cpu>, Error> {
        self.transact(|ledger| ledger.pin(slot, root, cpu, generation))
    }

    /// Check the actual restored Task outside the IRQ leaf, then consume the
    /// exact slot, scheduler generation and registered CPU in one transaction.
    /// Refusal is fail-closed: losing an unverified token never clears its pin.
    pub(super) fn withdraw(
        &self,
        pin: ExecutionPin<Identity, Cpu>,
        cpu: Cpu,
        slot: usize,
        generation: u64,
        inactive: impl FnOnce() -> Option<Reservation<Identity>>,
    ) -> Result<Withdrawn<Identity, Cpu>, Error> {
        let root = inactive().ok_or(Error::ActiveRoot)?;
        self.transact(|ledger| ledger.withdraw(pin, cpu, slot, generation, root))
    }

    pub(super) fn consume_return(
        &self,
        receipt: Withdrawn<Identity, Cpu>,
        cpu: Cpu,
        generation: u64,
        reservation: Reservation<Identity>,
    ) -> Result<usize, Error> {
        self.transact(|ledger| ledger.consume_return(receipt, cpu, generation, reservation))
    }

    fn begin_retirement(
        &self,
        slot: usize,
        root: Reservation<Identity>,
    ) -> Result<Retirement<Identity>, Error> {
        self.transact(|ledger| ledger.begin_retirement(slot, root))
    }

    pub(super) fn commit_retirement(&self, retirement: Retirement<Identity>) -> Result<(), Error> {
        self.transact(|ledger| ledger.commit_retirement(retirement))
    }

    /// The scheduler holds exclusive lifecycle access throughout shutdown.
    /// Inspect roots outside the ledger guard and retain only value receipts.
    pub(super) fn verify_shutdown<Record>(
        &mut self,
        table: &[Option<Record>; N],
        inspect: impl Fn(&Record) -> Option<Reservation<Identity>>,
    ) -> Result<(), Error> {
        let mut live = [None; N];
        for (slot, record) in table.iter().enumerate() {
            if let Some(record) = record {
                live[slot] = Some(inspect(record).ok_or(Error::ActiveRoot)?);
            }
        }
        self.transact(|ledger| ledger.verify_shutdown(&live))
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
    fn shutdown_requires_every_slot_idle_and_exact_before_any_detach() {
        let mut registry = RootRegistry::<_, usize, 2>::new();
        let a = root(0x1000, 1, 7);
        let b = root(0x2000, 2, 8);
        let table = [Some(a), Some(b)];
        let inspect = |r: &Reservation<Identity>| Some(*r);
        let admission = registry.begin_admission(0, a).unwrap();
        registry.commit_admission(admission).unwrap();
        assert_eq!(
            registry.verify_shutdown(&table, inspect),
            Err(Error::Missing)
        );
        let admission = registry.begin_admission(1, b).unwrap();
        assert_eq!(
            registry.verify_shutdown(&table, inspect),
            Err(Error::Pending)
        );
        registry.commit_admission(admission).unwrap();
        assert_eq!(
            registry.verify_shutdown(&[Some(a), None], inspect),
            Err(Error::Inconsistent)
        );
        assert_eq!(
            registry.verify_shutdown(&[Some(b), Some(a)], inspect),
            Err(Error::Mismatch)
        );
        assert_eq!(
            registry.verify_shutdown(&table, |r| (*r != b).then_some(*r)),
            Err(Error::ActiveRoot)
        );
        assert_eq!(
            registry.verify_shutdown(&[Some(a), Some(root(0x2000, 2, 9))], inspect),
            Err(Error::Mismatch)
        );
        registry.verify_shutdown(&table, inspect).unwrap();
        let pin = registry.pin(1, b, 1, 12).unwrap();
        assert_eq!(
            registry.verify_shutdown(&table, inspect),
            Err(Error::Pinned)
        );
        let receipt = registry.withdraw(pin, 1, 1, 12, || Some(b)).unwrap();
        assert_eq!(
            registry.verify_shutdown(&table, inspect),
            Err(Error::PendingReturn)
        );
        registry.consume_return(receipt, 1, 12, b).unwrap();
        registry.verify_shutdown(&table, inspect).unwrap();
        let retirement = registry.begin_retirement(1, b).unwrap();
        assert_eq!(
            registry.verify_shutdown(&table, inspect),
            Err(Error::Closing)
        );
        registry.commit_retirement(retirement).unwrap();
        registry.verify_shutdown(&[Some(a), None], inspect).unwrap();
    }

    #[test]
    fn retained_return_denies_early_close_reassignment_and_mismatched_consumers() {
        let first = root(0x1000, 1, 7);
        for (cpu, stamp, observed, error) in [
            (1, 21, first, Error::StalePin),
            (0, 22, first, Error::StalePin),
            (0, 21, root(0x1000, 2, 7), Error::Mismatch),
            (0, 21, root(0x2000, 1, 7), Error::Mismatch),
            (0, 21, root(0x1000, 1, 8), Error::Mismatch),
        ] {
            let registry = RootRegistry::<_, usize, 1>::new();
            let admission = registry.begin_admission(0, first).unwrap();
            registry.commit_admission(admission).unwrap();
            let pin = registry.pin(0, first, 0, 21).unwrap();
            let receipt = registry.withdraw(pin, 0, 0, 21, || Some(first)).unwrap();
            assert_eq!(receipt.slot(), 0);
            assert_eq!(
                registry.consume_return(receipt, cpu, stamp, observed),
                Err(error)
            );
            assert_eq!(registry.verify(0, first), Err(Error::PendingReturn));
            assert!(matches!(
                registry.pin(0, first, 2, 22),
                Err(Error::PendingReturn)
            ));
            assert!(matches!(
                registry.begin_retirement(0, first),
                Err(Error::PendingReturn)
            ));
            assert!(!registry.is_empty());
        }
    }

    #[test]
    fn missing_or_unrelated_inactivity_and_foreign_completions_keep_the_charge() {
        let first = root(0x1000, 1, 7);
        for (observed, cpu, index, stamp, expected) in [
            (None, 2, 0, 11, Error::ActiveRoot),
            (Some(root(0x1000, 2, 7)), 2, 0, 11, Error::Mismatch),
            (Some(root(0x1000, 1, 6)), 2, 0, 11, Error::Mismatch),
            (Some(first), 3, 0, 11, Error::StalePin),
            (Some(first), 2, 1, 11, Error::StalePin),
            (Some(first), 2, 0, 10, Error::StalePin),
        ] {
            let registry = RootRegistry::<_, usize, 2>::new();
            let admission = registry.begin_admission(0, first).unwrap();
            registry.commit_admission(admission).unwrap();
            let pin = registry.pin(0, first, 2, 11).unwrap();
            assert_eq!(
                registry.withdraw(pin, cpu, index, stamp, || {
                    assert!(test_interrupts_enabled());
                    assert!(registry.ledger.try_lock().is_some());
                    observed
                }),
                Err(expected)
            );
            assert!(matches!(registry.pin(0, first, 3, 12), Err(Error::Pinned)));
            assert!(matches!(
                registry.begin_retirement(0, first),
                Err(Error::Pinned)
            ));
            assert!(!registry.is_empty());
        }
    }

    #[test]
    fn pinned_record_cannot_be_removed_before_exact_execution_withdrawal() {
        let registry = RootRegistry::<_, usize, 1>::new();
        let first = root(0x1000, 1, 7);
        let admission = registry.begin_admission(0, first).unwrap();
        let mut table = [Some((first, 0))];
        assert!(matches!(
            registry.assign(&mut table[0], 0, 0, 1, |entry| entry.0),
            Err(Error::Pending)
        ));
        registry.commit_admission(admission).unwrap();
        let inspect = |entry: &(Reservation<Identity>, usize)| {
            assert!(test_interrupts_enabled());
            assert!(registry.ledger.try_lock().is_some());
            entry.0
        };
        let pin = {
            let assigned = registry.assign(&mut table[0], 0, 0, 1, inspect).unwrap();
            assert!(registry.ledger.try_lock().is_some());
            assigned.record.1 += 1;
            assigned.pin
        };
        assert!(matches!(
            registry.detach(&mut table[0], 0, inspect),
            Err(Error::Pinned)
        ));
        assert_eq!(table, [Some((first, 1))]);
        let receipt = registry.withdraw(pin, 0, 0, 1, || Some(first)).unwrap();
        assert_eq!(registry.consume_return(receipt, 0, 1, first), Ok(0));
        assert!(matches!(
            registry.assign(&mut table[0], 0, 0, 1, inspect),
            Err(Error::StalePin)
        ));
        let detached = registry.detach(&mut table[0], 0, inspect).unwrap();
        assert_eq!(detached.record, (first, 1));
        assert_eq!(detached.reservation, first);
        assert_eq!(table, [None]);
        assert!(!registry.is_empty());
        assert_eq!(registry.verify(0, first), Err(Error::Closing));
        assert!(matches!(
            registry.begin_admission(0, first),
            Err(Error::Occupied)
        ));
        registry.commit_retirement(detached.retirement).unwrap();
        assert!(registry.is_empty());
    }

    #[test]
    fn wrong_slot_or_replaced_root_cannot_take_another_records_authority() {
        let registry = RootRegistry::<_, usize, 2>::new();
        let first = root(0x1000, 1, 7);
        let second = root(0x1000, 2, 7);
        let first_admission = registry.begin_admission(0, first).unwrap();
        registry.commit_admission(first_admission).unwrap();
        let mut table = [Some(second), None];
        assert!(matches!(
            registry.assign(&mut table[0], 0, 0, 1, |entry| *entry),
            Err(Error::Mismatch)
        ));
        assert!(matches!(
            registry.detach(&mut table[0], 0, |entry| *entry),
            Err(Error::Mismatch)
        ));
        assert!(matches!(
            registry.detach(&mut table[1], 1, |entry| *entry),
            Err(Error::Missing)
        ));
        assert!(matches!(
            registry.assign(&mut table[0], 2, 0, 1, |entry| *entry),
            Err(Error::InvalidSlot)
        ));
        assert!(matches!(
            registry.detach(&mut table[0], usize::MAX, |_| panic!(
                "invalid slot inspected a record"
            )),
            Err(Error::InvalidSlot)
        ));
        assert_eq!(table, [Some(second), None]);
        registry.verify(0, first).unwrap();
        table[0] = Some(first);
        let old = registry.detach(&mut table[0], 0, |entry| *entry).unwrap();
        assert_eq!(old.record, first);
        registry.commit_retirement(old.retirement).unwrap();

        let admission = registry.begin_admission(0, second).unwrap();
        table[0] = Some(second);
        registry.commit_admission(admission).unwrap();
        let mut prior_lifetime = Some(old.record);
        assert!(matches!(
            registry.detach(&mut prior_lifetime, 0, |entry| *entry),
            Err(Error::Mismatch)
        ));
        assert_eq!(prior_lifetime, Some(first));
        registry.verify(0, second).unwrap();
        let assigned = registry
            .assign(&mut table[0], 0, 0, 1, |entry| *entry)
            .unwrap();
        assert_eq!(*assigned.record, second);
        let receipt = registry
            .withdraw(assigned.pin, 0, 0, 1, || Some(second))
            .unwrap();
        assert_eq!(registry.consume_return(receipt, 0, 1, second), Ok(0));
        let new = registry.detach(&mut table[0], 0, |entry| *entry).unwrap();
        registry.commit_retirement(new.retirement).unwrap();
        assert!(registry.is_empty());
    }

    #[test]
    fn retiring_one_record_preserves_the_peers_exact_live_task_loan() {
        let registry = RootRegistry::<_, usize, 2>::new();
        let active = root(0x1000, 11, 7);
        let closing = root(0x2000, 12, 9);
        for (slot, root) in [active, closing].into_iter().enumerate() {
            let admission = registry.begin_admission(slot, root).unwrap();
            registry.commit_admission(admission).unwrap();
        }
        let mut table = [Some((active, 0)), Some((closing, 0))];
        let [peer, target] = &mut table;
        let inspect = |entry: &(Reservation<Identity>, usize)| {
            assert!(test_interrupts_enabled());
            assert!(registry.ledger.try_lock().is_some());
            entry.0
        };
        let running = registry.assign(peer, 0, 3, 41, inspect).unwrap();
        running.record.1 += 1;
        // Valid physical identity at a different canonical slot cannot
        // displace the borrowed peer, even though that peer is still pinned.
        assert!(matches!(
            registry.detach(target, 0, inspect),
            Err(Error::Mismatch)
        ));
        assert_eq!(*target, Some((closing, 0)));
        let slice = registry.assign(target, 1, 5, 42, inspect).unwrap();
        slice.record.1 += 1;
        let receipt = registry
            .withdraw(slice.pin, 5, 1, 42, || Some(closing))
            .unwrap();
        assert!(matches!(
            registry.detach(target, 1, inspect),
            Err(Error::PendingReturn)
        ));
        assert_eq!(registry.consume_return(receipt, 5, 42, closing), Ok(1));
        assert!(matches!(
            registry.assign(target, 1, 5, 42, inspect),
            Err(Error::StalePin)
        ));
        assert_eq!(*target, Some((closing, 1)));

        let detached = registry.detach(target, 1, inspect).unwrap();
        assert_eq!(detached.record, (closing, 1));
        assert!(target.is_none());
        assert_eq!(registry.verify(1, closing), Err(Error::Closing));
        assert_eq!(
            registry.validate_unpublished(closing),
            Err(Error::Duplicate)
        );
        assert!(registry.ledger.try_lock().is_some());
        registry.commit_retirement(detached.retirement).unwrap();
        assert_eq!(registry.validate_unpublished(closing), Ok(()));
        assert_eq!(registry.validate_unpublished(active), Err(Error::Duplicate));

        // Use the actual mutable peer loan *after* unrelated retirement.
        // An exclusive borrow of the whole live table cannot meet this test.
        running.record.1 += 1;
        assert_eq!(*running.record, (active, 2));
        let receipt = registry
            .withdraw(running.pin, 3, 0, 41, || Some(running.record.0))
            .unwrap();
        assert_eq!(registry.consume_return(receipt, 3, 41, active), Ok(0));
        assert_eq!(table, [Some((active, 2)), None]);
        let last = registry.detach(&mut table[0], 0, inspect).unwrap();
        assert_eq!(last.record, (active, 2));
        assert_eq!(last.reservation.frames + detached.reservation.frames, 16);
        registry.commit_retirement(last.retirement).unwrap();
        assert!(registry.is_empty());
        assert!(test_interrupts_enabled());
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
                let receipt = registry.withdraw(pin, 0, 0, 1, || Some(first)).unwrap();
                assert_eq!(registry.consume_return(receipt, 0, 1, first), Ok(0));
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
    fn assigning_one_selected_slot_leaves_unrelated_records_independently_borrowable() {
        let registry = RootRegistry::<_, usize, 2>::new();
        let primary = root(0x1000, 1, 7);
        let other = root(0x2000, 2, 6);
        for (index, root) in [primary, other].into_iter().enumerate() {
            let admission = registry.begin_admission(index, root).unwrap();
            registry.commit_admission(admission).unwrap();
        }
        let mut table = [Some((primary, 1)), Some((other, 2))];
        let [peer, selected] = table.get_disjoint_mut([1, 0]).unwrap();
        assert!(matches!(
            registry.assign(selected, 1, 0, 1, |record| record.0),
            Err(Error::Mismatch)
        ));
        let assigned = registry
            .assign(selected, 0, 0, 1, |record| record.0)
            .unwrap();
        // Both loans are statically disjoint; no scheduler authority or
        // second task loan is needed to mutate the peer's local bookkeeping.
        peer.as_mut().unwrap().1 += 1;
        assert_eq!(*assigned.record, (primary, 1));
        assert!(registry.ledger.try_lock().is_some());
        let receipt = registry
            .withdraw(assigned.pin, 0, 0, 1, || Some(primary))
            .unwrap();
        assert_eq!(registry.consume_return(receipt, 0, 1, primary), Ok(0));
        assert_eq!(table, [Some((primary, 1)), Some((other, 3))]);
        for (index, entry) in table.iter_mut().enumerate() {
            let detached = registry.detach(entry, index, |record| record.0).unwrap();
            registry.commit_retirement(detached.retirement).unwrap();
        }
        assert!(registry.is_empty());
    }

    #[test]
    fn simultaneous_cpu_pins_exclude_only_their_exact_slot_and_physical_owner() {
        let registry = RootRegistry::<_, usize, 3>::new();
        let first = root(0x1000, 1, 7);
        let second = root(0x2000, 2, 8);
        let spare = root(0x3000, 3, 4);
        for (slot, root) in [first, second, spare].into_iter().enumerate() {
            let admission = registry.begin_admission(slot, root).unwrap();
            registry.commit_admission(admission).unwrap();
        }

        // Keep CPU 2's grant charged for the whole peer scope. This makes
        // simultaneous ownership deterministic without a scheduling delay.
        let initial = registry.pin(0, first, 2, 11).unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let other = registry.pin(1, second, 5, 12).unwrap();
                assert!(test_interrupts_enabled());
                assert!(registry.ledger.try_lock().is_some());
                for cpu in [2, 5] {
                    assert!(matches!(
                        registry.pin(2, spare, cpu, 13),
                        Err(Error::Pinned)
                    ));
                }
                for (slot, reservation) in [(0, first), (1, second)] {
                    assert!(matches!(
                        registry.pin(slot, reservation, 7, 13),
                        Err(Error::Pinned)
                    ));
                    assert!(matches!(
                        registry.begin_retirement(slot, reservation),
                        Err(Error::Pinned)
                    ));
                }
                let receipt = registry.withdraw(other, 5, 1, 12, || Some(second)).unwrap();
                assert!(matches!(
                    registry.pin(1, second, 7, 13),
                    Err(Error::PendingReturn)
                ));
                assert_eq!(registry.consume_return(receipt, 5, 12, second), Ok(1));
                assert!(matches!(
                    registry.pin(1, second, 7, 12),
                    Err(Error::StalePin)
                ));
                assert!(matches!(registry.pin(1, second, 2, 13), Err(Error::Pinned)));
                // Previous denials spent neither the generation nor CPU 5.
                let next = registry.pin(1, second, 5, 13).unwrap();
                let proof = registry.withdraw(next, 5, 1, 13, || Some(second)).unwrap();
                assert_eq!(registry.consume_return(proof, 5, 13, second), Ok(1));
                assert!(test_interrupts_enabled());
            });
        });
        assert!(matches!(
            registry.begin_retirement(0, first),
            Err(Error::Pinned)
        ));
        let proof = registry
            .withdraw(initial, 2, 0, 11, || Some(first))
            .unwrap();
        assert_eq!(registry.consume_return(proof, 2, 11, first), Ok(0));
        assert!(matches!(
            registry.pin(0, first, 5, 11),
            Err(Error::StalePin)
        ));
        let moved = registry.pin(0, first, 5, 14).unwrap();
        let proof = registry.withdraw(moved, 5, 0, 14, || Some(first)).unwrap();
        assert_eq!(registry.consume_return(proof, 5, 14, first), Ok(0));
        for (slot, root) in [first, second, spare].into_iter().enumerate() {
            let retirement = registry.begin_retirement(slot, root).unwrap();
            registry.commit_retirement(retirement).unwrap();
        }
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
                        let receipt = registry
                            .withdraw(pin, slot, slot, generation, || Some(initial))
                            .unwrap();
                        assert_eq!(
                            registry.consume_return(receipt, slot, generation, initial),
                            Ok(slot)
                        );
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
