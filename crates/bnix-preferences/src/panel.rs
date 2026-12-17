//! Keyboard state for the portable Settings panel.

use crate::edit::{ApplyOutcome, EditSession};
use crate::{Locale, Preferences, RECORD_BYTES, Scale, Theme, WindowControls};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(usize)]
pub enum Row {
    Theme,
    Locale,
    Scale,
    ReducedMotion,
    WindowControls,
    Apply,
    Discard,
}

pub const ROWS: [Row; 7] = [
    Row::Theme,
    Row::Locale,
    Row::Scale,
    Row::ReducedMotion,
    Row::WindowControls,
    Row::Apply,
    Row::Discard,
];

const THEMES: [Theme; 3] = [Theme::Light, Theme::Dark, Theme::HighContrast];
const SCALES: [u16; 5] = [100, 125, 150, 175, 200];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Input {
    Next,
    Previous,
    Decrease,
    Increase,
    Activate,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Effect {
    None,
    FocusChanged,
    DraftChanged,
    Applied,
    Discarded,
}

pub struct Panel {
    session: EditSession,
    focus: usize,
}

impl Panel {
    pub const fn new(applied: Preferences) -> Self {
        Self {
            session: EditSession::new(applied),
            focus: 0,
        }
    }

    pub const fn focused(&self) -> Row {
        ROWS[self.focus]
    }

    pub const fn applied(&self) -> Preferences {
        self.session.applied()
    }

    pub const fn draft(&self) -> Preferences {
        self.session.draft()
    }

    pub fn is_modified(&self) -> bool {
        self.session.is_modified()
    }

    pub fn focus(&mut self, row: Row) {
        self.focus = row as usize;
    }

    pub fn observe_applied(&mut self, preferences: Preferences) {
        self.session.observe_applied(preferences);
    }

    /// Stage the choice from the window appearance controls. Persistence
    /// follows the same explicit Apply flow as the other settings.
    pub fn set_window_controls(&mut self, side: WindowControls) {
        let mut draft = self.session.draft();
        draft.window_controls = side;
        self.session.set_draft(draft);
    }

    /// Apply invokes the authorized caller only on explicit activation with
    /// an edited draft. A failure leaves the draft and focus available for
    /// retry. Focus and draft actions never submit preference bytes.
    pub fn handle<E>(
        &mut self,
        input: Input,
        submit: impl FnOnce(&[u8; RECORD_BYTES]) -> Result<(), E>,
    ) -> Result<Effect, E> {
        let result = match input {
            Input::Next | Input::Previous => {
                self.focus = cycle(self.focus, ROWS.len(), input == Input::Next);
                Effect::FocusChanged
            }
            Input::Activate => match self.focused() {
                Row::Apply => match self.session.apply(submit)? {
                    ApplyOutcome::Unchanged => Effect::None,
                    ApplyOutcome::Applied => Effect::Applied,
                },
                Row::Discard if self.session.is_modified() => {
                    self.session.discard_draft();
                    Effect::Discarded
                }
                Row::Discard => Effect::None,
                _ => self.adjust(true),
            },
            Input::Increase | Input::Decrease => self.adjust(input == Input::Increase),
        };
        Ok(result)
    }

    fn adjust(&mut self, increase: bool) -> Effect {
        let mut draft = self.session.draft();
        match self.focused() {
            Row::Theme => {
                // The preference wire codes follow the explicit theme order.
                draft.theme = THEMES[cycle(draft.theme as usize, THEMES.len(), increase)];
            }
            Row::Locale => {
                draft.locale = match draft.locale {
                    Locale::English => Locale::Ukrainian,
                    Locale::Ukrainian => Locale::English,
                };
            }
            Row::Scale => {
                let Some(next) = scale_step(draft.scale, increase) else {
                    return Effect::None;
                };
                draft.scale = next;
            }
            Row::ReducedMotion => draft.reduced_motion = !draft.reduced_motion,
            Row::WindowControls => {
                draft.window_controls = match draft.window_controls {
                    WindowControls::Right => WindowControls::Left,
                    WindowControls::Left => WindowControls::Right,
                };
            }
            Row::Apply | Row::Discard => return Effect::None,
        }
        self.session.set_draft(draft);
        Effect::DraftChanged
    }
}

fn cycle(current: usize, count: usize, forward: bool) -> usize {
    if forward {
        (current + 1) % count
    } else if current == 0 {
        count - 1
    } else {
        current - 1
    }
}

fn scale_step(current: Scale, increase: bool) -> Option<Scale> {
    let (numerator, denominator) = current.ratio();
    let current = u32::from(numerator) * 100;
    let compare = |percent| u32::from(percent) * u32::from(denominator);
    let next = if increase {
        SCALES
            .into_iter()
            .find(|&percent| compare(percent) > current)
    } else {
        SCALES
            .into_iter()
            .rev()
            .find(|&percent| compare(percent) < current)
    }?;
    Scale::new(next, 100).ok()
}

#[cfg(test)]
mod tests;
