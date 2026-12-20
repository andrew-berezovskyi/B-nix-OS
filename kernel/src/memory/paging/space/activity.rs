//! Ordinary scoped root activity. The BSP's existing CR3 and IRQ checks
//! decide entry. A lease may end only after the caller restores its root.

use core::cell::Cell;

pub(crate) struct RootActivity {
    depth: Cell<usize>,
}

impl RootActivity {
    pub(crate) const fn new() -> Self {
        Self {
            depth: Cell::new(0),
        }
    }

    pub(crate) fn inactive(&self) -> bool {
        self.depth.get() == 0
    }

    pub(crate) fn enter(&self, switched: bool) -> Option<RootLease<'_>> {
        let depth = self.depth.get();
        // Selecting a new root starts the outer scope. Selecting an already
        // active root is valid only inside that scope (checked user copies).
        if (depth == 0) != switched {
            return None;
        }
        let depth = depth.checked_add(1)?;
        self.depth.set(depth);
        Some(RootLease {
            activity: self,
            depth,
        })
    }
}

/// The kernel must complete the existing local CR3 restoration before
/// finishing this lease. An automatic Drop could release activity too soon.
#[must_use]
pub(crate) struct RootLease<'a> {
    activity: &'a RootActivity,
    depth: usize,
}

impl RootLease<'_> {
    pub(crate) fn finish(self) {
        assert_eq!(
            self.activity.depth.get(),
            self.depth,
            "root activation scope changed"
        );
        let next = self
            .depth
            .checked_sub(1)
            .expect("root activation depth underflow");
        self.activity.depth.set(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    #[test]
    fn outer_activation_allows_only_matching_nested_scopes() {
        let activity = RootActivity::new();
        assert!(activity.inactive());
        assert!(activity.enter(false).is_none());
        let outer = activity.enter(true).unwrap();
        assert!(!activity.inactive());
        assert!(activity.enter(true).is_none());
        let nested = activity.enter(false).unwrap();
        assert_eq!(activity.depth.get(), 2);
        nested.finish();
        assert_eq!(activity.depth.get(), 1);
        outer.finish();
        assert!(activity.inactive());
        // The physical root can be selected again only as a fresh outer scope.
        activity.enter(true).unwrap().finish();
        assert!(activity.inactive());
    }

    #[test]
    fn depth_overflow_and_wrong_release_leave_activity_unchanged() {
        let activity = RootActivity::new();
        activity.depth.set(usize::MAX);
        assert!(activity.enter(false).is_none());
        assert_eq!(activity.depth.get(), usize::MAX);

        let activity = RootActivity::new();
        let outer = activity.enter(true).unwrap();
        let nested = activity.enter(false).unwrap();
        let wrong_order = catch_unwind(AssertUnwindSafe(|| outer.finish()));
        assert!(wrong_order.is_err());
        assert_eq!(activity.depth.get(), 2);
        nested.finish();
        assert_eq!(activity.depth.get(), 1);

        let activity = RootActivity::new();
        let invalid = RootLease {
            activity: &activity,
            depth: 0,
        };
        let underflow = catch_unwind(AssertUnwindSafe(|| invalid.finish()));
        assert!(underflow.is_err());
        assert!(activity.inactive());
    }
}
