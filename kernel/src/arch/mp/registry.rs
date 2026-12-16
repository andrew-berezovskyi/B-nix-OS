//! Registration of a fixed set of privileged CPU descriptor identities.

use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

const ACTIVE: u64 = 1;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Error {
    InvalidSlot,
    InvalidIdentity,
    DuplicateIdentity,
    Occupied,
    WrongIdentity,
    Busy,
}

pub(super) struct Registry<const N: usize> {
    slots: [AtomicU64; N],
    reserving: AtomicBool,
}

impl<const N: usize> Registry<N> {
    pub(super) const fn new() -> Self {
        Self {
            slots: [const { AtomicU64::new(0) }; N],
            reserving: AtomicBool::new(false),
        }
    }

    /// The bootstrap owner reserves the GDT identity before releasing an AP.
    pub(super) fn reserve(&self, slot: usize, gdt: u64) -> Result<(), Error> {
        let entry = self.slots.get(slot).ok_or(Error::InvalidSlot)?;
        if gdt < 0xffff_8000_0000_0000 || !gdt.is_multiple_of(8) {
            return Err(Error::InvalidIdentity);
        }
        if self
            .reserving
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return Err(Error::Busy);
        }
        let result = if self
            .slots
            .iter()
            .any(|other| other.load(Ordering::Relaxed) & !ACTIVE == gdt)
        {
            Err(Error::DuplicateIdentity)
        } else {
            entry
                .compare_exchange(0, gdt, Ordering::Release, Ordering::Relaxed)
                .map(|_| ())
                .map_err(|_| Error::Occupied)
        };
        self.reserving.store(false, Ordering::Release);
        result
    }

    /// Confirm only after the local AP has installed and checked its own
    /// descriptors, guarded entry stack, and expected kernel root.
    pub(super) fn confirm(&self, slot: usize, gdt: u64) -> Result<(), Error> {
        let entry = self.slots.get(slot).ok_or(Error::InvalidSlot)?;
        if gdt < 0xffff_8000_0000_0000 || !gdt.is_multiple_of(8) {
            return Err(Error::InvalidIdentity);
        }
        entry
            .compare_exchange(gdt, gdt | ACTIVE, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| ())
            .map_err(|_| Error::WrongIdentity)
    }

    pub(super) fn active(&self, slot: usize, gdt: u64) -> bool {
        gdt & ACTIVE == 0
            && self
                .slots
                .get(slot)
                .is_some_and(|entry| entry.load(Ordering::Acquire) == (gdt | ACTIVE))
    }

    pub(super) fn active_count(&self) -> usize {
        self.slots
            .iter()
            .filter(|entry| entry.load(Ordering::Acquire) & ACTIVE != 0)
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BSP: u64 = 0xffff_8000_0000_1000;
    const AP: u64 = BSP + 0x1000;

    #[test]
    fn only_exact_reserved_identity_can_be_confirmed() {
        let registry = Registry::<4>::new();
        assert_eq!(registry.confirm(0, BSP), Err(Error::WrongIdentity));
        assert_eq!(registry.reserve(3, BSP), Ok(()));
        assert!(!registry.active(3, BSP));
        assert_eq!(registry.reserve(0, BSP), Err(Error::DuplicateIdentity));
        assert_eq!(registry.reserve(3, AP), Err(Error::Occupied));
        assert_eq!(registry.confirm(3, AP), Err(Error::WrongIdentity));
        assert_eq!(registry.active_count(), 0);
        assert_eq!(registry.reserve(1, AP), Ok(()));
        assert_eq!(registry.confirm(3, BSP), Ok(()));
        assert_eq!(registry.confirm(1, AP), Ok(()));
        assert_eq!(registry.confirm(3, BSP), Err(Error::WrongIdentity));
        assert!(registry.active(3, BSP));
        assert!(registry.active(1, AP));
        assert!(!registry.active(3, AP));
        assert!(!registry.active(3, BSP | ACTIVE));
        assert_eq!(registry.active_count(), 2);
    }

    #[test]
    fn invalid_or_unregistered_slots_do_not_become_active() {
        let registry = Registry::<2>::new();
        assert_eq!(registry.reserve(2, BSP), Err(Error::InvalidSlot));
        assert_eq!(registry.reserve(0, 0), Err(Error::InvalidIdentity));
        assert_eq!(
            registry.reserve(0, BSP | ACTIVE),
            Err(Error::InvalidIdentity)
        );
        assert_eq!(registry.confirm(0, 0), Err(Error::InvalidIdentity));
        assert!(!registry.active(2, BSP));
        assert_eq!(registry.active_count(), 0);
    }

    #[test]
    fn racing_reservations_never_duplicate_a_gdt() {
        let registry = Registry::<2>::new();
        let (left, right) = std::thread::scope(|scope| {
            let left = scope.spawn(|| registry.reserve(0, BSP));
            let right = scope.spawn(|| registry.reserve(1, BSP));
            (left.join().unwrap(), right.join().unwrap())
        });
        let winner = match (left, right) {
            (Ok(()), Err(Error::DuplicateIdentity | Error::Busy)) => 0,
            (Err(Error::DuplicateIdentity | Error::Busy), Ok(())) => 1,
            result => panic!("duplicate or no reservation: {result:?}"),
        };
        assert_eq!(registry.confirm(winner, BSP), Ok(()));
        assert_eq!(registry.confirm(1 - winner, BSP), Err(Error::WrongIdentity));
        assert_eq!(registry.active_count(), 1);
    }
}
