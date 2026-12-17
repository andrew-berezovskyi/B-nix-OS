//! History of complete rows displaced from the live Terminal viewport.

use crate::{
    Event,
    viewport::{Cell, EmptyViewport, Rendition, Viewport},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Browse {
    Earlier,
    Later,
    Live,
}

struct Rows<const CAPACITY: usize, const COLS: usize> {
    data: [[Cell; COLS]; CAPACITY],
    next: usize,
    len: usize,
}

impl<const CAPACITY: usize, const COLS: usize> Rows<CAPACITY, COLS> {
    fn record(&mut self, row: &[Cell; COLS]) {
        if CAPACITY != 0 {
            self.data[self.next] = *row;
            self.next = (self.next + 1) % CAPACITY;
            self.len = (self.len + 1).min(CAPACITY);
        }
    }

    fn at_age(&self, age: usize) -> Option<&[Cell; COLS]> {
        if age >= self.len {
            return None;
        }
        let distance = age + 1;
        let index = if distance <= self.next {
            self.next - distance
        } else {
            CAPACITY - (distance - self.next)
        };
        Some(&self.data[index])
    }
}

/// A bounded browsing window over retained rows and the live viewport.
/// Escape/control decoding and editing still target the live viewport.
pub struct Scrollback<const ROWS: usize, const COLS: usize, const CAPACITY: usize> {
    live: Viewport<ROWS, COLS>,
    history: Rows<CAPACITY, COLS>,
    offset: usize,
}

impl<const ROWS: usize, const COLS: usize, const CAPACITY: usize> Scrollback<ROWS, COLS, CAPACITY> {
    pub fn new() -> Result<Self, EmptyViewport> {
        let blank = Cell {
            scalar: None,
            rendition: Rendition::default(),
        };
        Ok(Self {
            live: Viewport::new()?,
            history: Rows {
                data: [[blank; COLS]; CAPACITY],
                next: 0,
                len: 0,
            },
            offset: 0,
        })
    }

    pub const fn retained_rows(&self) -> usize {
        self.history.len
    }

    /// Number of rows the displayed window is behind the live view.
    pub const fn offset(&self) -> usize {
        self.offset
    }

    pub const fn is_live(&self) -> bool {
        self.offset == 0
    }

    /// Move by one screen, or return to live output. Returns whether the
    /// displayed range changed.
    pub fn browse(&mut self, command: Browse) -> bool {
        let next = match command {
            Browse::Earlier => self.offset.saturating_add(ROWS).min(self.history.len),
            Browse::Later => self.offset.saturating_sub(ROWS),
            Browse::Live => 0,
        };
        core::mem::replace(&mut self.offset, next) != next
    }

    pub fn row(&self, index: usize) -> Option<&[Cell; COLS]> {
        if index >= ROWS {
            return None;
        }
        match index.checked_sub(self.offset) {
            Some(live_index) => self.live.row(live_index),
            None => self.history.at_age(self.offset - 1 - index),
        }
    }

    /// Apply output to the live rows. When browsing, preserve the older
    /// view as new rows arrive until its first row is evicted.
    pub fn apply(&mut self, event: Event) {
        let history = &mut self.history;
        let offset = &mut self.offset;
        self.live.apply_with_eviction(event, |row| {
            history.record(row);
            if *offset != 0 {
                *offset = offset.saturating_add(1).min(history.len);
            }
        });
    }
}

#[cfg(test)]
mod tests;
