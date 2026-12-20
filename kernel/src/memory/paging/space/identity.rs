//! Nonwrapping lifetime identities for ordinary owned process roots.
//! A physical address may be reused. Its previous identity must not revive.

use core::{
    num::NonZeroU64,
    sync::atomic::{AtomicU64, Ordering},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RootIdentity {
    physical: u64,
    lifetime: RootLifetime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RootLifetime(NonZeroU64);

struct RootSequence {
    last: AtomicU64,
}

static ROOT_SEQUENCE: RootSequence = RootSequence::new();

impl RootSequence {
    const fn new() -> Self {
        Self {
            last: AtomicU64::new(0),
        }
    }

    fn issue(&self) -> Option<RootLifetime> {
        // This counter supplies uniqueness only. The existing owning
        // AddressSpace and context publication order the actual root data.
        let previous = self
            .last
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |last| {
                last.checked_add(1)
            })
            .ok()?;
        let next = NonZeroU64::new(previous + 1).expect("checked new root lifetime");
        Some(RootLifetime(next))
    }
}

impl RootLifetime {
    pub(crate) fn issue() -> Option<Self> {
        ROOT_SEQUENCE.issue()
    }

    pub(crate) const fn for_root(self, physical: u64) -> RootIdentity {
        RootIdentity {
            physical,
            lifetime: self,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reused_physical_roots_never_share_a_lifetime_identity() {
        let old = RootLifetime::issue().unwrap();
        let new = RootLifetime::issue().unwrap();
        let original = old.for_root(0x4000);
        assert_eq!(original, old.for_root(0x4000));
        assert_ne!(original, new.for_root(0x4000));
        assert_ne!(original, old.for_root(0x5000));
        assert_ne!(original, new.for_root(0x5000));
    }

    #[test]
    fn exhaustion_cannot_wrap_and_revive_an_old_root() {
        let sequence = RootSequence::new();
        let first = sequence.issue().unwrap().for_root(0x4000);
        sequence.last.store(u64::MAX - 1, Ordering::Relaxed);
        let last = sequence.issue().unwrap().for_root(0x4000);
        assert_ne!(first, last);
        assert_eq!(last.lifetime.0.get(), u64::MAX);
        assert!(sequence.issue().is_none());
        assert!(sequence.issue().is_none());
        assert_eq!(sequence.last.load(Ordering::Relaxed), u64::MAX);
    }
}
