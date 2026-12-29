//! Static ELF frame reservations indexed by the canonical ordinary live
//! process slot. A Task owns the actual frames; this ledger records the exact
//! associated resource lifetime, accounting and executing CPU pin.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Error {
    EmptyRoot,
    InvalidSlot,
    Occupied,
    Duplicate,
    Missing,
    Mismatch,
    Pinned,
    StalePin,
    ActiveRoot,
    PendingReturn,
    Pending,
    StaleAdmission,
    Closing,
    StaleRetirement,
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Execution<Cpu> {
    cpu: Cpu,
    generation: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Registration {
    Pending,
    Live,
    Returning,
    Closing,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Entry<Identity, Cpu> {
    reservation: Reservation<Identity>,
    last_generation: u64,
    executing: Option<Execution<Cpu>>,
    registration: Registration,
}

/// An exclusive pending resource claim. Abandoning it retains its charge;
/// only confirmed physical reclamation or actual Live publication consumes it.
#[must_use]
#[derive(Debug, Eq, PartialEq)]
pub(super) struct Admission<Identity> {
    slot: usize,
    root: Reservation<Identity>,
}

impl<Identity: Copy> Admission<Identity> {
    pub(super) fn slot(&self) -> usize {
        self.slot
    }
    pub(super) fn reservation(&self) -> Reservation<Identity> {
        self.root
    }
}

/// A resource pin accompanies an existing canonical Run. It cannot dispatch
/// a task, grant mapping access or release the local CR3 activation scope.
#[must_use]
pub(super) struct ExecutionPin<Identity, Cpu> {
    slot: usize,
    root: Reservation<Identity>,
    execution: Execution<Cpu>,
}

/// Consuming evidence of the exact execution that left the root inactive.
/// Losing this value leaves the slot charged and unavailable for reuse.
#[must_use]
#[derive(Debug, Eq, PartialEq)]
pub(super) struct Withdrawn<Identity, Cpu> {
    slot: usize,
    root: Reservation<Identity>,
    execution: Execution<Cpu>,
}

impl<Identity, Cpu> Withdrawn<Identity, Cpu> {
    pub(super) fn slot(&self) -> usize {
        self.slot
    }
}

/// An exact inactive reservation is closed before its Task can reclaim any
/// frame. Dropping this token never reopens or releases that reservation.
#[must_use]
#[derive(Debug, Eq, PartialEq)]
pub(super) struct Retirement<Identity> {
    slot: usize,
    root: Reservation<Identity>,
    generation: u64,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct RootLedger<Identity, Cpu, const N: usize> {
    entries: [Option<Entry<Identity, Cpu>>; N],
    frames: usize,
}

impl<Identity: Copy + Eq, Cpu: Copy + Eq, const N: usize> RootLedger<Identity, Cpu, N> {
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
        self.validate_unpublished(root)?;
        self.frames.checked_add(root.frames).ok_or(Error::Overflow)
    }

    /// Independent of slot availability, refuse reclaiming a provisional root
    /// whose exact identity or physical frame conflicts with the ledger.
    pub(super) fn validate_unpublished(&self, root: Reservation<Identity>) -> Result<(), Error> {
        if root.frames == 0 {
            return Err(Error::EmptyRoot);
        }
        if self.entries.iter().flatten().any(|entry| {
            entry.reservation.identity == root.identity
                || entry.reservation.physical == root.physical
        }) {
            return Err(Error::Duplicate);
        }
        Ok(())
    }

    /// Reserve one canonical slot, physical root, lifetime and frame charge
    /// before the ordinary scheduler publishes its process identity.
    pub(super) fn begin_admission(
        &mut self,
        slot: usize,
        root: Reservation<Identity>,
    ) -> Result<Admission<Identity>, Error> {
        let total = self.admission_total(slot, root)?;
        self.entries[slot] = Some(Entry {
            reservation: root,
            last_generation: 0,
            executing: None,
            registration: Registration::Pending,
        });
        self.frames = total;
        Ok(Admission { slot, root })
    }

    pub(super) fn verify_admission(&self, admission: &Admission<Identity>) -> Result<(), Error> {
        let entry = self.exact_entry(admission.slot, admission.root)?;
        if entry.registration != Registration::Pending
            || entry.executing.is_some()
            || entry.last_generation != 0
        {
            return Err(Error::StaleAdmission);
        }
        Ok(())
    }

    /// Publish bookkeeping only after actual process and Live admission.
    pub(super) fn commit_admission(&mut self, admission: Admission<Identity>) -> Result<(), Error> {
        self.verify_admission(&admission)?;
        self.entries[admission.slot].as_mut().unwrap().registration = Registration::Live;
        Ok(())
    }

    /// Remove the pending reservation after the actual unpublished Task's
    /// mappings were reclaimed and its final root frame transferred to the
    /// caller's private frame lease. The root remains unavailable until free.
    pub(super) fn abort_admission(&mut self, admission: Admission<Identity>) -> Result<(), Error> {
        self.verify_admission(&admission)?;
        let total = self.retirement_total(admission.root)?;
        self.entries[admission.slot] = None;
        self.frames = total;
        Ok(())
    }

    fn exact_entry(
        &self,
        slot: usize,
        root: Reservation<Identity>,
    ) -> Result<Entry<Identity, Cpu>, Error> {
        let existing = self
            .entries
            .get(slot)
            .ok_or(Error::InvalidSlot)?
            .ok_or(Error::Missing)?;
        if existing.reservation != root {
            return Err(Error::Mismatch);
        }
        Ok(existing)
    }

    pub(super) fn verify(&self, slot: usize, root: Reservation<Identity>) -> Result<(), Error> {
        match self.exact_entry(slot, root)?.registration {
            Registration::Pending => Err(Error::Pending),
            Registration::Live => Ok(()),
            Registration::Returning => Err(Error::PendingReturn),
            Registration::Closing => Err(Error::Closing),
        }
    }

    /// Check the complete live inventory before shutdown withdraws any queue.
    /// A vacant slot must be vacant in both tables, including closing roots.
    pub(super) fn verify_shutdown(
        &self,
        live: &[Option<Reservation<Identity>>; N],
    ) -> Result<(), Error> {
        let mut total = 0usize;
        for (slot, observed) in live.iter().enumerate() {
            let Some(root) = observed else {
                if self.entries[slot].is_some() {
                    return Err(Error::Inconsistent);
                }
                continue;
            };
            self.verify(slot, *root)?;
            if self.exact_entry(slot, *root)?.executing.is_some() {
                return Err(Error::Pinned);
            }
            total = total.checked_add(root.frames).ok_or(Error::Overflow)?;
        }
        if total != self.frames {
            return Err(Error::Inconsistent);
        }
        Ok(())
    }

    /// Only the existing scheduler's exact Run and verified CPU may acquire
    /// this pin. All identity and generation checks precede mutation.
    pub(super) fn pin(
        &mut self,
        slot: usize,
        root: Reservation<Identity>,
        cpu: Cpu,
        generation: u64,
    ) -> Result<ExecutionPin<Identity, Cpu>, Error> {
        self.verify(slot, root)?;
        let entry = self.entries[slot].as_ref().unwrap();
        if entry.executing.is_some()
            || self.entries.iter().flatten().any(|entry| {
                entry
                    .executing
                    .is_some_and(|execution| execution.cpu == cpu)
            })
        {
            return Err(Error::Pinned);
        }
        if generation <= entry.last_generation {
            return Err(Error::StalePin);
        }
        let execution = Execution { cpu, generation };
        let entry = self.entries[slot].as_mut().unwrap();
        entry.last_generation = generation;
        entry.executing = Some(execution);
        Ok(ExecutionPin {
            slot,
            root,
            execution,
        })
    }

    /// Charge remains live until the caller has withdrawn its exact local
    /// activation and returned the canonical scheduler grant. An inactive
    /// peer or different root at the same physical address cannot suffice.
    pub(super) fn withdraw(
        &mut self,
        pin: ExecutionPin<Identity, Cpu>,
        cpu: Cpu,
        slot: usize,
        generation: u64,
        inactive: Reservation<Identity>,
    ) -> Result<Withdrawn<Identity, Cpu>, Error> {
        if slot != pin.slot || generation != pin.execution.generation {
            return Err(Error::StalePin);
        }
        if inactive != pin.root {
            return Err(Error::Mismatch);
        }
        self.verify(pin.slot, pin.root)?;
        let entry = self.entries[pin.slot].as_mut().unwrap();
        if pin.execution.cpu != cpu || entry.executing != Some(pin.execution) {
            return Err(Error::StalePin);
        }
        entry.executing = None;
        entry.registration = Registration::Returning;
        Ok(Withdrawn {
            slot,
            root: pin.root,
            execution: pin.execution,
        })
    }

    /// Resolve the original scheduler continuation against the exact live
    /// reservation. Nothing can dispatch or close this root between the two
    /// transactions, even though the original CPU no longer executes it.
    pub(super) fn consume_return(
        &mut self,
        receipt: Withdrawn<Identity, Cpu>,
        cpu: Cpu,
        generation: u64,
        current: Reservation<Identity>,
    ) -> Result<usize, Error> {
        if receipt.root != current {
            return Err(Error::Mismatch);
        }
        let entry = self.exact_entry(receipt.slot, current)?;
        if receipt.execution != (Execution { cpu, generation })
            || entry.registration != Registration::Returning
            || entry.last_generation != generation
            || entry.executing.is_some()
        {
            return Err(Error::StalePin);
        }
        self.entries[receipt.slot].as_mut().unwrap().registration = Registration::Live;
        Ok(receipt.slot)
    }

    #[cfg(test)]
    fn unpin(&mut self, pin: ExecutionPin<Identity, Cpu>, cpu: Cpu) -> Result<(), Error> {
        let (slot, root, generation) = (pin.slot, pin.root, pin.execution.generation);
        let receipt = self.withdraw(pin, cpu, slot, generation, root)?;
        self.consume_return(receipt, cpu, generation, root)
            .map(|_| ())
    }

    fn retirement_total(&self, root: Reservation<Identity>) -> Result<usize, Error> {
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

    /// Close the exact inactive reservation before any physical reclamation.
    /// The identity, slot and frame charge remain occupied until commit.
    pub(super) fn begin_retirement(
        &mut self,
        slot: usize,
        root: Reservation<Identity>,
    ) -> Result<Retirement<Identity>, Error> {
        let entry = self.exact_entry(slot, root)?;
        self.verify(slot, root)?;
        if entry.executing.is_some() {
            return Err(Error::Pinned);
        }
        self.retirement_total(root)?;
        self.entries[slot].as_mut().unwrap().registration = Registration::Closing;
        Ok(Retirement {
            slot,
            root,
            generation: entry.last_generation,
        })
    }

    /// Only actual counted lower teardown and retention of the last root
    /// frame authorize this final removal. The root lease then frees the
    /// physical frame outside the registry, after withdrawing its reservation.
    pub(super) fn commit_retirement(
        &mut self,
        retirement: Retirement<Identity>,
    ) -> Result<(), Error> {
        let entry = self.exact_entry(retirement.slot, retirement.root)?;
        if entry.registration != Registration::Closing
            || entry.executing.is_some()
            || entry.last_generation != retirement.generation
        {
            return Err(Error::StaleRetirement);
        }
        let total = self.retirement_total(retirement.root)?;
        self.entries[retirement.slot] = None;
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

    fn register<const N: usize>(
        ledger: &mut RootLedger<Identity, usize, N>,
        slot: usize,
        root: Reservation<Identity>,
    ) -> Result<(), Error> {
        let admission = ledger.begin_admission(slot, root)?;
        ledger.commit_admission(admission)
    }

    fn retire<const N: usize>(
        ledger: &mut RootLedger<Identity, usize, N>,
        slot: usize,
        root: Reservation<Identity>,
    ) {
        let token = ledger.begin_retirement(slot, root).unwrap();
        ledger.commit_retirement(token).unwrap();
    }

    #[test]
    fn completed_root_can_move_once_but_late_returns_cannot_revoke_its_successor() {
        let mut ledger = RootLedger::<_, usize, 1>::new();
        let first = root(0x1000, 1, 7);
        register(&mut ledger, 0, first).unwrap();
        let original = ledger.pin(0, first, 2, 17).unwrap();
        assert!(matches!(ledger.pin(0, first, 5, 18), Err(Error::Pinned)));
        assert_eq!(ledger.begin_retirement(0, first), Err(Error::Pinned));
        let late = ExecutionPin {
            slot: original.slot,
            root: original.root,
            execution: original.execution,
        };
        let receipt = ledger.withdraw(original, 2, 0, 17, first).unwrap();
        assert_eq!(receipt.slot(), 0);
        assert!(matches!(
            ledger.pin(0, first, 5, 18),
            Err(Error::PendingReturn)
        ));
        assert_eq!(ledger.begin_retirement(0, first), Err(Error::PendingReturn));
        let previous = Withdrawn {
            slot: receipt.slot,
            root: receipt.root,
            execution: receipt.execution,
        };
        // A bootstrap reducer cannot stamp itself over the executor.
        let substituted = Withdrawn {
            slot: receipt.slot,
            root: receipt.root,
            execution: receipt.execution,
        };
        assert_eq!(
            ledger.consume_return(substituted, 5, 17, first),
            Err(Error::StalePin)
        );
        assert_eq!(ledger.begin_retirement(0, first), Err(Error::PendingReturn));
        assert_eq!(ledger.consume_return(receipt, 2, 17, first), Ok(0));
        assert!(matches!(ledger.pin(0, first, 5, 17), Err(Error::StalePin)));
        let successor = ledger.pin(0, first, 5, 18).unwrap();
        assert_eq!(ledger.withdraw(late, 2, 0, 17, first), Err(Error::StalePin));
        assert_eq!(ledger.begin_retirement(0, first), Err(Error::Pinned));
        assert!(matches!(ledger.pin(0, first, 2, 19), Err(Error::Pinned)));
        let next = ledger.withdraw(successor, 5, 0, 18, first).unwrap();
        assert_eq!(
            ledger.consume_return(previous, 2, 17, first),
            Err(Error::StalePin)
        );
        assert_eq!(ledger.begin_retirement(0, first), Err(Error::PendingReturn));
        assert_eq!(ledger.consume_return(next, 5, 18, first), Ok(0));
        retire(&mut ledger, 0, first);
        assert!(ledger.is_empty());
    }

    #[test]
    fn admitted_roots_account_exact_retirement_without_global_availability() {
        let mut ledger = RootLedger::<_, usize, 3>::new();
        let init = root(0x1000, 1, 12);
        let peer = root(0x2000, 2, 9);
        ledger.admission_total(0, init).unwrap();
        assert!(ledger.is_empty());
        register(&mut ledger, 0, init).unwrap();
        register(&mut ledger, 2, peer).unwrap();
        assert_eq!(ledger.frames, 21);
        assert_eq!(ledger.verify(0, init), Ok(()));
        assert_eq!(ledger.verify(2, peer), Ok(()));
        let retirement = ledger.begin_retirement(0, init).unwrap();
        assert_eq!(ledger.frames, 21);
        assert_eq!(ledger.verify(0, init), Err(Error::Closing));
        ledger.commit_retirement(retirement).unwrap();
        assert_eq!(ledger.frames, 9);
        assert_eq!(ledger.verify(0, init), Err(Error::Missing));
        assert_eq!(ledger.verify(2, peer), Ok(()));
        retire(&mut ledger, 2, peer);
        assert!(ledger.is_empty());
    }

    #[test]
    fn invalid_slots_duplicates_and_retirement_mismatch_leave_state_unchanged() {
        let mut ledger = RootLedger::<_, usize, 2>::new();
        let init = root(0x1000, 1, 7);
        let peer = root(0x2000, 2, 4);
        assert_eq!(
            register(&mut ledger, 0, root(0x1000, 1, 0)),
            Err(Error::EmptyRoot)
        );
        assert_eq!(register(&mut ledger, 2, init), Err(Error::InvalidSlot));
        assert_eq!(ledger.begin_retirement(0, init), Err(Error::Missing));
        register(&mut ledger, 0, init).unwrap();
        assert_eq!(register(&mut ledger, 0, peer), Err(Error::Occupied));
        assert_eq!(register(&mut ledger, 1, init), Err(Error::Duplicate));
        assert_eq!(
            register(&mut ledger, 1, root(0x1000, 3, 5)),
            Err(Error::Duplicate)
        );
        let duplicate_identity = Reservation::new(init.identity, 0x3000, 5);
        assert_eq!(
            register(&mut ledger, 1, duplicate_identity),
            Err(Error::Duplicate)
        );
        register(&mut ledger, 1, peer).unwrap();
        assert_eq!(ledger.begin_retirement(1, init), Err(Error::Mismatch));
        assert_eq!(
            ledger.begin_retirement(0, root(0x1000, 1, 6)),
            Err(Error::Mismatch)
        );
        assert_eq!(
            ledger.begin_retirement(0, root(0x1000, 3, 7)),
            Err(Error::Mismatch)
        );
        assert_eq!(ledger.frames, 11);
        assert_eq!(ledger.verify(0, init), Ok(()));
        assert_eq!(ledger.verify(1, peer), Ok(()));
        retire(&mut ledger, 0, init);
        let reused = root(0x1000, 3, 8);
        register(&mut ledger, 0, reused).unwrap();
        assert_eq!(ledger.begin_retirement(0, init), Err(Error::Mismatch));
        assert_eq!(ledger.verify(0, reused), Ok(()));
        assert_eq!(ledger.frames, 12);
        retire(&mut ledger, 0, reused);
        retire(&mut ledger, 1, peer);
        assert!(ledger.is_empty());
    }

    #[test]
    fn execution_pin_rejects_duplicate_cpu_slot_and_retirement_until_exact_release() {
        let mut ledger = RootLedger::<_, usize, 2>::new();
        let first = root(0x1000, 1, 7);
        let second = root(0x2000, 2, 4);
        register(&mut ledger, 0, first).unwrap();
        register(&mut ledger, 1, second).unwrap();
        let current = ledger.pin(0, first, 0, 8).unwrap();
        assert!(matches!(ledger.pin(0, first, 1, 9), Err(Error::Pinned)));
        assert!(matches!(ledger.pin(1, second, 0, 9), Err(Error::Pinned)));
        assert!(matches!(ledger.pin(1, first, 1, 9), Err(Error::Mismatch)));
        assert_eq!(ledger.begin_retirement(0, first), Err(Error::Pinned));
        assert_eq!(ledger.begin_retirement(0, first), Err(Error::Pinned));
        assert_eq!(ledger.frames, 11);
        let stale = ExecutionPin {
            slot: 0,
            root: first,
            execution: Execution {
                cpu: 0,
                generation: 7,
            },
        };
        assert_eq!(ledger.unpin(stale, 0), Err(Error::StalePin));
        let foreign = ExecutionPin {
            slot: 0,
            root: first,
            execution: Execution {
                cpu: 0,
                generation: 8,
            },
        };
        assert_eq!(ledger.unpin(foreign, 1), Err(Error::StalePin));
        assert_eq!(ledger.begin_retirement(0, first), Err(Error::Pinned));
        let other = ledger.pin(1, second, 1, 9).unwrap();
        ledger.unpin(other, 1).unwrap();
        ledger.unpin(current, 0).unwrap();
        assert!(matches!(ledger.pin(0, first, 0, 8), Err(Error::StalePin)));
        assert!(matches!(ledger.pin(0, first, 0, 0), Err(Error::StalePin)));
        let later = ledger.pin(0, first, 0, 10).unwrap();
        let old = ExecutionPin {
            slot: 0,
            root: first,
            execution: Execution {
                cpu: 0,
                generation: 8,
            },
        };
        assert_eq!(ledger.unpin(old, 0), Err(Error::StalePin));
        ledger.unpin(later, 0).unwrap();
        retire(&mut ledger, 0, first);
        retire(&mut ledger, 1, second);
        assert!(ledger.is_empty());
    }

    #[test]
    fn execution_pin_cannot_revive_a_retired_root_or_final_generation() {
        let mut ledger = RootLedger::<_, usize, 1>::new();
        let old = root(0x1000, 1, 7);
        register(&mut ledger, 0, old).unwrap();
        let final_pin = ledger.pin(0, old, 0, u64::MAX).unwrap();
        ledger.unpin(final_pin, 0).unwrap();
        assert!(matches!(
            ledger.pin(0, old, 0, u64::MAX),
            Err(Error::StalePin)
        ));
        assert!(matches!(ledger.pin(0, old, 0, 1), Err(Error::StalePin)));
        retire(&mut ledger, 0, old);
        let fresh = root(0x1000, 2, 8);
        register(&mut ledger, 0, fresh).unwrap();
        assert!(matches!(
            ledger.pin(0, old, 0, u64::MAX),
            Err(Error::Mismatch)
        ));
        let current = ledger.pin(0, fresh, 0, 1).unwrap();
        let stale = ExecutionPin {
            slot: 0,
            root: old,
            execution: Execution {
                cpu: 0,
                generation: u64::MAX,
            },
        };
        assert_eq!(ledger.unpin(stale, 0), Err(Error::Mismatch));
        assert_eq!(ledger.begin_retirement(0, fresh), Err(Error::Pinned));
        ledger.unpin(current, 0).unwrap();
        retire(&mut ledger, 0, fresh);
        assert!(ledger.is_empty());
    }

    #[test]
    fn pending_admission_is_reserved_invisible_and_consumed_exactly_once() {
        let mut ledger = RootLedger::<_, usize, 2>::new();
        let first = root(0x1000, 1, 7);
        let peer = root(0x2000, 2, 4);
        let pending = ledger.begin_admission(0, first).unwrap();
        assert_eq!(pending.slot(), 0);
        assert_eq!(pending.reservation(), first);
        assert_eq!(ledger.verify_admission(&pending), Ok(()));
        assert_eq!(ledger.frames, 7);
        assert_eq!(ledger.verify(0, first), Err(Error::Pending));
        assert!(matches!(ledger.pin(0, first, 0, 1), Err(Error::Pending)));
        assert_eq!(ledger.begin_retirement(0, first), Err(Error::Pending));
        assert_eq!(ledger.begin_admission(0, peer), Err(Error::Occupied));
        assert_eq!(
            ledger.begin_admission(1, root(0x1000, 3, 5)),
            Err(Error::Duplicate)
        );
        assert_eq!(ledger.validate_unpublished(first), Err(Error::Duplicate));
        let wrong = Admission {
            slot: 1,
            root: first,
        };
        assert_eq!(ledger.commit_admission(wrong), Err(Error::Missing));
        let wrong = Admission {
            slot: 0,
            root: peer,
        };
        assert_eq!(ledger.abort_admission(wrong), Err(Error::Mismatch));
        ledger.commit_admission(pending).unwrap();
        assert_eq!(ledger.frames, 7);
        assert_eq!(ledger.verify(0, first), Ok(()));
        let stale = Admission {
            slot: 0,
            root: first,
        };
        assert_eq!(ledger.abort_admission(stale), Err(Error::StaleAdmission));
        retire(&mut ledger, 0, first);
        let reused = root(0x1000, 3, 8);
        let pending = ledger.begin_admission(0, reused).unwrap();
        let stale = Admission {
            slot: 0,
            root: first,
        };
        assert_eq!(ledger.commit_admission(stale), Err(Error::Mismatch));
        ledger.abort_admission(pending).unwrap();
        assert!(ledger.is_empty());
        assert_eq!(ledger.validate_unpublished(reused), Ok(()));
    }

    #[test]
    fn abandoned_pending_admission_retains_its_charge_and_excludes_reuse() {
        let mut ledger = RootLedger::<_, usize, 2>::new();
        let first = root(0x1000, 1, 7);
        {
            let _abandoned = ledger.begin_admission(0, first).unwrap();
        }
        assert_eq!(ledger.frames, 7);
        assert!(!ledger.is_empty());
        assert_eq!(ledger.verify(0, first), Err(Error::Pending));
        assert_eq!(
            ledger.begin_admission(1, root(0x1000, 2, 9)),
            Err(Error::Duplicate)
        );
        assert_eq!(ledger.validate_unpublished(first), Err(Error::Duplicate));
    }

    #[test]
    fn closing_reservation_blocks_pins_and_reuse_until_exact_commit() {
        let mut ledger = RootLedger::<_, usize, 3>::new();
        let first = root(0x1000, 1, 7);
        let peer = root(0x2000, 2, 4);
        register(&mut ledger, 0, first).unwrap();
        register(&mut ledger, 1, peer).unwrap();
        let pin = ledger.pin(0, first, 0, 11).unwrap();
        assert_eq!(ledger.begin_retirement(0, first), Err(Error::Pinned));
        ledger.unpin(pin, 0).unwrap();
        let early = Retirement {
            slot: 0,
            root: first,
            generation: 11,
        };
        assert_eq!(ledger.commit_retirement(early), Err(Error::StaleRetirement));
        let token = ledger.begin_retirement(0, first).unwrap();
        assert_eq!(ledger.frames, 11);
        assert_eq!(ledger.verify(0, first), Err(Error::Closing));
        assert!(matches!(ledger.pin(0, first, 0, 12), Err(Error::Closing)));
        assert_eq!(ledger.begin_retirement(0, first), Err(Error::Closing));
        assert_eq!(
            register(&mut ledger, 0, root(0x3000, 3, 6)),
            Err(Error::Occupied)
        );
        let reused = root(0x1000, 3, 8);
        assert_eq!(register(&mut ledger, 2, reused), Err(Error::Duplicate));
        let stale = Retirement {
            slot: 0,
            root: first,
            generation: 10,
        };
        assert_eq!(ledger.commit_retirement(stale), Err(Error::StaleRetirement));
        let foreign = Retirement {
            slot: 1,
            root: first,
            generation: 11,
        };
        assert_eq!(ledger.commit_retirement(foreign), Err(Error::Mismatch));
        assert_eq!(ledger.frames, 11);
        // A distinct live reservation can continue while the first is closed.
        let pin = ledger.pin(1, peer, 0, 12).unwrap();
        ledger.unpin(pin, 0).unwrap();
        ledger.commit_retirement(token).unwrap();
        assert_eq!(ledger.frames, 4);
        register(&mut ledger, 0, reused).unwrap();
        let stale = Retirement {
            slot: 0,
            root: first,
            generation: 11,
        };
        assert_eq!(ledger.commit_retirement(stale), Err(Error::Mismatch));
        retire(&mut ledger, 0, reused);
        retire(&mut ledger, 1, peer);
        assert!(ledger.is_empty());
    }

    #[test]
    fn uncertain_retirement_never_reopens_or_releases_the_reservation() {
        let mut ledger = RootLedger::<_, usize, 2>::new();
        let first = root(0x1000, 1, 7);
        register(&mut ledger, 0, first).unwrap();
        {
            let _abandoned = ledger.begin_retirement(0, first).unwrap();
        }
        // A token may be abandoned when destruction cannot be verified. No
        // automatic release occurs, and the closed charge remains reserved.
        assert_eq!(ledger.frames, 7);
        assert!(!ledger.is_empty());
        assert_eq!(ledger.verify(0, first), Err(Error::Closing));
        assert!(matches!(ledger.pin(0, first, 0, 1), Err(Error::Closing)));
        assert_eq!(ledger.begin_retirement(0, first), Err(Error::Closing));
        assert_eq!(
            register(&mut ledger, 1, root(0x1000, 2, 4)),
            Err(Error::Duplicate)
        );
    }

    #[test]
    fn arithmetic_refusals_do_not_mutate_reservations() {
        let mut ledger = RootLedger::<_, usize, 2>::new();
        let full = root(0x1000, 1, usize::MAX);
        let peer = root(0x2000, 2, 1);
        register(&mut ledger, 0, full).unwrap();
        assert_eq!(ledger.admission_total(1, peer), Err(Error::Overflow));
        assert_eq!(register(&mut ledger, 1, peer), Err(Error::Overflow));
        assert_eq!(ledger.frames, usize::MAX);
        assert_eq!(ledger.verify(1, peer), Err(Error::Missing));
        // A corrupted aggregate must not withdraw even an exact entry.
        ledger.frames = usize::MAX - 1;
        assert_eq!(ledger.begin_retirement(0, full), Err(Error::Underflow));
        assert_eq!(ledger.verify(0, full), Ok(()));
        assert_eq!(ledger.frames, usize::MAX - 1);
        ledger.frames = usize::MAX;
        retire(&mut ledger, 0, full);
        assert!(ledger.is_empty());
        register(&mut ledger, 0, root(0x1000, 3, 1)).unwrap();
        ledger.frames = 2;
        assert_eq!(
            ledger.begin_retirement(0, root(0x1000, 3, 1)),
            Err(Error::Inconsistent)
        );
        assert_eq!(ledger.frames, 2);
        assert_eq!(ledger.verify(0, root(0x1000, 3, 1)), Ok(()));
    }
}
