//! Outstanding roots and their static ELF frame reservations in the ordinary
//! process owner. Individual Task lifetimes supply the actual frame identity.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Error {
    EmptyRoot,
    Overflow,
    Underflow,
    Inconsistent,
}

#[derive(Debug, Eq, PartialEq)]
pub(super) struct RootLedger {
    roots: usize,
    frames: usize,
}

impl RootLedger {
    pub(super) const fn new() -> Self {
        Self {
            roots: 0,
            frames: 0,
        }
    }

    /// Preflight a new admission. The owner commits this state only after
    /// the actual process identity and root have been admitted.
    pub(super) fn after_admission(&self, frames: usize) -> Result<Self, Error> {
        if frames == 0 {
            return Err(Error::EmptyRoot);
        }
        Ok(Self {
            roots: self.roots.checked_add(1).ok_or(Error::Overflow)?,
            frames: self.frames.checked_add(frames).ok_or(Error::Overflow)?,
        })
    }

    /// Preflight retiring one root. The owner commits this state only
    /// after the actual counted root teardown has returned successfully.
    pub(super) fn after_retirement(&self, frames: usize) -> Result<Self, Error> {
        if frames == 0 {
            return Err(Error::EmptyRoot);
        }
        let roots = self.roots.checked_sub(1).ok_or(Error::Underflow)?;
        let frames = self.frames.checked_sub(frames).ok_or(Error::Underflow)?;
        if (roots == 0) != (frames == 0) || frames < roots {
            return Err(Error::Inconsistent);
        }
        Ok(Self { roots, frames })
    }

    pub(super) fn is_empty(&self) -> bool {
        self.roots == 0 && self.frames == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admitted_roots_account_exact_retirement_without_global_availability() {
        let empty = RootLedger::new();
        let init = empty.after_admission(12).unwrap();
        let both = init.after_admission(9).unwrap();
        assert_eq!(
            both,
            RootLedger {
                roots: 2,
                frames: 21
            }
        );
        assert_eq!(
            init,
            RootLedger {
                roots: 1,
                frames: 12
            }
        );
        assert!(empty.is_empty());
        let peer = both.after_retirement(12).unwrap();
        assert_eq!(
            peer,
            RootLedger {
                roots: 1,
                frames: 9
            }
        );
        assert_eq!(
            both,
            RootLedger {
                roots: 2,
                frames: 21
            }
        );
        assert!(peer.after_retirement(9).unwrap().is_empty());
    }

    #[test]
    fn impossible_charges_debits_and_arithmetic_leave_the_ledger_unchanged() {
        let empty = RootLedger::new();
        assert_eq!(empty.after_admission(0), Err(Error::EmptyRoot));
        assert_eq!(empty.after_retirement(0), Err(Error::EmptyRoot));
        assert_eq!(empty.after_retirement(1), Err(Error::Underflow));
        assert!(empty.is_empty());
        let one = empty.after_admission(7).unwrap();
        assert_eq!(one.after_retirement(8), Err(Error::Underflow));
        assert_eq!(one.after_retirement(6), Err(Error::Inconsistent));
        assert_eq!(
            one,
            RootLedger {
                roots: 1,
                frames: 7
            }
        );
        let two = one.after_admission(4).unwrap();
        assert_eq!(two.after_retirement(11), Err(Error::Inconsistent));
        assert_eq!(
            two,
            RootLedger {
                roots: 2,
                frames: 11
            }
        );
        let full = RootLedger {
            roots: usize::MAX,
            frames: usize::MAX,
        };
        assert_eq!(full.after_admission(1), Err(Error::Overflow));
        assert_eq!(full.roots, usize::MAX);
        assert_eq!(full.frames, usize::MAX);
        let one_full = RootLedger {
            roots: 1,
            frames: usize::MAX,
        };
        assert_eq!(one_full.after_admission(1), Err(Error::Overflow));
        assert_eq!(
            one_full,
            RootLedger {
                roots: 1,
                frames: usize::MAX
            }
        );
    }
}
