//! Ordinary local root pin. The caller verifies CPU, CR3 and IRQ ownership
//! before entry and may withdraw a lease only after restoring its root.

use core::cell::Cell;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State<Cpu> {
    Inactive {
        generation: u64,
    },
    Pinned {
        cpu: Cpu,
        generation: u64,
        depth: usize,
    },
    Retired,
}

/// A published context may describe one live activation only. This snapshot
/// has no methods for switching roots, granting ownership or ending a lease.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ActiveBinding<Identity, Cpu> {
    identity: Identity,
    cpu: Cpu,
    generation: u64,
}

impl<Identity: Copy, Cpu> ActiveBinding<Identity, Cpu> {
    pub(crate) fn identity(&self) -> Identity {
        self.identity
    }
}

pub(crate) struct RootActivity<Identity, Cpu> {
    identity: Identity,
    state: Cell<State<Cpu>>,
}

impl<Identity: Copy + Eq, Cpu: Copy + Eq> RootActivity<Identity, Cpu> {
    pub(crate) const fn new(identity: Identity) -> Self {
        Self {
            identity,
            state: Cell::new(State::Inactive { generation: 0 }),
        }
    }

    pub(crate) fn inactive(&self, identity: Identity) -> bool {
        identity == self.identity && matches!(self.state.get(), State::Inactive { .. })
    }

    pub(crate) fn binding(
        &self,
        identity: Identity,
        cpu: Cpu,
    ) -> Option<ActiveBinding<Identity, Cpu>> {
        let State::Pinned {
            cpu: owner,
            generation,
            depth,
        } = self.state.get()
        else {
            return None;
        };
        (self.identity == identity && cpu == owner && depth != 0).then_some(ActiveBinding {
            identity,
            cpu,
            generation,
        })
    }

    #[cfg(test)]
    fn pinned(&self, identity: Identity, cpu: Cpu) -> bool {
        self.binding(identity, cpu).is_some()
    }

    /// Dispatch always takes a fresh outer scope. A matching nested checked
    /// copy can reuse the current CPU, but cannot issue a second user slice.
    pub(crate) fn enter_dispatch(
        &self,
        identity: Identity,
        assigned: Cpu,
        observed: Cpu,
        switched: bool,
    ) -> Option<RootLease<'_, Identity, Cpu>> {
        if observed != assigned || !switched {
            return None;
        }
        self.enter(identity, assigned, true)
    }

    pub(crate) fn enter(
        &self,
        identity: Identity,
        cpu: Cpu,
        switched: bool,
    ) -> Option<RootLease<'_, Identity, Cpu>> {
        if identity != self.identity {
            return None;
        }
        // Only a new root selection can create an outer pin. A nested checked
        // copy must stay on the exact root and CPU and retain its generation.
        let (generation, depth) = match self.state.get() {
            State::Inactive { generation } if switched => (generation.checked_add(1)?, 1),
            State::Pinned {
                cpu: owner,
                generation,
                depth,
            } if !switched && owner == cpu => (generation, depth.checked_add(1)?),
            _ => return None,
        };
        self.state.set(State::Pinned {
            cpu,
            generation,
            depth,
        });
        Some(RootLease {
            activity: self,
            identity,
            cpu,
            generation,
            depth,
        })
    }

    /// Close this lifetime before returning the inactive root's frames. A
    /// retired owner cannot accept another pin even if its frame is reused.
    pub(crate) fn retire(&self, identity: Identity) -> bool {
        if !self.inactive(identity) {
            return false;
        }
        self.state.set(State::Retired);
        true
    }
}

/// The kernel must complete the existing local CR3 restoration before
/// finishing this lease. An automatic Drop could release activity too soon.
#[must_use]
pub(crate) struct RootLease<'a, Identity, Cpu> {
    activity: &'a RootActivity<Identity, Cpu>,
    identity: Identity,
    cpu: Cpu,
    generation: u64,
    depth: usize,
}

impl<Identity: Copy + Eq, Cpu: Copy + Eq> RootLease<'_, Identity, Cpu> {
    pub(crate) fn finish(self, identity: Identity, cpu: Cpu) {
        assert!(
            identity == self.identity && identity == self.activity.identity && cpu == self.cpu,
            "root activation lost its exact identity or CPU"
        );
        assert!(
            self.activity.state.get()
                == State::Pinned {
                    cpu,
                    generation: self.generation,
                    depth: self.depth,
                },
            "root activation scope changed"
        );
        let depth = self
            .depth
            .checked_sub(1)
            .expect("root activation depth underflow");
        self.activity.state.set(if depth == 0 {
            State::Inactive {
                generation: self.generation,
            }
        } else {
            State::Pinned {
                cpu,
                generation: self.generation,
                depth,
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    // Use distinct root lifetimes for one physical root and independent CPU
    // token values to exercise the same generic owner used with the kernel's
    // RootIdentity and verified NativeCpuSlot.
    const ROOT: (u64, u64) = (0x4000, 1);
    const REUSED: (u64, u64) = (0x4000, 2);
    const CPU: usize = 0;
    const FOREIGN: usize = 1;

    #[test]
    fn outer_activation_allows_only_matching_nested_scopes() {
        let activity = RootActivity::new(ROOT);
        assert!(activity.inactive(ROOT));
        assert!(activity.enter(ROOT, CPU, false).is_none());
        assert!(activity.enter(REUSED, CPU, true).is_none());
        let outer = activity.enter(ROOT, CPU, true).unwrap();
        assert!(!activity.inactive(ROOT));
        assert!(activity.pinned(ROOT, CPU));
        assert!(!activity.pinned(REUSED, CPU));
        assert!(!activity.pinned(ROOT, FOREIGN));
        assert!(activity.enter(ROOT, CPU, true).is_none());
        assert!(activity.enter(ROOT, FOREIGN, false).is_none());
        assert!(activity.enter(REUSED, CPU, false).is_none());
        let nested = activity.enter(ROOT, CPU, false).unwrap();
        assert_eq!(nested.depth, 2);
        assert_eq!(nested.generation, outer.generation);
        nested.finish(ROOT, CPU);
        outer.finish(ROOT, CPU);
        assert!(activity.inactive(ROOT));
        // The physical root can be selected again only as a fresh outer scope.
        let next = activity.enter(ROOT, CPU, true).unwrap();
        assert_eq!(next.generation, 2);
        next.finish(ROOT, CPU);
        assert!(activity.inactive(ROOT));
    }

    #[test]
    fn depth_overflow_and_wrong_release_leave_activity_unchanged() {
        let activity = RootActivity::new(ROOT);
        activity.state.set(State::Pinned {
            cpu: CPU,
            generation: 1,
            depth: usize::MAX,
        });
        assert!(activity.enter(ROOT, CPU, false).is_none());
        assert!(matches!(
            activity.state.get(),
            State::Pinned {
                depth: usize::MAX,
                ..
            }
        ));

        let activity = RootActivity::new(ROOT);
        let outer = activity.enter(ROOT, CPU, true).unwrap();
        let nested = activity.enter(ROOT, CPU, false).unwrap();
        let wrong_order = catch_unwind(AssertUnwindSafe(|| outer.finish(ROOT, CPU)));
        assert!(wrong_order.is_err());
        assert!(matches!(
            activity.state.get(),
            State::Pinned { depth: 2, .. }
        ));
        nested.finish(ROOT, CPU);
        assert!(matches!(
            activity.state.get(),
            State::Pinned { depth: 1, .. }
        ));

        let activity = RootActivity::new(ROOT);
        activity.state.set(State::Pinned {
            cpu: CPU,
            generation: 1,
            depth: 0,
        });
        let invalid = RootLease {
            activity: &activity,
            identity: ROOT,
            cpu: CPU,
            generation: 1,
            depth: 0,
        };
        let underflow = catch_unwind(AssertUnwindSafe(|| invalid.finish(ROOT, CPU)));
        assert!(underflow.is_err());
        assert!(matches!(
            activity.state.get(),
            State::Pinned { depth: 0, .. }
        ));
    }

    #[test]
    fn stale_epoch_or_wrong_identity_and_cpu_cannot_release_a_current_pin() {
        let activity = RootActivity::new(ROOT);
        activity.enter(ROOT, CPU, true).unwrap().finish(ROOT, CPU);
        let current = activity.enter(ROOT, CPU, true).unwrap();
        for (identity, cpu, generation) in [(REUSED, CPU, 2), (ROOT, FOREIGN, 2), (ROOT, CPU, 1)] {
            let invalid = RootLease {
                activity: &activity,
                identity: ROOT,
                cpu: CPU,
                generation,
                depth: 1,
            };
            let result = catch_unwind(AssertUnwindSafe(|| invalid.finish(identity, cpu)));
            assert!(result.is_err());
            assert!(matches!(
                activity.state.get(),
                State::Pinned {
                    cpu: CPU,
                    generation: 2,
                    depth: 1
                }
            ));
        }
        current.finish(ROOT, CPU);
        assert!(activity.inactive(ROOT));
    }

    #[test]
    fn exhausted_generation_and_retirement_are_terminal_without_revival() {
        let activity = RootActivity::new(ROOT);
        activity.state.set(State::Inactive {
            generation: u64::MAX - 1,
        });
        let last = activity.enter(ROOT, CPU, true).unwrap();
        assert_eq!(last.generation, u64::MAX);
        assert!(!activity.retire(ROOT));
        assert!(!activity.retire(REUSED));
        let nested = activity.enter(ROOT, CPU, false).unwrap();
        nested.finish(ROOT, CPU);
        last.finish(ROOT, CPU);
        assert!(activity.enter(ROOT, CPU, true).is_none());
        assert!(matches!(
            activity.state.get(),
            State::Inactive {
                generation: u64::MAX
            }
        ));
        assert!(!activity.retire(REUSED));
        assert!(activity.retire(ROOT));
        assert!(!activity.retire(ROOT));
        assert!(!activity.inactive(ROOT));
        assert!(!activity.pinned(ROOT, CPU));
        assert!(activity.enter(ROOT, CPU, true).is_none());
        assert!(activity.enter(REUSED, CPU, true).is_none());
        let reused = RootActivity::new(REUSED);
        assert!(reused.enter(ROOT, CPU, true).is_none());
        reused.enter(REUSED, CPU, true).unwrap().finish(REUSED, CPU);
        assert!(reused.retire(REUSED));
    }

    #[test]
    fn dispatch_requires_the_supplied_physical_owner_and_a_fresh_switch() {
        let activity = RootActivity::new(ROOT);
        for (root, assigned, local, switched) in [
            (ROOT, CPU, FOREIGN, true),
            (ROOT, FOREIGN, CPU, true),
            (REUSED, CPU, CPU, true),
            (ROOT, CPU, CPU, false),
        ] {
            assert!(
                activity
                    .enter_dispatch(root, assigned, local, switched)
                    .is_none()
            );
            assert!(activity.inactive(ROOT));
            assert!(activity.binding(ROOT, CPU).is_none());
        }
        let run = activity.enter_dispatch(ROOT, CPU, CPU, true).unwrap();
        assert_eq!(run.generation, 1);
        let active = activity.binding(ROOT, CPU).unwrap();
        assert_eq!(active.identity(), ROOT);
        assert!(activity.binding(REUSED, CPU).is_none());
        assert!(activity.binding(ROOT, FOREIGN).is_none());
        assert!(activity.enter_dispatch(ROOT, CPU, CPU, false).is_none());
        assert!(activity.enter_dispatch(ROOT, CPU, CPU, true).is_none());
        assert!(
            activity
                .enter_dispatch(ROOT, FOREIGN, FOREIGN, true)
                .is_none()
        );
        assert_eq!(activity.binding(ROOT, CPU), Some(active));
        run.finish(ROOT, CPU);
        assert!(activity.binding(ROOT, CPU).is_none());
    }

    #[test]
    fn checked_copy_preserves_the_slice_but_later_dispatch_replaces_it() {
        let activity = RootActivity::new(ROOT);
        let outer = activity.enter_dispatch(ROOT, CPU, CPU, true).unwrap();
        let first = activity.binding(ROOT, CPU).unwrap();
        let inner = activity.enter(ROOT, CPU, false).unwrap();
        assert_eq!(activity.binding(ROOT, CPU), Some(first));
        assert!(activity.enter(ROOT, FOREIGN, false).is_none());
        assert!(activity.enter(REUSED, CPU, false).is_none());
        assert!(!activity.retire(ROOT));
        inner.finish(ROOT, CPU);
        assert_eq!(activity.binding(ROOT, CPU), Some(first));
        outer.finish(ROOT, CPU);
        assert_eq!(activity.binding(ROOT, CPU), None);
        let next = activity.enter_dispatch(ROOT, CPU, CPU, true).unwrap();
        assert_ne!(activity.binding(ROOT, CPU), Some(first));
        next.finish(ROOT, CPU);
        assert!(activity.retire(ROOT));
        assert!(activity.enter_dispatch(ROOT, CPU, CPU, true).is_none());
        assert!(activity.binding(ROOT, CPU).is_none());
    }

    #[test]
    fn a_local_registration_is_not_a_logical_queue_index() {
        let activity = RootActivity::new(ROOT);
        let owner = 5;
        assert!(activity.enter_dispatch(ROOT, 0, owner, true).is_none());
        let active = activity.enter_dispatch(ROOT, owner, owner, true).unwrap();
        assert!(activity.binding(ROOT, 0).is_none());
        assert!(activity.binding(ROOT, owner).is_some());
        active.finish(ROOT, owner);
        assert!(activity.inactive(ROOT));
    }
}
