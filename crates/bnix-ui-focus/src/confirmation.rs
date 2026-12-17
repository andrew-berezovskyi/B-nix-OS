//! One-shot confirmation for a caller-owned action and stable target.

use crate::{
    ModalId, WidgetId,
    dialog::{Dialog, Dialogs, Effect as DialogEffect, Key, OpenError as DialogOpenError},
    semantics::{Action, Descriptor, Name, Projection, Role},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Button<'a> {
    pub id: WidgetId,
    pub label: Name<'a>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Controls<'a> {
    pub modal: ModalId,
    pub cancel: Button<'a>,
    pub confirm: Button<'a>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpenError {
    DuplicateControl,
    CancelUnavailable,
    ConfirmUnavailable,
    Dialog(DialogOpenError),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Effect<T> {
    None,
    FocusChanged(WidgetId),
    Cancelled,
    TargetChanged,
    Confirmed(T),
}

/// Review bound to fresh modal and widget identities and one stable action
/// token. The owner must supply the actual current target at activation time.
/// A confirmation is input intent. The caller still owns any authorization
/// and operation, including rejection if the target is no longer live.
pub struct Confirmation<'a, T> {
    controls: Controls<'a>,
    pending: Option<T>,
}

impl<'a, T: Eq> Confirmation<'a, T> {
    pub fn open<const TARGETS: usize, const MODALS: usize>(
        dialogs: &mut Dialogs<TARGETS, MODALS>,
        controls: Controls<'a>,
        target: T,
    ) -> Result<Self, OpenError> {
        if controls.cancel.id == controls.confirm.id {
            return Err(OpenError::DuplicateControl);
        }
        let focus = dialogs.focus_owner();
        let mut targets = focus.targets[..focus.count]
            .iter()
            .flatten()
            .filter(|target| target.modal == Some(controls.modal) && target.visible);
        if !targets
            .clone()
            .any(|target| target.id == controls.cancel.id && target.enabled)
        {
            return Err(OpenError::CancelUnavailable);
        }
        if !targets.any(|target| target.id == controls.confirm.id) {
            return Err(OpenError::ConfirmUnavailable);
        }
        dialogs
            .open(Dialog {
                id: controls.modal,
                initial: Some(controls.cancel.id),
                default: None,
                allow_cancel: true,
            })
            .map_err(OpenError::Dialog)?;
        Ok(Self {
            controls,
            pending: Some(target),
        })
    }

    /// Accessible button labels for the same controls used by routing.
    pub fn descriptors(&self) -> [Descriptor<'a>; 2] {
        [self.controls.cancel, self.controls.confirm].map(|button| Descriptor {
            id: button.id,
            name: button.label,
            role: Role::Button,
        })
    }

    /// Route keyboard input only while this confirmation owns the modal.
    /// A focused Confirm requires explicit focus or navigation before Enter.
    /// Automatic focus recovery after a target refresh never grants it.
    pub fn key<const TARGETS: usize, const MODALS: usize>(
        &mut self,
        dialogs: &mut Dialogs<TARGETS, MODALS>,
        key: Key,
        current_target: Option<&T>,
    ) -> Effect<T> {
        if !self.active(dialogs, self.controls.modal) {
            return Effect::None;
        }
        match dialogs.handle(key) {
            DialogEffect::None => Effect::None,
            DialogEffect::FocusChanged(id) => Effect::FocusChanged(id),
            DialogEffect::CancelRequested(_) => self.finish(dialogs, false, current_target),
            DialogEffect::Activate { dialog, control } => {
                if control == self.controls.confirm.id
                    && !dialogs.focus_owner().explicitly_focused(control)
                {
                    return Effect::None;
                }
                self.activate(dialogs, dialog, control, current_target)
            }
        }
    }

    /// Use a current pointer target or accessibility action addressed to this
    /// modal and control. Stale, ineligible and unrelated controls are ignored.
    pub fn activate<const TARGETS: usize, const MODALS: usize>(
        &mut self,
        dialogs: &mut Dialogs<TARGETS, MODALS>,
        modal: ModalId,
        control: WidgetId,
        current_target: Option<&T>,
    ) -> Effect<T> {
        if !self.active(dialogs, modal) {
            return Effect::None;
        }
        let descriptors = self.descriptors();
        let eligible = Projection::new(dialogs.focus_owner(), &descriptors)
            .is_ok_and(|projection| projection.allows(control, Action::Activate));
        if !eligible {
            return Effect::None;
        }
        self.finish(dialogs, control == self.controls.confirm.id, current_target)
    }

    fn active<const TARGETS: usize, const MODALS: usize>(
        &self,
        dialogs: &Dialogs<TARGETS, MODALS>,
        modal: ModalId,
    ) -> bool {
        self.pending.is_some() && modal == self.controls.modal && dialogs.active() == Some(modal)
    }

    fn finish<const TARGETS: usize, const MODALS: usize>(
        &mut self,
        dialogs: &mut Dialogs<TARGETS, MODALS>,
        confirm: bool,
        current_target: Option<&T>,
    ) -> Effect<T> {
        dialogs
            .close(self.controls.modal)
            .expect("active confirmation scope");
        let target = self.pending.take().expect("unresolved confirmation");
        if !confirm {
            Effect::Cancelled
        } else if current_target == Some(&target) {
            Effect::Confirmed(target)
        } else {
            Effect::TargetChanged
        }
    }
}

#[cfg(test)]
mod tests;
