//! Bounded, manually activated Toolkit tabs for Files and Terminal.

use core::num::NonZeroU64;

use crate::{Direction, Edge, Error, Focus, Target, WidgetId};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Tab {
    pub id: WidgetId,
    pub enabled: bool,
}

pub struct Tabs<const CAPACITY: usize> {
    focus: Focus<CAPACITY, 0>,
    active: Option<WidgetId>,
}

impl<const CAPACITY: usize> Default for Tabs<CAPACITY> {
    fn default() -> Self {
        Self {
            focus: Focus::default(),
            active: None,
        }
    }
}

impl<const CAPACITY: usize> Tabs<CAPACITY> {
    pub fn focused(&self) -> Option<WidgetId> {
        self.focus.current()
    }

    pub const fn active(&self) -> Option<WidgetId> {
        self.active
    }

    /// Replace visual and traversal order together. Surviving focus and
    /// active identities keep their own state. If the active tab is no
    /// longer eligible, the resulting focused tab becomes active.
    /// Invalid replacement leaves both identities and traversal unchanged.
    pub fn replace_tabs(&mut self, tabs: &[Tab]) -> Result<(), Error> {
        if tabs.len() > CAPACITY {
            return Err(Error::TargetCapacity);
        }
        let mut targets = [Target {
            id: WidgetId(NonZeroU64::MIN),
            modal: None,
            visible: true,
            enabled: false,
        }; CAPACITY];
        for (target, tab) in targets.iter_mut().zip(tabs) {
            target.id = tab.id;
            target.enabled = tab.enabled;
        }
        self.focus.replace_targets(&targets[..tabs.len()])?;
        if self
            .active
            .is_none_or(|id| self.focus.position(id).is_none())
        {
            self.active = self.focus.current();
        }
        Ok(())
    }

    /// Move keyboard focus without changing the active pane or session.
    pub fn step(&mut self, direction: Direction) -> Option<WidgetId> {
        self.focus.step(direction)
    }

    /// Home and End focus an eligible edge tab without activating its pane.
    pub fn focus_edge(&mut self, edge: Edge) -> Option<WidgetId> {
        self.focus.focus_edge(edge)
    }

    /// Activate the currently focused tab. None signifies an empty strip
    /// or a strip containing only disabled tabs.
    pub fn activate_focused(&mut self) -> Option<WidgetId> {
        self.active = self.focus.current();
        self.active
    }

    /// For explicit activation such as a pointer click, set both focus and
    /// selection to the same enabled tab.
    pub fn activate(&mut self, id: WidgetId) -> Result<(), Error> {
        self.focus.focus(id)?;
        self.active = Some(id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widget(id: u64) -> WidgetId {
        WidgetId(NonZeroU64::new(id).unwrap())
    }

    fn tab(id: u64, enabled: bool) -> Tab {
        Tab {
            id: widget(id),
            enabled,
        }
    }

    #[test]
    fn home_and_end_skip_disabled_edges_and_leave_the_active_pane() {
        let mut tabs = Tabs::<4>::default();
        tabs.replace_tabs(&[tab(19, false), tab(12, true), tab(2, true), tab(24, false)])
            .unwrap();
        assert_eq!(tabs.focus_edge(Edge::Last), Some(widget(2)));
        assert_eq!(tabs.active(), Some(widget(12)));
        assert_eq!(tabs.focus_edge(Edge::First), Some(widget(12)));
        assert_eq!(tabs.focus_edge(Edge::Last), Some(widget(2)));
        assert_eq!(tabs.activate_focused(), Some(widget(2)));
        tabs.replace_tabs(&[tab(19, false), tab(24, false)])
            .unwrap();
        assert_eq!(tabs.focus_edge(Edge::First), None);
        assert_eq!(tabs.focus_edge(Edge::Last), None);
        assert_eq!(tabs.active(), None);
    }

    #[test]
    fn wraps_and_skips_disabled_without_switching_the_active_pane() {
        let mut tabs = Tabs::<3>::default();
        tabs.replace_tabs(&[tab(1, true), tab(2, false), tab(3, true)])
            .unwrap();
        assert_eq!(tabs.active(), Some(widget(1)));
        assert_eq!(tabs.step(Direction::Forward), Some(widget(3)));
        assert_eq!(tabs.step(Direction::Forward), Some(widget(1)));
        assert_eq!(tabs.step(Direction::Backward), Some(widget(3)));
        assert_eq!(tabs.active(), Some(widget(1)));
        assert_eq!(tabs.activate_focused(), Some(widget(3)));
        assert_eq!(tabs.active(), Some(widget(3)));
        assert_eq!(tabs.activate(widget(2)), Err(Error::IneligibleTarget));
        assert_eq!(tabs.active(), Some(widget(3)));
        tabs.activate(widget(1)).unwrap();
        assert_eq!(
            (tabs.active(), tabs.focused()),
            (Some(widget(1)), Some(widget(1)))
        );
    }

    #[test]
    fn preserves_distinct_identities_after_reordering_and_falls_back_after_removal() {
        let mut tabs = Tabs::<3>::default();
        tabs.replace_tabs(&[tab(1, true), tab(2, true), tab(3, true)])
            .unwrap();
        tabs.step(Direction::Forward);
        tabs.replace_tabs(&[tab(3, true), tab(2, true), tab(1, true)])
            .unwrap();
        assert_eq!(
            (tabs.active(), tabs.focused()),
            (Some(widget(1)), Some(widget(2)))
        );
        tabs.replace_tabs(&[tab(3, true), tab(2, true)]).unwrap();
        assert_eq!(
            (tabs.active(), tabs.focused()),
            (Some(widget(2)), Some(widget(2)))
        );
        tabs.replace_tabs(&[tab(2, false), tab(3, true)]).unwrap();
        assert_eq!(
            (tabs.active(), tabs.focused()),
            (Some(widget(3)), Some(widget(3)))
        );
    }

    #[test]
    fn rejects_invalid_replacements_and_stale_clicks_without_changes() {
        let mut tabs = Tabs::<2>::default();
        tabs.replace_tabs(&[tab(1, true), tab(2, true)]).unwrap();
        tabs.step(Direction::Forward);
        assert_eq!(
            tabs.replace_tabs(&[tab(3, true), tab(3, false)]),
            Err(Error::DuplicateTarget)
        );
        assert_eq!(
            tabs.replace_tabs(&[tab(1, true), tab(2, true), tab(3, true)]),
            Err(Error::TargetCapacity)
        );
        assert_eq!(tabs.activate(widget(3)), Err(Error::IneligibleTarget));
        assert_eq!(
            (tabs.active(), tabs.focused()),
            (Some(widget(1)), Some(widget(2)))
        );
        assert_eq!(tabs.step(Direction::Forward), Some(widget(1)));
    }

    #[test]
    fn has_no_active_or_focused_tab_when_empty_or_disabled() {
        let mut empty = Tabs::<0>::default();
        empty.replace_tabs(&[]).unwrap();
        assert_eq!(empty.step(Direction::Backward), None);
        assert_eq!(empty.activate_focused(), None);
        let mut tabs = Tabs::<1>::default();
        tabs.replace_tabs(&[tab(1, true)]).unwrap();
        tabs.replace_tabs(&[tab(1, false)]).unwrap();
        assert_eq!((tabs.active(), tabs.focused()), (None, None));
        assert_eq!(tabs.step(Direction::Forward), None);
        tabs.replace_tabs(&[]).unwrap();
        assert_eq!(tabs.activate_focused(), None);
    }
}
