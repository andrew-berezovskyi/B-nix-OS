#![no_std]
#![forbid(unsafe_code)]

//! Toolkit focus order for a single window or other independent owner.

use core::num::NonZeroU64;

pub mod confirmation;
pub mod dialog;
pub mod layout;
pub mod scroll;
pub mod semantics;
pub mod tabs;

/// The toolkit assigns a fresh identity whenever it recreates a widget.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WidgetId(pub NonZeroU64);

/// The toolkit assigns a fresh identity for each modal lifetime.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ModalId(pub NonZeroU64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Target {
    pub id: WidgetId,
    /// None belongs to the window outside a modal.
    pub modal: Option<ModalId>,
    pub visible: bool,
    pub enabled: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Forward,
    Backward,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Edge {
    First,
    Last,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    TargetCapacity,
    DuplicateTarget,
    ModalCapacity,
    DuplicateModal,
    UnexpectedModal,
    IneligibleTarget,
}

#[derive(Clone, Copy)]
struct Modal {
    id: ModalId,
    previous: Option<WidgetId>,
}

pub struct Focus<const TARGETS: usize, const MODALS: usize> {
    targets: [Option<Target>; TARGETS],
    count: usize,
    modals: [Option<Modal>; MODALS],
    depth: usize,
    current: Option<WidgetId>,
    explicit: bool,
}

impl<const TARGETS: usize, const MODALS: usize> Default for Focus<TARGETS, MODALS> {
    fn default() -> Self {
        Self {
            targets: [None; TARGETS],
            count: 0,
            modals: [None; MODALS],
            depth: 0,
            current: None,
            explicit: false,
        }
    }
}

impl<const TARGETS: usize, const MODALS: usize> Focus<TARGETS, MODALS> {
    pub fn current(&self) -> Option<WidgetId> {
        self.current
    }

    /// Update tab order as one operation. Preserve an eligible current widget
    /// by identity even if its position changed. If it became ineligible,
    /// focus the first eligible widget in the active scope.
    pub fn replace_targets(&mut self, order: &[Target]) -> Result<(), Error> {
        if order.len() > TARGETS {
            return Err(Error::TargetCapacity);
        }
        for (index, target) in order.iter().enumerate() {
            if order[..index].iter().any(|earlier| earlier.id == target.id) {
                return Err(Error::DuplicateTarget);
            }
        }
        for (slot, target) in self.targets.iter_mut().zip(order.iter().copied()) {
            *slot = Some(target);
        }
        self.targets[order.len()..].fill(None);
        self.count = order.len();
        self.restore(self.current);
        Ok(())
    }

    fn explicitly_focused(&self, id: WidgetId) -> bool {
        self.explicit && self.current == Some(id)
    }

    pub fn focus(&mut self, id: WidgetId) -> Result<(), Error> {
        if self.position(id).is_none() {
            return Err(Error::IneligibleTarget);
        }
        self.current = Some(id);
        self.explicit = true;
        Ok(())
    }

    /// Visit the next eligible widget, wrapping within the active scope.
    pub fn step(&mut self, direction: Direction) -> Option<WidgetId> {
        let mut index = self.current.and_then(|id| self.position(id));
        for _ in 0..self.count {
            let next = match (direction, index) {
                (Direction::Forward, Some(index)) if index + 1 < self.count => index + 1,
                (Direction::Forward, _) => 0,
                (Direction::Backward, Some(index)) if index > 0 => index - 1,
                (Direction::Backward, _) => self.count - 1,
            };
            if let Some(target) = self.targets[next].filter(|target| self.eligible(*target)) {
                self.current = Some(target.id);
                self.explicit = true;
                return self.current;
            }
            index = Some(next);
        }
        self.current = None;
        self.explicit = false;
        None
    }

    /// Move to the first or last eligible target in the active scope.
    /// Controls can route Home and End here when those keys belong to
    /// their focus navigation. An empty scope has no destination.
    pub fn focus_edge(&mut self, edge: Edge) -> Option<WidgetId> {
        let mut eligible = self.targets[..self.count]
            .iter()
            .flatten()
            .copied()
            .filter(|&target| self.eligible(target));
        let target = match edge {
            Edge::First => eligible.next(),
            Edge::Last => eligible.next_back(),
        };
        self.current = target.map(|target| target.id);
        self.explicit = false;
        self.current
    }

    /// Enter a new scope. An empty modal still captures focus traversal.
    /// The caller may explicitly focus a preferred eligible control afterward.
    pub fn open_modal(&mut self, id: ModalId) -> Result<(), Error> {
        if self.depth == MODALS {
            return Err(Error::ModalCapacity);
        }
        if self.modals[..self.depth]
            .iter()
            .flatten()
            .any(|modal| modal.id == id)
        {
            return Err(Error::DuplicateModal);
        }
        self.modals[self.depth] = Some(Modal {
            id,
            previous: self.current,
        });
        self.depth += 1;
        self.explicit = false;
        self.restore(None);
        Ok(())
    }

    /// Close the active modal and restore the saved widget if still eligible.
    /// When it is gone or ineligible, select the first eligible widget.
    pub fn close_modal(&mut self, id: ModalId) -> Result<(), Error> {
        let index = self.depth.checked_sub(1).ok_or(Error::UnexpectedModal)?;
        let modal = self.modals[index]
            .filter(|modal| modal.id == id)
            .ok_or(Error::UnexpectedModal)?;
        self.modals[index] = None;
        self.depth = index;
        self.explicit = false;
        self.restore(modal.previous);
        Ok(())
    }

    fn restore(&mut self, previous: Option<WidgetId>) {
        self.current = previous.filter(|&id| self.position(id).is_some());
        if self.current.is_none() {
            self.focus_edge(Edge::First);
        }
    }

    fn position(&self, id: WidgetId) -> Option<usize> {
        self.targets[..self.count].iter().position(|target| {
            target.is_some_and(|target| target.id == id && self.eligible(target))
        })
    }

    fn eligible(&self, target: Target) -> bool {
        target.enabled && self.visible_in_active_scope(target)
    }

    fn visible_in_active_scope(&self, target: Target) -> bool {
        let active = self
            .depth
            .checked_sub(1)
            .and_then(|index| self.modals[index])
            .map(|modal| modal.id);
        target.visible && target.modal == active
    }
}

#[cfg(test)]
mod tests;
