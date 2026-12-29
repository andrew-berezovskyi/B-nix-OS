//! Registration of a fixed set of privileged CPU descriptor identities.

use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Queue ordinals put the BSP first. Secondary ordering is the original
/// topology with the BSP omitted, exactly as in the provisioned stack table.
/// This read-only projection confers neither a Run nor interrupt authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Route {
    Bootstrap,
    Secondary(core::num::NonZeroUsize),
}

impl Route {
    pub(super) const fn queue(self) -> usize {
        match self {
            Self::Bootstrap => 0,
            Self::Secondary(queue) => queue.get(),
        }
    }

    pub(super) const fn secondary_index(self) -> Option<usize> {
        self.queue().checked_sub(1)
    }

    /// Consume a secondary route only after independent local entry and
    /// masked boot-control checks. The result indexes the existing AP records;
    /// it cannot publish or dispatch work.
    pub(super) fn parked_index(
        self,
        masked: bool,
        entry_valid: impl FnOnce() -> bool,
        control_owned: impl FnOnce() -> bool,
    ) -> Option<usize> {
        let index = self.secondary_index()?;
        (masked && entry_valid() && control_owned()).then_some(index)
    }
}

/// A snapshot for the scheduler's canonical admission table. A missing
/// application processor removes every secondary route from this transfer.
/// It carries no authority to enter a task, publish work, or enable IRQs.
#[cfg(any(not(feature = "vm-test"), test))]
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct KernelRoutes<const N: usize> {
    bootstrap: usize,
    secondary: [Option<usize>; N],
}

#[cfg(any(not(feature = "vm-test"), test))]
impl<const N: usize> KernelRoutes<N> {
    pub(crate) fn bootstrap(&self) -> usize {
        self.bootstrap
    }

    pub(crate) fn into_secondary(self) -> [Option<usize>; N] {
        self.secondary
    }
}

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

    /// A reserved but unconfirmed CPU has no route. Never compact missing
    /// registrations: a queue number cannot change as other APs arrive.
    pub(super) fn route(&self, bsp: usize, slot: usize, gdt: u64) -> Option<Route> {
        if self.slots.get(bsp)?.load(Ordering::Acquire) & ACTIVE == 0 || !self.active(slot, gdt) {
            return None;
        }
        if slot == bsp {
            return Some(Route::Bootstrap);
        }
        let ordinal = slot.checked_add(usize::from(slot < bsp))?;
        core::num::NonZeroUsize::new(ordinal).map(Route::Secondary)
    }

    /// Inspect the sealed boot population, in topology order. Authority for
    /// a parked queue requires every secondary to pass the exact completion
    /// check. The bootstrap entry is verified separately and never returned
    /// as a parked worker.
    #[cfg(any(not(feature = "vm-test"), test))]
    pub(super) fn kernel_routes(
        &self,
        bsp: usize,
        count: usize,
        mut acknowledged: impl FnMut(usize) -> bool,
    ) -> Option<KernelRoutes<N>> {
        let empty = KernelRoutes {
            bootstrap: bsp,
            secondary: [None; N],
        };
        if count == 0
            || count > N
            || bsp >= count
            || self.slots[bsp].load(Ordering::Acquire) & ACTIVE == 0
        {
            return None;
        }
        if self.active_count() != count {
            return Some(empty);
        }
        let mut secondary = [None; N];
        for slot in (0..count).filter(|&slot| slot != bsp) {
            let gdt = self.slots[slot].load(Ordering::Acquire) & !ACTIVE;
            let Some(Route::Secondary(queue)) = self.route(bsp, slot, gdt) else {
                return Some(empty);
            };
            if queue.get() >= count || !acknowledged(slot) {
                return Some(empty);
            }
            secondary[queue.get()] = Some(slot);
        }
        Some(KernelRoutes {
            bootstrap: bsp,
            secondary,
        })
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
    fn every_bootstrap_position_preserves_the_dense_secondary_record_order() {
        for bsp in 0..8 {
            let registry = Registry::<8>::new();
            let identity = |slot: usize| BSP + (slot as u64) * 0x1000;
            for slot in 0..8 {
                registry.reserve(slot, identity(slot)).unwrap();
            }
            registry.confirm(bsp, identity(bsp)).unwrap();
            let boot = registry.route(bsp, bsp, identity(bsp)).unwrap();
            assert_eq!(boot.queue(), 0);
            assert_eq!(boot.secondary_index(), None);
            assert_eq!(boot.parked_index(true, || true, || true), None);
            let mut seen = 1u64;
            for slot in (0..8).rev().filter(|&slot| slot != bsp) {
                assert_eq!(registry.route(bsp, slot, identity(slot)), None);
                registry.confirm(slot, identity(slot)).unwrap();
                let route = registry.route(bsp, slot, identity(slot)).unwrap();
                let index = slot - usize::from(slot > bsp);
                assert_eq!(route.secondary_index(), Some(index));
                assert_eq!(route.queue(), index + 1);
                assert_eq!(seen & (1 << route.queue()), 0);
                seen |= 1 << route.queue();
            }
            assert_eq!(seen, 0xff);
            for slot in 0..8 {
                let expected = if slot == bsp {
                    0
                } else {
                    slot + usize::from(slot < bsp)
                };
                assert_eq!(
                    registry.route(bsp, slot, identity(slot)).unwrap().queue(),
                    expected
                );
            }
        }
    }

    #[test]
    fn parked_secondary_requires_verified_descriptors_and_masked_entry_ownership() {
        let registry = Registry::<8>::new();
        registry.reserve(5, BSP).unwrap();
        registry.reserve(2, AP).unwrap();
        registry.confirm(2, AP).unwrap();
        assert_eq!(registry.route(5, 2, AP), None);
        registry.confirm(5, BSP).unwrap();
        assert_eq!(registry.route(8, 2, AP), None);
        assert_eq!(registry.route(5, 8, AP), None);
        assert_eq!(registry.route(5, 2, BSP), None);
        assert_eq!(registry.route(5, 5, AP), None);
        let route = registry.route(5, 2, AP).unwrap();
        assert_eq!(route.queue(), 3);
        assert_eq!(
            route.parked_index(
                false,
                || panic!("unmasked entry"),
                || panic!("unmasked owner")
            ),
            None
        );
        assert_eq!(route.parked_index(true, || false, || true), None);
        assert_eq!(route.parked_index(true, || true, || false), None);
        assert_eq!(route.parked_index(true, || true, || true), Some(2));
    }

    #[test]
    fn kernel_routes_require_the_full_boot_population_and_every_parked_ack() {
        let registry = Registry::<4>::new();
        assert!(registry.kernel_routes(1, 2, |_| true).is_none());
        registry.reserve(1, BSP).unwrap();
        registry.confirm(1, BSP).unwrap();
        let none = [None; 4];
        assert_eq!(
            registry.kernel_routes(1, 2, |_| true).unwrap().bootstrap(),
            1
        );
        assert_eq!(
            registry
                .kernel_routes(1, 2, |_| true)
                .unwrap()
                .into_secondary(),
            none
        );
        for (slot, identity) in [(0, AP), (2, AP + 0x1000), (3, AP + 0x2000)] {
            registry.reserve(slot, identity).unwrap();
            registry.confirm(slot, identity).unwrap();
        }
        assert!(registry.kernel_routes(4, 4, |_| true).is_none());
        assert!(registry.kernel_routes(1, 5, |_| true).is_none());
        for unavailable in [0, 2, 3] {
            assert_eq!(
                registry
                    .kernel_routes(1, 4, |slot| slot != unavailable)
                    .unwrap()
                    .into_secondary(),
                none
            );
        }
        assert_eq!(
            registry
                .kernel_routes(1, 4, |_| false)
                .unwrap()
                .into_secondary(),
            none
        );
        assert_eq!(
            registry
                .kernel_routes(1, 4, |slot| slot != 1)
                .unwrap()
                .into_secondary(),
            [None, Some(0), Some(2), Some(3)]
        );
        let single = Registry::<4>::new();
        single.reserve(0, BSP).unwrap();
        single.confirm(0, BSP).unwrap();
        assert_eq!(
            single
                .kernel_routes(0, 1, |_| panic!("no secondary"))
                .unwrap()
                .into_secondary(),
            none
        );
    }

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
