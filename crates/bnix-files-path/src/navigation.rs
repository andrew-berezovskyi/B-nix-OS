//! Bounded navigation history for one Files pane.
//!
//! The VFS caller confirms successful directory opens before updating this
//! model. History does not validate existence or grant access to a path.

use crate::AbsolutePath;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Back,
    Forward,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NavigationError {
    Disabled,
    NoTarget,
    UnexpectedPath,
    UnexpectedDirectory,
}

struct Visit<State> {
    path: AbsolutePath,
    state: State,
}

/// Navigation and optional per-visit state for one independently owned pane.
pub struct Navigation<const CAPACITY: usize, State = ()> {
    visits: [Option<Visit<State>>; CAPACITY],
    head: usize,
    count: usize,
    current: usize,
}

impl<const CAPACITY: usize> Navigation<CAPACITY> {
    pub fn new(opened: AbsolutePath) -> Result<Self, NavigationError> {
        Self::with_state(opened, ())
    }

    pub fn confirm_history(
        &mut self,
        direction: Direction,
        opened: &AbsolutePath,
    ) -> Result<(), NavigationError> {
        self.confirm_history_matching(direction, opened, |_| true)
    }

    pub fn visit(&mut self, opened: AbsolutePath) -> bool {
        self.visit_with_state(opened, ())
    }
}

impl<const CAPACITY: usize, State> Navigation<CAPACITY, State> {
    pub fn with_state(opened: AbsolutePath, state: State) -> Result<Self, NavigationError> {
        if CAPACITY == 0 {
            return Err(NavigationError::Disabled);
        }
        let mut visits = [const { None }; CAPACITY];
        visits[0] = Some(Visit {
            path: opened,
            state,
        });
        Ok(Self {
            visits,
            head: 0,
            count: 1,
            current: 0,
        })
    }

    pub fn current(&self) -> &AbsolutePath {
        &self.entry(self.current).path
    }

    pub fn current_state(&self) -> &State {
        &self.entry(self.current).state
    }

    pub fn current_state_mut(&mut self) -> &mut State {
        let index = self.index(self.current);
        &mut self.visits[index]
            .as_mut()
            .expect("populated navigation entry")
            .state
    }

    /// Return a path to try opening. The active directory remains unchanged.
    pub fn target(&self, direction: Direction) -> Option<&AbsolutePath> {
        self.position(direction)
            .map(|position| &self.entry(position).path)
    }

    /// Record a successful history open only when the normalized path and
    /// caller-provided identity check both match the stored visit. Errors
    /// leave the active visit and both branches intact.
    pub fn confirm_history_matching(
        &mut self,
        direction: Direction,
        opened: &AbsolutePath,
        matches_directory: impl FnOnce(&State) -> bool,
    ) -> Result<(), NavigationError> {
        let next = self.position(direction).ok_or(NavigationError::NoTarget)?;
        let visit = self.entry(next);
        if visit.path.as_str() != opened.as_str() {
            return Err(NavigationError::UnexpectedPath);
        }
        if !matches_directory(&visit.state) {
            return Err(NavigationError::UnexpectedDirectory);
        }
        self.current = next;
        Ok(())
    }

    /// Record a newly opened directory and its initial state. A duplicate
    /// active path keeps its stored state and forward branch. The caller can
    /// explicitly refresh that state after revalidating the active directory.
    pub fn visit_with_state(&mut self, opened: AbsolutePath, state: State) -> bool {
        if self.current().as_str() == opened.as_str() {
            return false;
        }
        let retained = self.current + 1;
        for discarded in retained..self.count {
            let index = self.index(discarded);
            self.visits[index] = None;
        }
        self.count = retained;
        if self.count == CAPACITY {
            self.head = self.index(1);
            self.count -= 1;
        }
        let index = self.index(self.count);
        self.visits[index] = Some(Visit {
            path: opened,
            state,
        });
        self.current = self.count;
        self.count += 1;
        true
    }

    fn entry(&self, position: usize) -> &Visit<State> {
        self.visits[self.index(position)]
            .as_ref()
            .expect("populated navigation entry")
    }

    fn index(&self, position: usize) -> usize {
        let tail = CAPACITY - self.head;
        if position < tail {
            self.head + position
        } else {
            position - tail
        }
    }

    fn position(&self, direction: Direction) -> Option<usize> {
        match direction {
            Direction::Back => self.current.checked_sub(1),
            Direction::Forward => Some(self.current + 1).filter(|&next| next < self.count),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(text: &str) -> AbsolutePath {
        AbsolutePath::normalize(text.as_bytes()).unwrap()
    }

    #[test]
    fn restores_visit_state_only_for_the_confirmed_directory_identity() {
        let mut tab = Navigation::<2, _>::with_state(path("/one"), (1, "root")).unwrap();
        let other = Navigation::<2, _>::with_state(path("/one"), (1, "other tab")).unwrap();
        assert!(tab.visit_with_state(path("/two"), (2, "")));
        tab.current_state_mut().1 = "filter";
        assert_eq!(
            tab.confirm_history_matching(Direction::Back, &path("/one"), |state| state.0 == 99),
            Err(NavigationError::UnexpectedDirectory)
        );
        assert_eq!(tab.current_state(), &(2, "filter"));
        tab.confirm_history_matching(Direction::Back, &path("/one"), |state| state.0 == 1)
            .unwrap();
        assert_eq!(tab.current_state(), &(1, "root"));
        assert!(!tab.visit_with_state(path("/one"), (1, "replacement")));
        assert_eq!(tab.current_state(), &(1, "root"));
        tab.confirm_history_matching(Direction::Forward, &path("/two"), |state| state.0 == 2)
            .unwrap();
        assert_eq!(tab.current_state(), &(2, "filter"));
        assert_eq!(other.current_state(), &(1, "other tab"));
        assert!(tab.visit_with_state(path("/three"), (3, "fresh")));
        tab.confirm_history_matching(Direction::Back, &path("/two"), |state| state.0 == 2)
            .unwrap();
        assert!(tab.target(Direction::Back).is_none());
    }

    #[test]
    fn previews_without_committing_and_rejects_mismatched_open() {
        let mut pane = Navigation::<3>::new(path("/one")).unwrap();
        pane.visit(path("/two"));
        assert_eq!(pane.target(Direction::Back).unwrap().as_str(), "/one");
        assert_eq!(pane.current().as_str(), "/two");
        assert_eq!(
            pane.confirm_history(Direction::Back, &path("/else")),
            Err(NavigationError::UnexpectedPath)
        );
        assert_eq!(pane.current().as_str(), "/two");
        assert_eq!(
            pane.confirm_history(Direction::Forward, &path("/else")),
            Err(NavigationError::NoTarget)
        );
        pane.confirm_history(Direction::Back, &path("//one"))
            .unwrap();
        assert_eq!(pane.current().as_str(), "/one");
        pane.confirm_history(Direction::Forward, &path("/two"))
            .unwrap();
        assert_eq!(pane.current().as_str(), "/two");
    }

    #[test]
    fn wraps_evicts_oldest_and_discards_forward_branch_on_new_visit() {
        let mut pane = Navigation::<3>::new(path("/one")).unwrap();
        for opened in ["/two", "/three", "/four", "/five"] {
            assert!(pane.visit(path(opened)));
        }
        pane.confirm_history(Direction::Back, &path("/four"))
            .unwrap();
        pane.confirm_history(Direction::Back, &path("/three"))
            .unwrap();
        assert!(pane.target(Direction::Back).is_none());
        assert_eq!(pane.target(Direction::Forward).unwrap().as_str(), "/four");
        assert!(!pane.visit(path("/three/.")));
        assert_eq!(pane.target(Direction::Forward).unwrap().as_str(), "/four");
        assert!(pane.visit(path("/six")));
        assert!(pane.target(Direction::Forward).is_none());
        pane.confirm_history(Direction::Back, &path("/three"))
            .unwrap();
        assert_eq!(pane.target(Direction::Forward).unwrap().as_str(), "/six");
    }

    #[test]
    fn handles_single_slot_and_independent_panes() {
        assert!(matches!(
            Navigation::<0>::new(path("/")),
            Err(NavigationError::Disabled)
        ));
        let mut left = Navigation::<1>::new(path("/left")).unwrap();
        let right = Navigation::<2>::new(path("/right")).unwrap();
        left.visit(path("/other"));
        left.visit(path("/last"));
        assert_eq!(left.current().as_str(), "/last");
        assert!(left.target(Direction::Back).is_none());
        assert_eq!(right.current().as_str(), "/right");
    }

    #[test]
    fn parent_is_lexical_and_preserves_root_and_utf8() {
        assert_eq!(path("/").parent(), None);
        assert_eq!(path("/first").parent(), Some("/"));
        assert_eq!(path("/first/second").parent(), Some("/first"));
        assert_eq!(path("/\u{0416}/\u{1f680}").parent(), Some("/\u{0416}"));
    }
}
