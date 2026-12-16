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
}

pub struct Navigation<const CAPACITY: usize> {
    paths: [Option<AbsolutePath>; CAPACITY],
    head: usize,
    count: usize,
    current: usize,
}

impl<const CAPACITY: usize> Navigation<CAPACITY> {
    pub fn new(opened: AbsolutePath) -> Result<Self, NavigationError> {
        if CAPACITY == 0 {
            return Err(NavigationError::Disabled);
        }
        let mut paths = [const { None }; CAPACITY];
        paths[0] = Some(opened);
        Ok(Self {
            paths,
            head: 0,
            count: 1,
            current: 0,
        })
    }

    pub fn current(&self) -> &AbsolutePath {
        self.path(self.current)
    }

    /// Return a path to try opening. The active directory remains unchanged.
    pub fn target(&self, direction: Direction) -> Option<&AbsolutePath> {
        self.position(direction).map(|position| self.path(position))
    }

    /// Record the completed open for a back or forward request. Failed,
    /// unavailable or mismatched requests leave the active directory intact.
    pub fn confirm_history(
        &mut self,
        direction: Direction,
        opened: &AbsolutePath,
    ) -> Result<(), NavigationError> {
        let next = self.position(direction).ok_or(NavigationError::NoTarget)?;
        if self.path(next).as_str() != opened.as_str() {
            return Err(NavigationError::UnexpectedPath);
        }
        self.current = next;
        Ok(())
    }

    /// Record a newly opened directory. A duplicate of the active path leaves
    /// its history intact. Other visits discard the forward branch.
    pub fn visit(&mut self, opened: AbsolutePath) -> bool {
        if self.current().as_str() == opened.as_str() {
            return false;
        }
        let retained = self.current + 1;
        for discarded in retained..self.count {
            let index = self.index(discarded);
            self.paths[index] = None;
        }
        self.count = retained;
        if self.count == CAPACITY {
            self.head = self.index(1);
            self.count -= 1;
        }
        let index = self.index(self.count);
        self.paths[index] = Some(opened);
        self.current = self.count;
        self.count += 1;
        true
    }

    fn path(&self, position: usize) -> &AbsolutePath {
        self.paths[self.index(position)]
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
