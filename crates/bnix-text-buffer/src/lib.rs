#![no_std]
#![forbid(unsafe_code)]

//! Bounded UTF-8 editing state for a native text buffer.
//!
//! Positions are byte offsets on Unicode scalar boundaries. Interactive
//! operations can opt into extended grapheme boundaries in logical order.

use core::ops::Range;

pub mod document;
pub mod edit_history;
pub mod find_panel;
mod grapheme;
pub mod search;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidUtf8,
    InvalidRange,
    NonScalarBoundary,
    Capacity,
}

/// The anchor is where selection began and the cursor is its moving edge.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Selection {
    pub anchor: usize,
    pub cursor: usize,
}

impl Selection {
    pub fn range(self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Earlier,
    Later,
}

#[derive(Clone)]
pub struct TextBuffer<const CAPACITY: usize> {
    bytes: [u8; CAPACITY],
    length: usize,
    selection: Selection,
}

impl<const CAPACITY: usize> Default for TextBuffer<CAPACITY> {
    fn default() -> Self {
        Self {
            bytes: [0; CAPACITY],
            length: 0,
            selection: Selection::default(),
        }
    }
}

impl<const CAPACITY: usize> TextBuffer<CAPACITY> {
    /// Load text with the cursor at the start.
    pub fn from_utf8(bytes: &[u8]) -> Result<Self, Error> {
        if bytes.len() > CAPACITY {
            return Err(Error::Capacity);
        }
        core::str::from_utf8(bytes).map_err(|_| Error::InvalidUtf8)?;
        let mut buffer = Self::default();
        buffer.bytes[..bytes.len()].copy_from_slice(bytes);
        buffer.length = bytes.len();
        Ok(buffer)
    }

    pub fn text(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.length]).expect("validated text buffer")
    }

    pub const fn selection(&self) -> Selection {
        self.selection
    }

    /// Keep both offsets on valid scalar boundaries. Failure preserves state.
    pub fn set_selection(&mut self, selection: Selection) -> Result<(), Error> {
        self.validate_range(&selection.range())?;
        self.selection = selection;
        Ok(())
    }

    /// Move in logical storage order. Without extension, a nonempty selection
    /// collapses to the edge in the requested direction before further motion.
    pub fn move_cursor(&mut self, direction: Direction, extend: bool) {
        let Selection { anchor, cursor } = self.selection;
        let next = match direction {
            Direction::Earlier if !extend && anchor != cursor => anchor.min(cursor),
            Direction::Later if !extend && anchor != cursor => anchor.max(cursor),
            _ => self.scalar_neighbor(direction),
        };
        self.select_to(next, extend);
    }

    /// Move to the start of the nearest word in the requested direction.
    /// Letters, numbers and underscores form a word. Separators and emoji
    /// outside those categories are skipped in logical scalar order.
    pub fn move_word(&mut self, direction: Direction, extend: bool) {
        let Selection { anchor, cursor } = self.selection;
        let next = match direction {
            Direction::Earlier if !extend && anchor != cursor => anchor.min(cursor),
            Direction::Later if !extend && anchor != cursor => anchor.max(cursor),
            Direction::Earlier => self.text()[..cursor]
                .char_indices()
                .rev()
                .skip_while(|&(_, scalar)| !word_scalar(scalar))
                .take_while(|&(_, scalar)| word_scalar(scalar))
                .last()
                .map_or(0, |(byte, _)| byte),
            Direction::Later => self.text()[cursor..]
                .char_indices()
                .skip_while(|&(_, scalar)| word_scalar(scalar))
                .find(|&(_, scalar)| word_scalar(scalar))
                .map_or(self.length, |(byte, _)| cursor + byte),
        };
        self.select_to(next, extend);
    }

    /// Move to the start (Earlier) or end (Later) of the cursor's logical
    /// line. A line is separated by LF, and CR immediately before LF belongs
    /// to the separator. This operation leaves the buffer bytes untouched.
    pub fn move_to_line_edge(&mut self, direction: Direction, extend: bool) {
        let cursor = self.selection.cursor;
        let bytes = self.text().as_bytes();
        let next = match direction {
            Direction::Earlier => bytes[..cursor]
                .iter()
                .rposition(|&byte| byte == b'\n')
                .map_or(0, |offset| offset + 1),
            Direction::Later => match bytes[cursor..].iter().position(|&byte| byte == b'\n') {
                None => self.length,
                Some(offset) => {
                    let lf = cursor + offset;
                    if lf != 0 && bytes[lf - 1] == b'\r' {
                        lf - 1
                    } else {
                        lf
                    }
                }
            },
        };
        self.select_to(next, extend);
    }

    /// Delete the selection, or a single adjacent scalar when collapsed.
    /// Returns false at the requested boundary when nothing can be deleted.
    pub fn delete(&mut self, direction: Direction) -> bool {
        let mut range = self.selection.range();
        if range.is_empty() {
            let neighbor = self.scalar_neighbor(direction);
            match direction {
                Direction::Earlier => range.start = neighbor,
                Direction::Later => range.end = neighbor,
            }
            if range.is_empty() {
                return false;
            }
        }
        self.replace(range, "").expect("validated scalar deletion");
        true
    }

    fn select_to(&mut self, cursor: usize, extend: bool) {
        self.selection = Selection {
            anchor: if extend {
                self.selection.anchor
            } else {
                cursor
            },
            cursor,
        };
    }

    fn scalar_neighbor(&self, direction: Direction) -> usize {
        let cursor = self.selection.cursor;
        let text = self.text();
        match direction {
            Direction::Earlier => text[..cursor]
                .char_indices()
                .next_back()
                .map_or(cursor, |(offset, _)| offset),
            Direction::Later => text[cursor..]
                .chars()
                .next()
                .map_or(cursor, |scalar| cursor + scalar.len_utf8()),
        }
    }

    /// Replace a byte range containing whole scalars. The cursor moves to the
    /// end of the inserted text. Errors leave both text and selection intact.
    pub fn replace(&mut self, range: Range<usize>, replacement: &str) -> Result<(), Error> {
        self.validate_range(&range)?;
        let remaining = self.length - (range.end - range.start);
        let length = remaining
            .checked_add(replacement.len())
            .filter(|&length| length <= CAPACITY)
            .ok_or(Error::Capacity)?;
        let cursor = range.start + replacement.len();
        self.bytes.copy_within(range.end..self.length, cursor);
        self.bytes[range.start..cursor].copy_from_slice(replacement.as_bytes());
        if length < self.length {
            self.bytes[length..self.length].fill(0);
        }
        self.length = length;
        self.selection = Selection {
            anchor: cursor,
            cursor,
        };
        Ok(())
    }

    /// Validate clipboard bytes before replacing the current selection.
    pub fn paste(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let removed = self.selection.range();
        self.paste_range(removed, bytes)
    }

    fn paste_range(&mut self, removed: Range<usize>, bytes: &[u8]) -> Result<(), Error> {
        let remaining = self.length - (removed.end - removed.start);
        if bytes.len() > CAPACITY - remaining {
            return Err(Error::Capacity);
        }
        let replacement = core::str::from_utf8(bytes).map_err(|_| Error::InvalidUtf8)?;
        self.replace(removed, replacement)
    }

    fn validate_range(&self, range: &Range<usize>) -> Result<(), Error> {
        if range.start > range.end || range.end > self.length {
            return Err(Error::InvalidRange);
        }
        let text = self.text();
        if !text.is_char_boundary(range.start) || !text.is_char_boundary(range.end) {
            return Err(Error::NonScalarBoundary);
        }
        Ok(())
    }
}

fn word_scalar(scalar: char) -> bool {
    scalar.is_alphanumeric() || scalar == '_'
}

#[cfg(test)]
mod tests;
