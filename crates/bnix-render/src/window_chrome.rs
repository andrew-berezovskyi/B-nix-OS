//! Logical titlebar controls and workspace-constrained window placement.

use crate::{Coverage, Rect, scale::Point, window_stack::ResizeLimits};

pub mod cursor;

pub const CONTROL_WIDTH: u32 = 32;
pub const TITLEBAR_HEIGHT: u32 = 36;
const CONTROL_COUNT: u32 = 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Control {
    Close,
    Minimize,
    Maximize,
    Restore,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Button {
    pub control: Control,
    pub bounds: Coverage,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    NarrowTitlebar,
    EmptyFloatingBounds,
    WorkArea,
    MinimumSize,
    MaximumSize,
}

pub struct Titlebar {
    buttons: [Button; CONTROL_COUNT as usize],
}

impl Titlebar {
    /// All controls occupy whole hit targets or the titlebar is rejected.
    /// Coordinates are logical and relative to the top-left of the window.
    pub fn new(width: u32, height: u32, side: Side, maximized: bool) -> Result<Self, Error> {
        let controls_width = CONTROL_COUNT * CONTROL_WIDTH;
        if width < controls_width || height < CONTROL_WIDTH {
            return Err(Error::NarrowTitlebar);
        }

        let middle = if maximized {
            Control::Restore
        } else {
            Control::Maximize
        };
        let (first, controls) = match side {
            Side::Left => (0, [Control::Close, middle, Control::Minimize]),
            Side::Right => (
                width - controls_width,
                [Control::Minimize, middle, Control::Close],
            ),
        };
        let buttons = core::array::from_fn(|index| Button {
            control: controls[index],
            bounds: Coverage {
                x: first + index as u32 * CONTROL_WIDTH,
                y: 0,
                width: CONTROL_WIDTH,
                height: height.min(TITLEBAR_HEIGHT),
            },
        });
        Ok(Self { buttons })
    }

    /// Buttons from left to right, with no overlap between adjacent hits.
    pub const fn buttons(&self) -> &[Button; CONTROL_COUNT as usize] {
        &self.buttons
    }

    pub fn hit_test(&self, point: Point) -> Option<Control> {
        self.buttons
            .iter()
            .find(|button| {
                let bounds = button.bounds;
                point.x >= bounds.x && point.x < bounds.x + bounds.width && point.y < bounds.height
            })
            .map(|button| button.control)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Floating,
    Maximized,
    SnapLeft,
    SnapRight,
}

/// Copyable placement policy. The session adopts a proposal only after
/// its existing negotiated resize succeeds with the matching bitmap.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Placement {
    floating: Rect,
    current: Rect,
    mode: Mode,
}

impl Placement {
    pub fn new(floating: Rect) -> Result<Self, Error> {
        if floating.width == 0 || floating.height == 0 {
            return Err(Error::EmptyFloatingBounds);
        }
        Ok(Self {
            floating,
            current: floating,
            mode: Mode::Floating,
        })
    }

    pub const fn bounds(self) -> Rect {
        self.current
    }

    pub const fn mode(self) -> Mode {
        self.mode
    }

    /// Maximize within the shell workspace or split it into nonoverlapping
    /// halves (the right half receives any extra pixel). The initial floating
    /// rectangle is retained so restore can fit it to a changed workspace.
    pub fn propose(
        self,
        mode: Mode,
        work_area: Coverage,
        minimum: (u32, u32),
    ) -> Result<Self, Error> {
        self.propose_bounded(mode, work_area, minimum, (u32::MAX, u32::MAX))
    }

    /// Apply the same inclusive dimension limits used for a managed resize.
    /// For output reflow, pass the current mode. Snap and maximized bounds
    /// must fill their assigned area. Floating bounds may shrink to fit while
    /// retaining the original rectangle for a later restore.
    pub fn propose_with_limits(
        self,
        mode: Mode,
        work_area: Coverage,
        limits: ResizeLimits,
    ) -> Result<Self, Error> {
        let (minimum, maximum) = limits.dimension_bounds();
        self.propose_bounded(mode, work_area, minimum, maximum)
    }

    fn propose_bounded(
        self,
        mode: Mode,
        work_area: Coverage,
        minimum: (u32, u32),
        maximum: (u32, u32),
    ) -> Result<Self, Error> {
        let area = checked_work_area(work_area)?;
        if minimum.0 == 0 || minimum.1 == 0 {
            return Err(Error::MinimumSize);
        }
        let current = match mode {
            Mode::Maximized => area,
            Mode::SnapLeft => Rect {
                width: area.width / 2,
                ..area
            },
            Mode::SnapRight => {
                let left_width = area.width / 2;
                Rect {
                    x: area.x + left_width as i32,
                    width: area.width - left_width,
                    ..area
                }
            }
            Mode::Floating => {
                let width = self.floating.width.min(area.width).min(maximum.0);
                let height = self.floating.height.min(area.height).min(maximum.1);
                let rightmost = area.x + (area.width - width) as i32;
                let bottommost = area.y + (area.height - height) as i32;
                Rect {
                    x: self.floating.x.clamp(area.x, rightmost),
                    y: self.floating.y.clamp(area.y, bottommost),
                    width,
                    height,
                }
            }
        };
        if current.width < minimum.0 || current.height < minimum.1 {
            return Err(Error::MinimumSize);
        }
        if current.width > maximum.0 || current.height > maximum.1 {
            return Err(Error::MaximumSize);
        }
        Ok(Self {
            current,
            mode,
            ..self
        })
    }
}

fn checked_work_area(bounds: Coverage) -> Result<Rect, Error> {
    if bounds.width == 0
        || bounds.height == 0
        || bounds
            .x
            .checked_add(bounds.width)
            .is_none_or(|end| end > i32::MAX as u32)
        || bounds
            .y
            .checked_add(bounds.height)
            .is_none_or(|end| end > i32::MAX as u32)
    {
        return Err(Error::WorkArea);
    }
    Ok(Rect {
        x: bounds.x as i32,
        y: bounds.y as i32,
        width: bounds.width,
        height: bounds.height,
    })
}

#[cfg(test)]
mod tests;
