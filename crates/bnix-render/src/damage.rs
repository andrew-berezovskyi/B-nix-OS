//! Bounded destination damage for incremental software composition.

use crate::{Coverage, Layout, Rect};

pub const CAPACITY: usize = 16;

/// Damage in physical-pixel coordinates for one output. When another distinct
/// rectangle would overflow the fixed budget, the whole output becomes dirty.
pub struct Damage {
    bounds: Coverage,
    rectangles: [Coverage; CAPACITY],
    count: usize,
    full: bool,
}

impl Damage {
    pub fn new(output: Layout) -> Self {
        let bounds = Coverage {
            x: 0,
            y: 0,
            width: output.width,
            height: output.height,
        };
        Self {
            bounds,
            rectangles: [bounds; CAPACITY],
            count: 0,
            full: false,
        }
    }

    /// Mark the visible portion of a rectangle. Empty or fully off-screen
    /// rectangles leave the tracker unchanged.
    pub fn mark(&mut self, rectangle: Rect) {
        self.mark_at(
            i64::from(rectangle.x),
            i64::from(rectangle.y),
            rectangle.width,
            rectangle.height,
        );
    }

    // Window-local damage can start beyond the signed Rect coordinate range
    // after translation. Keep that arithmetic wide until output clipping.
    pub(crate) fn mark_at(&mut self, x: i64, y: i64, width: u32, height: u32) {
        if self.full {
            return;
        }
        let left = x.max(0);
        let top = y.max(0);
        let right = x
            .saturating_add(i64::from(width))
            .min(i64::from(self.bounds.width));
        let bottom = y
            .saturating_add(i64::from(height))
            .min(i64::from(self.bounds.height));
        if left >= right || top >= bottom {
            return;
        }
        let clipped = Coverage {
            x: left as u32,
            y: top as u32,
            width: (right - left) as u32,
            height: (bottom - top) as u32,
        };
        if clipped == self.bounds {
            self.full = true;
            return;
        }
        if self.rectangles().contains(&clipped) {
            return;
        }
        if self.count == CAPACITY {
            self.full = true;
            return;
        }
        self.rectangles[self.count] = clipped;
        self.count += 1;
    }

    /// Include both old and new visibility when moving or resizing a window.
    pub fn mark_transition(&mut self, old: Rect, new: Rect) {
        self.mark(old);
        self.mark(new);
    }

    /// Rectangles may overlap. Rebuild each region from the scene before
    /// compositing its layers so an overlap does not blend twice.
    pub fn rectangles(&self) -> &[Coverage] {
        if self.full {
            core::slice::from_ref(&self.bounds)
        } else {
            &self.rectangles[..self.count]
        }
    }

    pub fn clear(&mut self) {
        self.count = 0;
        self.full = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PixelFormat;

    fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    fn coverage(x: u32, y: u32, width: u32, height: u32) -> Coverage {
        Coverage {
            x,
            y,
            width,
            height,
        }
    }

    fn output(width: u32, height: u32) -> Layout {
        Layout::new(width, height, width as usize * 4, PixelFormat::Rgba8888).unwrap()
    }

    #[test]
    fn clips_old_and_new_bounds_independently() {
        let mut damage = Damage::new(output(12, 10));
        damage.mark_transition(rect(-2, 1, 5, 3), rect(8, 5, 7, 8));
        assert_eq!(
            damage.rectangles(),
            &[coverage(0, 1, 3, 3), coverage(8, 5, 4, 5)]
        );
    }

    #[test]
    fn ignores_empty_and_offscreen_bounds_and_deduplicates() {
        let mut damage = Damage::new(output(12, 10));
        for invalid in [
            rect(0, 0, 0, 2),
            rect(12, 0, 1, 2),
            rect(0, 10, 2, 1),
            rect(i32::MAX, i32::MIN, u32::MAX, u32::MAX),
            rect(i32::MIN, 0, 1, 1),
        ] {
            damage.mark(invalid);
        }
        assert!(damage.rectangles().is_empty());
        damage.mark_transition(rect(-10, 1, 12, 3), rect(0, 1, 2, 3));
        assert_eq!(damage.rectangles(), &[coverage(0, 1, 2, 3)]);
    }

    #[test]
    fn falls_back_to_full_when_budget_is_exceeded_and_recovers_after_clear() {
        let mut damage = Damage::new(output(64, 10));
        for x in 0..CAPACITY as i32 {
            damage.mark(rect(x * 2, 3, 1, 1));
        }
        assert_eq!(damage.rectangles().len(), CAPACITY);
        damage.mark(rect(0, 3, 1, 1));
        assert_eq!(damage.rectangles().len(), CAPACITY);
        damage.mark(rect(0, 4, 1, 1));
        assert_eq!(damage.rectangles(), &[coverage(0, 0, 64, 10)]);
        damage.mark(rect(0, 5, 1, 1));
        assert_eq!(damage.rectangles(), &[coverage(0, 0, 64, 10)]);
        damage.clear();
        assert!(damage.rectangles().is_empty());
        damage.mark(rect(7, 8, 2, 2));
        assert_eq!(damage.rectangles(), &[coverage(7, 8, 2, 2)]);
    }

    #[test]
    fn output_wide_invalidation_replaces_pending_rectangles() {
        let mut damage = Damage::new(output(64, 10));
        damage.mark(rect(7, 8, 2, 2));
        damage.mark(rect(i32::MIN, i32::MIN, u32::MAX, u32::MAX));
        assert_eq!(damage.rectangles(), &[coverage(0, 0, 64, 10)]);
    }
}
