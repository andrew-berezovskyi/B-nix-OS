use alloc::vec::Vec;
use core::{cmp::Reverse, ops::Range};

use crate::Layout;

/// One visible UTF-8 scalar boundary and its line geometry in logical pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Caret {
    pub byte_offset: usize,
    pub x: u16,
    pub top: u32,
    pub height: u16,
}

/// One painted part of a source selection, in aligned logical pixels.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectionRect {
    pub source: Range<usize>,
    pub x: u16,
    pub top: u32,
    pub width: u16,
    pub height: u16,
}

pub struct CaretLayout {
    pub(super) layout: Layout,
    pub(super) rows: CaretRows,
    pub(super) line_height: u16,
}

impl CaretLayout {
    pub const fn layout(&self) -> &Layout {
        &self.layout
    }

    /// Resolve a visible scalar boundary. Hidden offsets (including omitted
    /// wrap spaces or a clipped suffix) have no position. A boundary shared
    /// by adjacent wrapped lines uses the later line.
    pub fn caret_at(&self, byte_offset: usize) -> Option<Caret> {
        self.rows
            .lines
            .iter()
            .enumerate()
            .rev()
            .find_map(|(row, range)| {
                self.rows.stops[range.clone()]
                    .iter()
                    .find(|stop| stop.byte == byte_offset)
                    .map(|&stop| self.caret(row, stop))
            })
    }

    /// Yield the visible, positive-width part of a half-open selection on
    /// each row, in visual order. Only whole visible scalars are included.
    /// Line breaks, suppressed spaces, and clipped suffixes have no
    /// rectangle. Reverse and empty ranges produce no rectangles.
    ///
    /// The iterator borrows the caret map and needs no additional storage.
    pub fn selection_rects(
        &self,
        source: Range<usize>,
    ) -> impl Iterator<Item = SelectionRect> + '_ {
        self.rows
            .lines
            .iter()
            .enumerate()
            .filter_map(move |(row, range)| {
                let stops = &self.rows.stops[range.clone()];
                let start = stops.partition_point(|stop| stop.byte < source.start);
                let end = stops.partition_point(|stop| stop.byte <= source.end);
                let selected = stops.get(start..end)?;
                let first = *selected.first()?;
                let last = *selected.last()?;
                let width = last.x - first.x;
                if width == 0 {
                    return None;
                }
                let caret = self.caret(row, first);
                Some(SelectionRect {
                    source: first.byte..last.byte,
                    x: caret.x,
                    top: caret.top,
                    width,
                    height: caret.height,
                })
            })
    }

    /// Resolve a click to the nearest caret on its visual line. Coordinates
    /// outside the content clamp to the first/last line and line edges.
    /// Interior ties choose the later boundary.
    pub fn hit_test(&self, x: i32, y: i32) -> Caret {
        let row =
            (y.max(0) as usize / usize::from(self.line_height)).min(self.rows.lines.len() - 1);
        let stops = &self.rows.stops[self.rows.lines[row].clone()];
        let first = stops[0];
        let last = stops[stops.len() - 1];
        let stop = if x < i32::from(first.x) {
            first
        } else if x >= i32::from(last.x) {
            last
        } else {
            *stops
                .iter()
                .enumerate()
                .min_by_key(|(index, stop)| (x.abs_diff(i32::from(stop.x)), Reverse(*index)))
                .expect("each layout row has a caret")
                .1
        };
        self.caret(row, stop)
    }

    fn caret(&self, row: usize, stop: Stop) -> Caret {
        Caret {
            byte_offset: stop.byte,
            x: stop.x,
            top: row as u32 * u32::from(self.line_height),
            height: self.line_height,
        }
    }
}

#[derive(Clone, Copy)]
struct Stop {
    byte: usize,
    x: u16,
}

#[derive(Default)]
pub(super) struct CaretRows {
    stops: Vec<Stop>,
    lines: Vec<Range<usize>>,
}

impl CaretRows {
    pub(super) fn len(&self) -> usize {
        self.stops.len()
    }

    pub(super) fn push(&mut self, byte: usize, x: u16) {
        self.stops.push(Stop { byte, x });
    }

    pub(super) fn finish(&mut self, first: usize, end: usize, width: u16, offset: u16) {
        self.push(end, width);
        let mut previous = offset;
        for stop in &mut self.stops[first..] {
            // Negative kerning may change glyph origins. Caret order is
            // monotonic and remains confined to the aligned text advance.
            stop.x = (stop.x.min(width) + offset).max(previous);
            previous = stop.x;
        }
        self.lines.push(first..self.stops.len());
    }
}
