//! Semantic projection for the focus targets in one toolkit view.

use crate::{Focus, WidgetId};

pub const MAX_NAME_BYTES: usize = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NameError;

/// A borrowed human-facing label. The caller supplies the visible control
/// label or its accessible equivalent, with no text value or private data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Name<'a>(&'a str);

impl<'a> Name<'a> {
    pub fn new(label: &'a str) -> Result<Self, NameError> {
        if label.len() > MAX_NAME_BYTES
            || label.trim().is_empty()
            || label.chars().any(char::is_control)
        {
            return Err(NameError);
        }
        Ok(Self(label))
    }

    pub const fn as_str(self) -> &'a str {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Button,
    Toggle {
        checked: bool,
    },
    Tab {
        selected: bool,
    },
    ListItem {
        selected: bool,
    },
    TextField,
    Slider {
        can_decrease: bool,
        can_increase: bool,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Focus,
    Activate,
    Decrease,
    Increase,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Descriptor<'a> {
    pub id: WidgetId,
    pub name: Name<'a>,
    pub role: Role,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Control<'a> {
    pub descriptor: Descriptor<'a>,
    pub enabled: bool,
    pub focused: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Capacity,
    DuplicateWidget,
}

/// A borrowed description of focus targets in the current view and modal
/// scope. The focus owner remains the authority for focus order and scope.
pub struct Projection<'a, const TARGETS: usize, const MODALS: usize> {
    focus: &'a Focus<TARGETS, MODALS>,
    descriptors: &'a [Descriptor<'a>],
}

impl<'a, const TARGETS: usize, const MODALS: usize> Projection<'a, TARGETS, MODALS> {
    pub fn new(
        focus: &'a Focus<TARGETS, MODALS>,
        descriptors: &'a [Descriptor<'a>],
    ) -> Result<Self, Error> {
        if descriptors.len() > TARGETS {
            return Err(Error::Capacity);
        }
        for (index, descriptor) in descriptors.iter().enumerate() {
            if descriptors[..index]
                .iter()
                .any(|earlier| earlier.id == descriptor.id)
            {
                return Err(Error::DuplicateWidget);
            }
        }
        Ok(Self { focus, descriptors })
    }

    /// Walk the existing focus order. A disabled but visible control is
    /// exposed with its label and state. Hidden and covered controls are omitted.
    pub fn controls(&self) -> impl Iterator<Item = Control<'a>> + '_ {
        self.focus.targets[..self.focus.count]
            .iter()
            .flatten()
            .copied()
            .filter(|&target| self.focus.visible_in_active_scope(target))
            .filter_map(|target| {
                let descriptor = *self.descriptors.iter().find(|item| item.id == target.id)?;
                Some(Control {
                    descriptor,
                    enabled: target.enabled,
                    focused: self.focus.current() == Some(target.id),
                })
            })
    }

    /// Check an action for this projection. A caller must verify the live
    /// widget's eligibility and capabilities before invoking its own action.
    pub fn allows(&self, id: WidgetId, action: Action) -> bool {
        let Some(control) = self
            .controls()
            .find(|item| item.descriptor.id == id && item.enabled)
        else {
            return false;
        };
        match (action, control.descriptor.role) {
            (Action::Focus, _) => true,
            (
                Action::Activate,
                Role::Button | Role::Toggle { .. } | Role::Tab { .. } | Role::ListItem { .. },
            ) => true,
            (Action::Decrease, Role::Slider { can_decrease, .. }) => can_decrease,
            (Action::Increase, Role::Slider { can_increase, .. }) => can_increase,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests;
