//! Static ELF frame reservations indexed by the canonical ordinary live
//! process slot. A Task owns the actual frames; this ledger records the exact
//! associated resource lifetime and accounting while the slot is live.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Error {
    EmptyRoot,
    InvalidSlot,
    Occupied,
    Duplicate,
    Missing,
    Mismatch,
    Overflow,
    Underflow,
    Inconsistent,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Reservation<Identity> {
    identity: Identity,
    physical: u64,
    pub(super) frames: usize,
}

impl<Identity> Reservation<Identity> {
    pub(super) const fn new(identity: Identity, physical: u64, frames: usize) -> Self {
        Self {
            identity,
            physical,
            frames,
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct RootLedger<Identity, const N: usize> {
    entries: [Option<Reservation<Identity>>; N],
    frames: usize,
}

impl<Identity: Copy + Eq, const N: usize> RootLedger<Identity, N> {
    pub(super) const fn new() -> Self {
        Self {
            entries: [None; N],
            frames: 0,
        }
    }

    fn admission_total(&self, slot: usize, root: Reservation<Identity>) -> Result<usize, Error> {
        if root.frames == 0 {
            return Err(Error::EmptyRoot);
        }
        if self.entries.get(slot).ok_or(Error::InvalidSlot)?.is_some() {
            return Err(Error::Occupied);
        }
        if self
            .entries
            .iter()
            .flatten()
            .any(|entry| entry.identity == root.identity || entry.physical == root.physical)
        {
            return Err(Error::Duplicate);
        }
        self.frames.checked_add(root.frames).ok_or(Error::Overflow)
    }

    /// Preflight before actual task admission. The exclusive scheduler
    /// commits only after successful identity and live-slot publication.
    pub(super) fn validate_admission(
        &self,
        slot: usize,
        root: Reservation<Identity>,
    ) -> Result<(), Error> {
        self.admission_total(slot, root).map(|_| ())
    }

    pub(super) fn register(
        &mut self,
        slot: usize,
        root: Reservation<Identity>,
    ) -> Result<(), Error> {
        let total = self.admission_total(slot, root)?;
        self.entries[slot] = Some(root);
        self.frames = total;
        Ok(())
    }

    pub(super) fn verify(&self, slot: usize, root: Reservation<Identity>) -> Result<(), Error> {
        let existing = self
            .entries
            .get(slot)
            .ok_or(Error::InvalidSlot)?
            .ok_or(Error::Missing)?;
        if existing != root {
            return Err(Error::Mismatch);
        }
        Ok(())
    }

    fn retirement_total(&self, slot: usize, root: Reservation<Identity>) -> Result<usize, Error> {
        self.verify(slot, root)?;
        let frames = self
            .frames
            .checked_sub(root.frames)
            .ok_or(Error::Underflow)?;
        let remaining = self
            .entries
            .iter()
            .flatten()
            .count()
            .checked_sub(1)
            .ok_or(Error::Underflow)?;
        if (remaining == 0) != (frames == 0) || frames < remaining {
            return Err(Error::Inconsistent);
        }
        Ok(frames)
    }

    /// Check the exact retirement before reclaiming frames. Only the actual
    /// inactive Task's counted retirement authorizes removing the entry.
    pub(super) fn validate_retirement(
        &self,
        slot: usize,
        root: Reservation<Identity>,
    ) -> Result<(), Error> {
        self.retirement_total(slot, root).map(|_| ())
    }

    pub(super) fn retire(&mut self, slot: usize, root: Reservation<Identity>) -> Result<(), Error> {
        let total = self.retirement_total(slot, root)?;
        self.entries[slot] = None;
        self.frames = total;
        Ok(())
    }

    pub(super) fn is_empty(&self) -> bool {
        self.entries.iter().all(Option::is_none) && self.frames == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Identity = (u64, u64);

    fn root(physical: u64, lifetime: u64, frames: usize) -> Reservation<Identity> {
        Reservation::new((physical, lifetime), physical, frames)
    }

    #[test]
    fn admitted_roots_account_exact_retirement_without_global_availability() {
        let mut ledger = RootLedger::<_, 3>::new();
        let init = root(0x1000, 1, 12);
        let peer = root(0x2000, 2, 9);
        ledger.validate_admission(0, init).unwrap();
        assert!(ledger.is_empty());
        ledger.register(0, init).unwrap();
        ledger.register(2, peer).unwrap();
        assert_eq!(ledger.frames, 21);
        assert_eq!(ledger.verify(0, init), Ok(()));
        assert_eq!(ledger.verify(2, peer), Ok(()));
        ledger.validate_retirement(0, init).unwrap();
        assert_eq!(ledger.frames, 21);
        ledger.retire(0, init).unwrap();
        assert_eq!(ledger.frames, 9);
        assert_eq!(ledger.verify(0, init), Err(Error::Missing));
        assert_eq!(ledger.verify(2, peer), Ok(()));
        ledger.retire(2, peer).unwrap();
        assert!(ledger.is_empty());
    }

    #[test]
    fn invalid_slots_duplicates_and_retirement_mismatch_leave_state_unchanged() {
        let mut ledger = RootLedger::<_, 2>::new();
        let init = root(0x1000, 1, 7);
        let peer = root(0x2000, 2, 4);
        assert_eq!(
            ledger.register(0, root(0x1000, 1, 0)),
            Err(Error::EmptyRoot)
        );
        assert_eq!(ledger.register(2, init), Err(Error::InvalidSlot));
        assert_eq!(ledger.retire(0, init), Err(Error::Missing));
        ledger.register(0, init).unwrap();
        assert_eq!(ledger.register(0, peer), Err(Error::Occupied));
        assert_eq!(ledger.register(1, init), Err(Error::Duplicate));
        assert_eq!(
            ledger.register(1, root(0x1000, 3, 5)),
            Err(Error::Duplicate)
        );
        let duplicate_identity = Reservation::new(init.identity, 0x3000, 5);
        assert_eq!(
            ledger.register(1, duplicate_identity),
            Err(Error::Duplicate)
        );
        ledger.register(1, peer).unwrap();
        assert_eq!(ledger.retire(1, init), Err(Error::Mismatch));
        assert_eq!(
            ledger.validate_retirement(0, root(0x1000, 1, 6)),
            Err(Error::Mismatch)
        );
        assert_eq!(ledger.retire(0, root(0x1000, 3, 7)), Err(Error::Mismatch));
        assert_eq!(ledger.frames, 11);
        assert_eq!(ledger.verify(0, init), Ok(()));
        assert_eq!(ledger.verify(1, peer), Ok(()));
        ledger.retire(0, init).unwrap();
        let reused = root(0x1000, 3, 8);
        ledger.register(0, reused).unwrap();
        assert_eq!(ledger.retire(0, init), Err(Error::Mismatch));
        assert_eq!(ledger.verify(0, reused), Ok(()));
        assert_eq!(ledger.frames, 12);
        ledger.retire(0, reused).unwrap();
        ledger.retire(1, peer).unwrap();
        assert!(ledger.is_empty());
    }

    #[test]
    fn arithmetic_refusals_do_not_mutate_reservations() {
        let mut ledger = RootLedger::<_, 2>::new();
        let full = root(0x1000, 1, usize::MAX);
        let peer = root(0x2000, 2, 1);
        ledger.register(0, full).unwrap();
        assert_eq!(ledger.validate_admission(1, peer), Err(Error::Overflow));
        assert_eq!(ledger.register(1, peer), Err(Error::Overflow));
        assert_eq!(ledger.frames, usize::MAX);
        assert_eq!(ledger.verify(1, peer), Err(Error::Missing));
        // A corrupted aggregate must not withdraw even an exact entry.
        ledger.frames = usize::MAX - 1;
        assert_eq!(ledger.retire(0, full), Err(Error::Underflow));
        assert_eq!(ledger.verify(0, full), Ok(()));
        assert_eq!(ledger.frames, usize::MAX - 1);
        ledger.frames = usize::MAX;
        ledger.retire(0, full).unwrap();
        assert!(ledger.is_empty());
        ledger.register(0, root(0x1000, 3, 1)).unwrap();
        ledger.frames = 2;
        assert_eq!(
            ledger.retire(0, root(0x1000, 3, 1)),
            Err(Error::Inconsistent)
        );
        assert_eq!(ledger.frames, 2);
        assert_eq!(ledger.verify(0, root(0x1000, 3, 1)), Ok(()));
    }
}
