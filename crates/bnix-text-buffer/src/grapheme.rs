use unicode_segmentation::GraphemeCursor;

use crate::{Direction, Error, Selection, TextBuffer};

impl<const CAPACITY: usize> TextBuffer<CAPACITY> {
    /// Snap a caret to the preceding boundary and expand a selection to
    /// enclose every extended grapheme it touches, preserving orientation.
    pub fn set_grapheme_selection(&mut self, selection: Selection) -> Result<(), Error> {
        self.validate_range(&selection.range())?;
        let expanded = self.enclose_graphemes(selection);
        self.selection = expanded;
        Ok(())
    }

    /// Move one extended grapheme in logical order. A nonempty selection
    /// collapses to its full grapheme edge when extension is disabled.
    pub fn move_grapheme(&mut self, direction: Direction, extend: bool) {
        let selection = self.selection;
        let next = if !extend && selection.anchor != selection.cursor {
            let expanded = self.enclose_graphemes(selection).range();
            match direction {
                Direction::Earlier => expanded.start,
                Direction::Later => expanded.end,
            }
        } else {
            adjacent(self.text(), selection.cursor, direction)
        };
        self.select_to(next, extend);
        if extend {
            self.selection = self.enclose_graphemes(self.selection);
        }
    }

    /// Remove whole extended graphemes. If a scalar-level caller placed
    /// the caret inside a grapheme, remove that complete grapheme first.
    pub fn delete_grapheme(&mut self, direction: Direction) -> bool {
        let mut range = self.enclose_graphemes(self.selection).range();
        if range.is_empty() {
            let cursor = self.selection.cursor;
            let text = self.text();
            if !boundary(text, cursor) {
                range = adjacent(text, cursor, Direction::Earlier)
                    ..adjacent(text, cursor, Direction::Later);
            } else {
                let neighbor = adjacent(text, cursor, direction);
                range = cursor.min(neighbor)..cursor.max(neighbor);
            }
        }
        if range.is_empty() {
            return false;
        }
        self.replace(range, "")
            .expect("validated grapheme deletion");
        self.selection = self.enclose_graphemes(self.selection);
        true
    }

    /// Insert one complete text edit. Keep the inserted bytes in order and
    /// move the caret forward if the insertion joins it to the suffix.
    pub fn paste_graphemes(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let range = self.enclose_graphemes(self.selection).range();
        self.paste_range(range, bytes)?;
        let cursor = snap(self.text(), self.selection.cursor, Direction::Later);
        self.select_to(cursor, false);
        Ok(())
    }

    fn enclose_graphemes(&self, selection: Selection) -> Selection {
        let text = self.text();
        let range = selection.range();
        let start = snap(text, range.start, Direction::Earlier);
        let end = if range.is_empty() {
            start
        } else {
            snap(text, range.end, Direction::Later)
        };
        if selection.anchor <= selection.cursor {
            Selection {
                anchor: start,
                cursor: end,
            }
        } else {
            Selection {
                anchor: end,
                cursor: start,
            }
        }
    }
}

fn boundary(text: &str, offset: usize) -> bool {
    GraphemeCursor::new(offset, text.len(), true)
        .is_boundary(text, 0)
        .expect("complete validated document")
}

fn adjacent(text: &str, offset: usize, direction: Direction) -> usize {
    let mut cursor = GraphemeCursor::new(offset, text.len(), true);
    match direction {
        Direction::Earlier => cursor.prev_boundary(text, 0),
        Direction::Later => cursor.next_boundary(text, 0),
    }
    .expect("complete validated document")
    .unwrap_or(offset)
}

fn snap(text: &str, offset: usize, direction: Direction) -> usize {
    if boundary(text, offset) {
        offset
    } else {
        adjacent(text, offset, direction)
    }
}
