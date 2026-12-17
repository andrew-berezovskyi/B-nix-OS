//! Modal keyboard policy for one Toolkit focus owner.

use crate::{Direction, Error as FocusError, Focus, ModalId, Target, WidgetId};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Dialog {
    pub id: ModalId,
    /// Preferred initial control. An unavailable value falls back to the
    /// first eligible control in this scope.
    pub initial: Option<WidgetId>,
    /// If specified, Enter may invoke only this default control. An invalid
    /// or disabled default never falls through to a different action.
    pub default: Option<WidgetId>,
    pub allow_cancel: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    Tab,
    BackTab,
    Enter,
    Escape,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Effect {
    None,
    FocusChanged(WidgetId),
    Activate { dialog: ModalId, control: WidgetId },
    CancelRequested(ModalId),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenError {
    NoEligibleControl,
    Focus(FocusError),
}

pub struct Dialogs<const TARGETS: usize, const MODALS: usize> {
    focus: Focus<TARGETS, MODALS>,
    dialogs: [Option<Dialog>; MODALS],
}

impl<const TARGETS: usize, const MODALS: usize> Default for Dialogs<TARGETS, MODALS> {
    fn default() -> Self {
        Self {
            focus: Focus::default(),
            dialogs: [None; MODALS],
        }
    }
}

impl<const TARGETS: usize, const MODALS: usize> Dialogs<TARGETS, MODALS> {
    pub fn replace_targets(&mut self, targets: &[Target]) -> Result<(), FocusError> {
        self.focus.replace_targets(targets)
    }

    pub fn focus(&mut self, id: WidgetId) -> Result<(), FocusError> {
        self.focus.focus(id)
    }

    pub(crate) fn focus_owner(&self) -> &Focus<TARGETS, MODALS> {
        &self.focus
    }

    pub fn focused(&self) -> Option<WidgetId> {
        self.focus.current()
    }

    pub fn active(&self) -> Option<ModalId> {
        self.active_dialog().map(|dialog| dialog.id)
    }

    /// Open only a scope with at least one visible, enabled control.
    /// A failed open preserves the enclosing scope and its focus.
    pub fn open(&mut self, dialog: Dialog) -> Result<(), OpenError> {
        if !self.focus.targets[..self.focus.count]
            .iter()
            .flatten()
            .any(|target| target.modal == Some(dialog.id) && target.visible && target.enabled)
        {
            return Err(OpenError::NoEligibleControl);
        }
        self.focus.open_modal(dialog.id).map_err(OpenError::Focus)?;
        self.dialogs[self.focus.depth - 1] = Some(dialog);
        if let Some(initial) = dialog.initial
            && self.focus.position(initial).is_some()
        {
            self.focus.focus(initial).expect("eligible dialog control");
        }
        Ok(())
    }

    /// Close only the active modal. The previous focus owner restores the
    /// saved identity if it remains eligible, with its ordinary fallback.
    pub fn close(&mut self, id: ModalId) -> Result<(), FocusError> {
        self.focus.close_modal(id)?;
        self.dialogs[self.focus.depth] = None;
        Ok(())
    }

    /// Route dialog keyboard input. Activation and cancellation are requests
    /// to the dialog owner. The owner explicitly closes on accepted actions.
    /// An empty active scope after target refresh remains trapped.
    pub fn handle(&mut self, key: Key) -> Effect {
        let Some(dialog) = self.active_dialog() else {
            return Effect::None;
        };
        match key {
            Key::Tab | Key::BackTab => {
                let previous = self.focus.current();
                let direction = if key == Key::Tab {
                    Direction::Forward
                } else {
                    Direction::Backward
                };
                self.focus
                    .step(direction)
                    .filter(|&next| Some(next) != previous)
                    .map_or(Effect::None, Effect::FocusChanged)
            }
            Key::Enter => dialog
                .default
                .or_else(|| self.focus.current())
                .filter(|&control| self.focus.position(control).is_some())
                .map_or(Effect::None, |control| Effect::Activate {
                    dialog: dialog.id,
                    control,
                }),
            Key::Escape if dialog.allow_cancel => Effect::CancelRequested(dialog.id),
            Key::Escape => Effect::None,
        }
    }

    fn active_dialog(&self) -> Option<Dialog> {
        self.focus
            .depth
            .checked_sub(1)
            .and_then(|index| self.dialogs[index])
    }
}

#[cfg(test)]
mod tests;
