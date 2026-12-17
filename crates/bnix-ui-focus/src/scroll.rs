//! Bounded single-axis scrolling for Toolkit viewports.

use core::ops::Range;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    By(i64),
    PageBackward,
    PageForward,
    Home,
    End,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidRange;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScrollViewport {
    content: u32,
    viewport: u32,
    offset: u32,
    enabled: bool,
}

impl ScrollViewport {
    pub const fn new(content: u32, viewport: u32) -> Self {
        Self {
            content,
            viewport,
            offset: 0,
            enabled: true,
        }
    }

    pub const fn offset(self) -> u32 {
        self.offset
    }

    pub const fn max_offset(self) -> u32 {
        if self.viewport == 0 {
            0
        } else {
            self.content.saturating_sub(self.viewport)
        }
    }

    pub const fn is_scrollable(self) -> bool {
        self.enabled && self.max_offset() != 0
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    /// Return the visible half-open interval in content coordinates.
    pub fn visible(self) -> Range<u32> {
        self.offset..self.offset.saturating_add(self.viewport).min(self.content)
    }

    /// Replace both extents, clamping the old offset even when input is
    /// disabled. Returns true only when the offset changed.
    pub fn resize(&mut self, content: u32, viewport: u32) -> bool {
        self.content = content;
        self.viewport = viewport;
        self.set_offset(self.offset)
    }

    /// Keyboard and pointer commands share the same clamping. Returns
    /// whether the offset changed. Disabled or empty views ignore input.
    pub fn scroll(&mut self, command: Command) -> bool {
        if !self.is_scrollable() {
            return false;
        }
        let offset = i64::from(self.offset);
        let page = i64::from(self.viewport);
        let next = match command {
            Command::By(delta) => offset.saturating_add(delta),
            Command::PageBackward => offset - page,
            Command::PageForward => offset + page,
            Command::Home => 0,
            Command::End => i64::from(self.max_offset()),
        };
        self.set_offset(next.clamp(0, i64::from(self.max_offset())) as u32)
    }

    /// Make a valid, nonempty half-open content interval visible with the
    /// least movement. Intervals wider than the viewport align their leading
    /// edge as far as the scroll range permits. Invalid or disabled requests
    /// preserve the current offset.
    pub fn reveal(&mut self, range: Range<u32>) -> Result<bool, InvalidRange> {
        if range.is_empty() || range.end > self.content {
            return Err(InvalidRange);
        }
        if !self.is_scrollable() {
            return Ok(false);
        }
        let visible = self.visible();
        let next = if range.start < visible.start || range.end - range.start > self.viewport {
            range.start
        } else if range.end > visible.end {
            range.end - self.viewport
        } else {
            self.offset
        };
        Ok(self.set_offset(next))
    }

    fn set_offset(&mut self, requested: u32) -> bool {
        let next = requested.min(self.max_offset());
        core::mem::replace(&mut self.offset, next) != next
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_signed_extremes_and_keeps_the_visible_end_representable() {
        let mut view = ScrollViewport::new(u32::MAX, 5);
        assert!(view.scroll(Command::By(i64::MAX)));
        assert_eq!(view.offset(), u32::MAX - 5);
        assert_eq!(view.visible(), (u32::MAX - 5)..u32::MAX);
        assert!(!view.scroll(Command::By(i64::MAX)));
        assert!(view.scroll(Command::By(i64::MIN)));
        assert_eq!(view.visible(), 0..5);
        assert!(!view.scroll(Command::By(i64::MIN)));
    }

    #[test]
    fn page_home_end_and_resize_clamp_as_content_changes() {
        let mut view = ScrollViewport::new(96, 20);
        assert!(view.scroll(Command::PageForward));
        assert_eq!(view.visible(), 20..40);
        assert!(view.scroll(Command::End));
        assert_eq!(view.visible(), 76..96);
        assert!(view.scroll(Command::PageBackward));
        assert_eq!(view.visible(), 56..76);
        assert!(view.resize(64, 28));
        assert_eq!(view.visible(), 36..64);
        assert!(!view.resize(100, 28));
        assert_eq!(view.visible(), 36..64);
        assert!(view.scroll(Command::Home));
        assert!(!view.scroll(Command::Home));
    }

    #[test]
    fn reveals_both_edges_and_aligns_ranges_larger_than_view() {
        let mut view = ScrollViewport::new(120, 20);
        assert_eq!(view.reveal(16..20), Ok(false));
        assert_eq!(view.reveal(22..40), Ok(true));
        assert_eq!(view.visible(), 20..40);
        assert_eq!(view.reveal(18..19), Ok(true));
        assert_eq!(view.visible(), 18..38);
        assert_eq!(view.reveal(36..100), Ok(true));
        assert_eq!(view.visible(), 36..56);
        assert_eq!(view.reveal(36..100), Ok(false));
        assert_eq!(view.reveal(115..120), Ok(true));
        assert_eq!(view.visible(), 100..120);
        for invalid in [40..40, 70..121, Range { start: 80, end: 30 }] {
            assert_eq!(view.reveal(invalid), Err(InvalidRange));
        }
        assert_eq!(view.visible(), 100..120);
    }

    #[test]
    fn preserves_disabled_offset_but_still_clamps_after_resize() {
        let mut view = ScrollViewport::new(100, 20);
        view.scroll(Command::End);
        view.set_enabled(false);
        assert!(!view.is_scrollable());
        assert!(!view.scroll(Command::Home));
        assert_eq!(view.reveal(0..1), Ok(false));
        assert_eq!(view.visible(), 80..100);
        assert!(view.resize(50, 20));
        assert_eq!(view.visible(), 30..50);
        view.set_enabled(true);
        assert!(view.scroll(Command::Home));

        assert!(!view.resize(2, 20));
        assert!(!view.scroll(Command::End));
        assert_eq!(view.visible(), 0..2);
        assert!(!view.resize(8, 0));
        assert!(!view.scroll(Command::End));
        assert_eq!(view.reveal(1..2), Ok(false));
        assert_eq!(view.visible(), 0..0);
    }
}
