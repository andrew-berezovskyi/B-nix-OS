//! Silver Birch progress and slider recipes backed by checked values.

use core::num::NonZeroU32;

use bnix_render::{Rect, SurfaceMut};

use super::{Interaction, inset, pressed, rgb};
use crate::{Theme, tokens};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidValue;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Completion {
    completed: u32,
    total: NonZeroU32,
}

impl Completion {
    pub fn new(completed: u32, total: NonZeroU32) -> Result<Self, InvalidValue> {
        if completed > total.get() {
            return Err(InvalidValue);
        }
        Ok(Self { completed, total })
    }

    pub const fn counts(self) -> (u32, NonZeroU32) {
        (self.completed, self.total)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Progress {
    Determinate(Completion),
    /// A caller-controlled animation phase from 0 to 255. It does not
    /// represent measured completion. Reduced-motion callers hold a phase.
    Indeterminate {
        phase: u8,
    },
}

impl Progress {
    pub fn paint(self, target: &mut SurfaceMut<'_>, bounds: Rect, damage: Rect, theme: Theme) {
        let Some(track) = centered(bounds, tokens::space::SMALL) else {
            return;
        };
        target.fill_rounded(track, track.height / 2, rgb(theme.border), damage);
        let (offset, width) = match self {
            Self::Determinate(value) => {
                let (completed, total) = value.counts();
                (0, portion(track.width, completed, total.get()))
            }
            Self::Indeterminate { phase } => {
                let width = (track.width / 3).max(1);
                let offset = portion(track.width - width, u32::from(phase), u32::from(u8::MAX));
                (offset, width)
            }
        };
        if let Some(fill) = translate_x(Rect { width, ..track }, offset) {
            target.fill_rounded(fill, fill.height / 2, rgb(theme.accent.background), damage);
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Key {
    Lower,
    Raise,
    Minimum,
    Maximum,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Slider {
    minimum: i32,
    maximum: i32,
    value: i32,
    step: NonZeroU32,
}

impl Slider {
    /// The inclusive endpoints differ. A custom value need not be a step
    /// multiple; directional keys apply the step and clamp to the endpoints.
    pub fn new(
        minimum: i32,
        maximum: i32,
        value: i32,
        step: NonZeroU32,
    ) -> Result<Self, InvalidValue> {
        if minimum >= maximum || !(minimum..=maximum).contains(&value) {
            return Err(InvalidValue);
        }
        Ok(Self {
            minimum,
            maximum,
            value,
            step,
        })
    }

    pub const fn value(self) -> i32 {
        self.value
    }

    /// Change a value in response to a keyboard command. Returns whether
    /// the validated value changed. Disabled controls ignore input.
    pub fn adjust(&mut self, key: Key, interaction: Interaction) -> bool {
        if interaction == Interaction::Disabled {
            return false;
        }
        let step = i64::from(self.step.get());
        let value = i64::from(self.value);
        let minimum = i64::from(self.minimum);
        let maximum = i64::from(self.maximum);
        let next = match key {
            Key::Lower => (value - step).max(minimum),
            Key::Raise => (value + step).min(maximum),
            Key::Minimum => minimum,
            Key::Maximum => maximum,
        } as i32;
        core::mem::replace(&mut self.value, next) != next
    }

    pub fn paint(
        self,
        target: &mut SurfaceMut<'_>,
        bounds: Rect,
        damage: Rect,
        theme: Theme,
        interaction: Interaction,
        focused: bool,
    ) {
        let thumb_size = bounds.width.min(bounds.height).min(tokens::space::LARGE);
        if thumb_size == 0 {
            return;
        }
        let offset = self.offset(bounds.width - thumb_size);
        let Some(thumb) = centered(
            Rect {
                width: thumb_size,
                ..bounds
            },
            thumb_size,
        )
        .and_then(|thumb| translate_x(thumb, offset)) else {
            return;
        };
        let Some(track) = centered(bounds, tokens::space::X_SMALL) else {
            return;
        };
        let disabled = interaction == Interaction::Disabled;
        let active = match interaction {
            Interaction::Disabled => theme.disabled_text,
            Interaction::Hovered => theme.selection.background,
            Interaction::Pressed => pressed(theme.accent, theme).background,
            Interaction::Rest => theme.accent.background,
        };
        target.fill_rounded(track, track.height / 2, rgb(theme.border), damage);
        let fill = Rect {
            width: offset + thumb_size / 2,
            ..track
        };
        target.fill_rounded(fill, fill.height / 2, rgb(active), damage);

        let face = if focused && !disabled {
            target.fill_rounded(thumb, thumb_size / 2, rgb(theme.focus.on_surface), damage);
            inset(thumb, tokens::FOCUS_WIDTH)
        } else {
            Some(thumb)
        };
        if let Some(face) = face {
            target.fill_rounded(face, face.height / 2, rgb(active), damage);
        }
    }

    fn offset(self, width: u32) -> u32 {
        let minimum = i64::from(self.minimum);
        let range = (i64::from(self.maximum) - minimum) as u32;
        let position = (i64::from(self.value) - minimum) as u32;
        portion(width, position, range)
    }
}

fn portion(width: u32, numerator: u32, denominator: u32) -> u32 {
    // Every denominator is nonzero and each numerator is bounded by it.
    (u64::from(width) * u64::from(numerator) / u64::from(denominator)) as u32
}

fn centered(rect: Rect, desired_height: u32) -> Option<Rect> {
    let height = rect.height.min(desired_height);
    if rect.width == 0 || height == 0 {
        return None;
    }
    let y = i32::try_from(i64::from(rect.y) + i64::from((rect.height - height) / 2)).ok()?;
    Some(Rect { y, height, ..rect })
}

fn translate_x(rect: Rect, distance: u32) -> Option<Rect> {
    let x = i32::try_from(i64::from(rect.x) + i64::from(distance)).ok()?;
    Some(Rect { x, ..rect })
}

#[cfg(test)]
mod tests;
