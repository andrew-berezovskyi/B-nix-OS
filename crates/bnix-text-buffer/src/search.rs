//! Bounded literal find for the native text editor.

use core::ops::Range;

use crate::{Direction, Selection, TextBuffer};

pub const MAX_QUERY_BYTES: usize = 256;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FindError {
    EmptyQuery,
    QueryTooLong,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FindMatch {
    pub range: Range<usize>,
    pub wrapped: bool,
}

impl<const CAPACITY: usize> TextBuffer<CAPACITY> {
    /// Select an exact, case-sensitive UTF-8 match, with at most one wrap.
    ///
    /// Forward search starts at the cursor or the end of an unrelated
    /// selection. From a selected match, it starts one scalar after the
    /// match's beginning, so overlaps remain reachable. Backward search
    /// considers starts strictly before the lower edge of the selection.
    /// The selection moves in the search direction. An invalid query or a
    /// search with no match leaves the selection and text intact.
    pub fn find(
        &mut self,
        query: &str,
        direction: Direction,
    ) -> Result<Option<FindMatch>, FindError> {
        if query.is_empty() {
            return Err(FindError::EmptyQuery);
        }
        if query.len() > MAX_QUERY_BYTES {
            return Err(FindError::QueryTooLong);
        }
        if query.len() > self.length {
            return Ok(None);
        }

        let text = self.text();
        let selection = self.selection.range();
        let pivot = match direction {
            Direction::Earlier => selection.start,
            Direction::Later if &text[selection.clone()] == query => {
                selection.start + query.chars().next().expect("nonempty query").len_utf8()
            }
            Direction::Later => selection.end,
        };
        let mut before = text[..pivot].char_indices().map(|(offset, _)| offset);
        let mut after = text[pivot..]
            .char_indices()
            .map(|(offset, _)| pivot + offset);
        let matches = |&offset: &usize| text[offset..].starts_with(query);
        let forward = direction == Direction::Later;
        let first = if forward {
            after.find(matches)
        } else {
            before.by_ref().rev().find(matches)
        };
        let Some(start) = first.or_else(|| {
            if forward {
                before.find(matches)
            } else {
                after.rev().find(matches)
            }
        }) else {
            return Ok(None);
        };
        let end = start + query.len();
        let (anchor, cursor) = match direction {
            Direction::Earlier => (end, start),
            Direction::Later => (start, end),
        };
        self.selection = Selection { anchor, cursor };
        Ok(Some(FindMatch {
            range: start..end,
            wrapped: first.is_none(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matched<const N: usize>(
        text: &mut TextBuffer<N>,
        query: &str,
        direction: Direction,
        range: Range<usize>,
        wrapped: bool,
    ) {
        assert_eq!(
            text.find(query, direction),
            Ok(Some(FindMatch {
                range: range.clone(),
                wrapped
            }))
        );
        assert_eq!(text.selection().range(), range);
        assert_eq!(
            text.selection().cursor,
            match direction {
                Direction::Earlier => range.start,
                Direction::Later => range.end,
            }
        );
    }

    #[test]
    fn walks_overlapping_multibyte_matches_and_wraps_in_both_directions() {
        let input = "\u{1f642}\u{00e9}\u{00e9}\u{00e9}";
        let mut text = TextBuffer::<10>::from_utf8(input.as_bytes()).unwrap();
        let query = "\u{00e9}\u{00e9}";
        matched(&mut text, query, Direction::Later, 4..8, false);
        matched(&mut text, query, Direction::Later, 6..10, false);
        matched(&mut text, query, Direction::Later, 4..8, true);
        matched(&mut text, query, Direction::Earlier, 6..10, true);
        matched(&mut text, query, Direction::Earlier, 4..8, false);
        assert_eq!(text.text(), input);
    }

    #[test]
    fn collapsed_caret_and_unrelated_selection_use_documented_start_edges() {
        let mut text = TextBuffer::<12>::from_utf8(b"abc abc").unwrap();
        text.set_selection(Selection {
            anchor: 4,
            cursor: 4,
        })
        .unwrap();
        matched(&mut text, "abc", Direction::Later, 4..7, false);
        text.set_selection(Selection {
            anchor: 5,
            cursor: 1,
        })
        .unwrap();
        matched(&mut text, "abc", Direction::Later, 0..3, true);
        text.set_selection(Selection {
            anchor: 5,
            cursor: 1,
        })
        .unwrap();
        matched(&mut text, "abc", Direction::Earlier, 0..3, false);
    }

    #[test]
    fn oversized_empty_and_missing_queries_preserve_existing_text_and_selection() {
        let original = "E\u{0301} \u{00c9}";
        let mut text = TextBuffer::<8>::from_utf8(original.as_bytes()).unwrap();
        let selection = Selection {
            anchor: 3,
            cursor: 0,
        };
        text.set_selection(selection).unwrap();
        assert_eq!(text.find("", Direction::Later), Err(FindError::EmptyQuery));
        let oversized = "a".repeat(MAX_QUERY_BYTES + 1);
        assert_eq!(
            text.find(&oversized, Direction::Earlier),
            Err(FindError::QueryTooLong)
        );
        assert_eq!(text.find("\u{00e9}", Direction::Later), Ok(None));
        assert_eq!(text.selection(), selection);
        assert_eq!(
            text.find("\u{00c9}", Direction::Earlier)
                .unwrap()
                .unwrap()
                .range,
            4..6
        );
        text.set_selection(selection).unwrap();
        assert_eq!(text.find("\u{00c9}\u{0301}", Direction::Earlier), Ok(None));
        assert_eq!(text.selection(), selection);
        assert_eq!(text.text(), original);
        let mut empty = TextBuffer::<0>::default();
        assert_eq!(empty.find("a", Direction::Later), Ok(None));
        assert_eq!(empty.selection(), Selection::default());
    }

    #[test]
    fn accepts_the_exact_query_and_storage_capacity() {
        let input = "\u{00e9}".repeat(MAX_QUERY_BYTES / 2);
        let mut text = TextBuffer::<MAX_QUERY_BYTES>::from_utf8(input.as_bytes()).unwrap();
        matched(
            &mut text,
            &input,
            Direction::Later,
            0..MAX_QUERY_BYTES,
            false,
        );
        matched(
            &mut text,
            &input,
            Direction::Later,
            0..MAX_QUERY_BYTES,
            true,
        );
    }
}
