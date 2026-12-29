//! One active native context pointer per physical slot. The caller verifies
//! CPU identity, entry phase, IF and root scope. This table cannot grant entry
//! or make a foreign context borrow safe, even if another row is vacant.

use core::{
    ptr::{NonNull, null_mut},
    sync::atomic::{AtomicPtr, Ordering},
};

pub(super) struct ActiveSlots<T, const N: usize>([AtomicPtr<T>; N]);

/// A single-use, non-Send proof of the exact published local row and address.
/// The outer context guard keeps the pointed-to record borrowed throughout.
#[must_use]
pub(super) struct Published<'slots, T> {
    row: &'slots AtomicPtr<T>,
    pointer: NonNull<T>,
}

impl<T, const N: usize> ActiveSlots<T, N> {
    pub(super) const fn new() -> Self {
        Self([const { AtomicPtr::new(null_mut()) }; N])
    }

    /// Preflight and completion observations never reserve or clear a slot.
    /// The publication CAS remains the only transition out of idle.
    pub(super) fn vacant(&self, owner: usize) -> bool {
        self.0
            .get(owner)
            .is_some_and(|row| row.load(Ordering::Acquire).is_null())
    }

    /// Both coordinates are physical topology slots. A secondary's queue
    /// number or dense stack index may instead refer to the bootstrap row.
    /// Parking is a read-only check and does not reserve a future dispatch.
    pub(super) fn secondary_vacant(&self, slot: usize, bootstrap: usize) -> bool {
        bootstrap < N && slot != bootstrap && self.vacant(slot)
    }

    pub(super) fn publish(&self, owner: usize, pointer: NonNull<T>) -> Option<Published<'_, T>> {
        let row = self.0.get(owner)?;
        row.compare_exchange(
            null_mut(),
            pointer.as_ptr(),
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .ok()?;
        Some(Published { row, pointer })
    }

    pub(super) fn current(&self, owner: usize) -> Option<NonNull<T>> {
        NonNull::new(self.0.get(owner)?.load(Ordering::Acquire))
    }

    /// An absent or changed hardware owner cannot touch even its own row
    /// through a foreign grant. Refusal leaves the original pointer pinned.
    pub(super) fn withdraw(&self, observed: Option<usize>, proof: Published<'_, T>) -> bool {
        let Some(row) = observed.and_then(|slot| self.0.get(slot)) else {
            return false;
        };
        core::ptr::eq(row, proof.row)
            && row
                .compare_exchange(
                    proof.pointer.as_ptr(),
                    null_mut(),
                    Ordering::Release,
                    Ordering::Relaxed,
                )
                .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secondary_parking_observes_the_physical_row_until_exact_egress() {
        let slots = ActiveSlots::<u64, 4>::new();
        // Nonzero bootstrap: slot 0 is secondary queue 1; slot 3 uses
        // dense secondary record 2. Neither translation is a context index.
        let bsp = 2;
        assert!(!slots.secondary_vacant(bsp, bsp));
        assert!(!slots.secondary_vacant(0, usize::MAX));
        assert!(!slots.secondary_vacant(4, bsp));
        let records = [1, 2, 3];
        let primary = slots.publish(bsp, NonNull::from(&records[0])).unwrap();
        let a = slots.publish(0, NonNull::from(&records[1])).unwrap();
        assert!(!slots.secondary_vacant(0, bsp));
        assert!(slots.secondary_vacant(1, bsp));
        assert!(slots.secondary_vacant(3, bsp));
        let b = slots.publish(3, NonNull::from(&records[2])).unwrap();
        assert!(!slots.secondary_vacant(3, bsp));
        assert!(slots.withdraw(Some(0), a));
        assert!(slots.secondary_vacant(0, bsp));
        assert!(!slots.secondary_vacant(3, bsp));
        assert!(slots.withdraw(Some(3), b));
        assert!(slots.secondary_vacant(3, bsp));
        assert!(slots.withdraw(Some(bsp), primary));
        assert!(!slots.secondary_vacant(bsp, bsp));
    }

    #[test]
    fn nonzero_owner_has_an_independent_ingress_and_egress() {
        let slots = ActiveSlots::<u64, 6>::new();
        let records = [7, 9];
        let first = NonNull::from(&records[0]);
        let second = NonNull::from(&records[1]);
        assert!(slots.vacant(5));
        let a = slots.publish(5, first).unwrap();
        assert!(!slots.vacant(5));
        assert!(slots.vacant(0));
        assert!(slots.publish(5, second).is_none());
        let b = slots.publish(0, second).unwrap();
        assert_eq!(slots.current(5), Some(first));
        assert_eq!(slots.current(0), Some(second));
        assert!(slots.withdraw(Some(5), a));
        assert!(slots.vacant(5));
        assert_eq!(slots.current(5), None);
        assert!(!slots.vacant(0));
        assert!(slots.withdraw(Some(0), b));
        let next = slots.publish(5, first).unwrap();
        assert!(slots.withdraw(Some(5), next));
        assert!(slots.vacant(0) && slots.vacant(5));
    }

    #[test]
    fn missing_or_changed_cpu_authority_cannot_clear_either_owner() {
        for observed in [None, Some(0), Some(2), Some(usize::MAX)] {
            let slots = ActiveSlots::<u64, 2>::new();
            let records = [1, 2];
            let pointer = NonNull::from(&records[1]);
            let local = slots.publish(1, pointer).unwrap();
            let sibling = slots.publish(0, NonNull::from(&records[0])).unwrap();
            assert!(!slots.withdraw(observed, local));
            assert_eq!(slots.current(1), Some(pointer));
            assert!(slots.publish(1, NonNull::from(&records[0])).is_none());
            assert_eq!(slots.current(0), Some(NonNull::from(&records[0])));
            assert!(slots.withdraw(Some(0), sibling));
            assert!(!slots.vacant(1));
        }
    }

    #[test]
    fn missing_index_foreign_table_and_stale_record_never_alias() {
        let slots = ActiveSlots::<u32, 2>::new();
        let other = ActiveSlots::<u32, 2>::new();
        let records = [4, 5];
        let pointer = NonNull::from(&records[0]);
        for absent in [2, usize::MAX] {
            assert!(!slots.vacant(absent));
            assert!(slots.publish(absent, pointer).is_none());
            assert_eq!(slots.current(absent), None);
        }
        let local = slots.publish(1, pointer).unwrap();
        let unrelated = other.publish(1, pointer).unwrap();
        assert!(!slots.withdraw(Some(1), unrelated));
        assert_eq!(other.current(1), Some(pointer));
        assert_eq!(slots.current(1), Some(pointer));
        let stale = Published {
            row: local.row,
            pointer: NonNull::from(&records[1]),
        };
        assert!(!slots.withdraw(Some(1), stale));
        assert_eq!(slots.current(1), Some(pointer));
        assert!(slots.withdraw(Some(1), local));
    }

    #[test]
    fn racing_publishers_cannot_both_cross_a_preflight() {
        let slots = ActiveSlots::<u64, 2>::new();
        let barrier = std::sync::Barrier::new(2);
        let contenders = [10, 11];
        let attempt = |record: &u64| {
            let idle = slots.vacant(1);
            barrier.wait();
            let claim = slots.publish(1, NonNull::from(record));
            barrier.wait();
            let occupied = !slots.vacant(1);
            barrier.wait();
            assert!(idle && occupied);
            claim.is_some_and(|proof| slots.withdraw(Some(1), proof))
        };
        std::thread::scope(|scope| {
            let left = scope.spawn(|| attempt(&contenders[0]));
            let right = scope.spawn(|| attempt(&contenders[1]));
            assert_ne!(left.join().unwrap(), right.join().unwrap());
        });
        assert!(slots.vacant(0));
        assert!(slots.vacant(1));
    }
}
