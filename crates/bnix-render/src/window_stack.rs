//! Bounded compositor window order and output-relative hit testing.

use crate::{Coverage, Layout, Rect};

pub const MAX_WINDOWS: usize = 32;

/// Local identity within one stack. Removed identities are never recycled.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WindowId(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StackError {
    Capacity,
    IdentityExhausted,
    EmptyBounds,
    Unknown,
    Hidden,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Window {
    pub id: WindowId,
    pub bounds: Rect,
    pub visible: bool,
}

pub struct WindowStack {
    output: (u32, u32),
    windows: [Window; MAX_WINDOWS],
    count: usize,
    next_id: u64,
    focused: Option<WindowId>,
}

impl WindowStack {
    pub fn new(output: Layout) -> Self {
        let empty = Window {
            id: WindowId(0),
            bounds: Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            },
            visible: false,
        };
        Self {
            output: (output.width, output.height),
            windows: [empty; MAX_WINDOWS],
            count: 0,
            next_id: 1,
            focused: None,
        }
    }

    /// Active windows in back-to-front order, including temporarily hidden ones.
    pub fn windows(&self) -> &[Window] {
        &self.windows[..self.count]
    }

    pub const fn focused(&self) -> Option<WindowId> {
        self.focused
    }

    pub fn insert(&mut self, bounds: Rect) -> Result<WindowId, StackError> {
        if self.count == MAX_WINDOWS {
            return Err(StackError::Capacity);
        }
        if bounds.width == 0 || bounds.height == 0 {
            return Err(StackError::EmptyBounds);
        }
        let id = WindowId(self.next_id);
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or(StackError::IdentityExhausted)?;
        self.windows[self.count] = Window {
            id,
            bounds,
            visible: true,
        };
        self.count += 1;
        if self.focused.is_none() {
            self.focused = Some(id);
        }
        Ok(id)
    }

    /// Raise a visible window and select it for keyboard focus.
    pub fn focus(&mut self, id: WindowId) -> Result<(), StackError> {
        let index = self.index(id)?;
        if !self.windows[index].visible {
            return Err(StackError::Hidden);
        }
        self.windows[index..self.count].rotate_left(1);
        self.focused = Some(id);
        Ok(())
    }

    pub fn move_to(&mut self, id: WindowId, x: i32, y: i32) -> Result<(), StackError> {
        let index = self.index(id)?;
        let bounds = &mut self.windows[index].bounds;
        bounds.x = x;
        bounds.y = y;
        Ok(())
    }

    pub fn set_visible(&mut self, id: WindowId, visible: bool) -> Result<(), StackError> {
        let index = self.index(id)?;
        self.windows[index].visible = visible;
        if self.focused == Some(id) && !visible {
            self.focused = None;
        }
        self.restore_focus();
        Ok(())
    }

    pub fn close(&mut self, id: WindowId) -> Result<(), StackError> {
        let index = self.index(id)?;
        self.windows.copy_within(index + 1..self.count, index);
        self.count -= 1;
        if self.focused == Some(id) {
            self.focused = None;
            self.restore_focus();
        }
        Ok(())
    }

    pub fn clipped_bounds(&self, id: WindowId) -> Result<Option<Coverage>, StackError> {
        let window = self.windows[self.index(id)?];
        Ok(self.clip(window))
    }

    /// Return the frontmost visible rectangular hit in output coordinates.
    /// Right and bottom edges are exclusive.
    pub fn hit_test(&self, x: u32, y: u32) -> Option<WindowId> {
        if x >= self.output.0 || y >= self.output.1 {
            return None;
        }
        self.windows().iter().rev().find_map(|window| {
            let bounds = self.clip(*window)?;
            (x >= bounds.x
                && x < bounds.x + bounds.width
                && y >= bounds.y
                && y < bounds.y + bounds.height)
                .then_some(window.id)
        })
    }

    fn index(&self, id: WindowId) -> Result<usize, StackError> {
        self.windows()
            .iter()
            .position(|window| window.id == id)
            .ok_or(StackError::Unknown)
    }

    fn restore_focus(&mut self) {
        if self.focused.is_none() {
            self.focused = self
                .windows()
                .iter()
                .rev()
                .find(|window| window.visible)
                .map(|window| window.id);
        }
    }

    fn clip(&self, window: Window) -> Option<Coverage> {
        if !window.visible {
            return None;
        }
        let bounds = window.bounds;
        let left = i64::from(bounds.x).max(0);
        let top = i64::from(bounds.y).max(0);
        let right = (i64::from(bounds.x) + i64::from(bounds.width)).min(i64::from(self.output.0));
        let bottom = (i64::from(bounds.y) + i64::from(bounds.height)).min(i64::from(self.output.1));
        if left >= right || top >= bottom {
            return None;
        }
        Some(Coverage {
            x: left as u32,
            y: top as u32,
            width: (right - left) as u32,
            height: (bottom - top) as u32,
        })
    }
}

#[cfg(test)]
mod tests;
