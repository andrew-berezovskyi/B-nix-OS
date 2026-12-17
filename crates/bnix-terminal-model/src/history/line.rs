//! Bounded input and recall state for a local command-line session.

use crate::Direction;

use super::{Entry, History};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputError {
    Capacity,
    Control,
}

#[derive(Clone, Copy)]
struct Line<const BYTES: usize> {
    entry: Entry<BYTES>,
    cursor: usize,
}

impl<const BYTES: usize> Line<BYTES> {
    const EMPTY: Self = Self {
        entry: Entry::EMPTY,
        cursor: 0,
    };
}

/// A single local command draft, with optional in-memory history.
///
/// Cursor positions are UTF-8 byte offsets at scalar boundaries. This model
/// edits and recalls text. The caller owns input routing and command IO.
pub struct CommandLine<const ENTRIES: usize, const BYTES: usize> {
    history: History<ENTRIES, BYTES>,
    line: Line<BYTES>,
    draft: Option<Line<BYTES>>,
}

impl<const ENTRIES: usize, const BYTES: usize> Default for CommandLine<ENTRIES, BYTES> {
    fn default() -> Self {
        Self {
            history: History::default(),
            line: Line::EMPTY,
            draft: None,
        }
    }
}

impl<const ENTRIES: usize, const BYTES: usize> CommandLine<ENTRIES, BYTES> {
    pub fn text(&self) -> &str {
        self.line.entry.as_str()
    }

    pub const fn cursor(&self) -> usize {
        self.line.cursor
    }

    /// Insert text at the cursor atomically. Control characters, including
    /// pasted line breaks, are refused before editing or leaving recall.
    pub fn insert(&mut self, text: &str) -> Result<(), InputError> {
        let cursor = self.line.cursor;
        let old_len = self.line.entry.length;
        if text.len() > BYTES - old_len {
            return Err(InputError::Capacity);
        }
        if text.chars().any(char::is_control) {
            return Err(InputError::Control);
        }
        if !text.is_empty() {
            let end = cursor + text.len();
            self.line.entry.bytes.copy_within(cursor..old_len, end);
            self.line.entry.bytes[cursor..end].copy_from_slice(text.as_bytes());
            self.line.entry.length = old_len + text.len();
            self.line.cursor = end;
            self.leave_recall();
        }
        Ok(())
    }

    pub fn backspace(&mut self) -> bool {
        let cursor = self.line.cursor;
        let Some((start, _)) = self.text()[..cursor].char_indices().next_back() else {
            return false;
        };
        let end = self.line.entry.length;
        self.line.entry.bytes.copy_within(cursor..end, start);
        self.line.entry.length = end - (cursor - start);
        self.line.entry.bytes[self.line.entry.length..end].fill(0);
        self.line.cursor = start;
        self.leave_recall();
        true
    }

    /// Up/Down navigate history. Exiting recall restores the pre-recall
    /// draft and cursor. Editing a recalled line starts a new draft.
    /// Left/Right move by one scalar and keep the recall session intact.
    pub fn navigate(&mut self, direction: Direction) {
        match direction {
            Direction::Up => {
                if let Some(command) = self.history.previous() {
                    self.draft.get_or_insert(self.line);
                    self.line.entry.set(command);
                    self.line.cursor = command.len();
                }
            }
            Direction::Down => {
                if let Some(draft) = self.draft {
                    if let Some(command) = self.history.next_newer() {
                        self.line.entry.set(command);
                        self.line.cursor = command.len();
                    } else {
                        self.line = draft;
                        self.draft = None;
                    }
                }
            }
            Direction::Left => {
                if let Some((offset, _)) =
                    self.text()[..self.line.cursor].char_indices().next_back()
                {
                    self.line.cursor = offset;
                }
            }
            Direction::Right => {
                if let Some(scalar) = self.text()[self.line.cursor..].chars().next() {
                    self.line.cursor += scalar.len_utf8();
                }
            }
        }
    }

    /// Submit a nonblank line to the caller. Rejection leaves the current
    /// line, cursor, history and saved draft intact. On acceptance the line
    /// is cleared. Set `remember` only when the session may retain this text.
    /// Blank lines are ignored and return false without calling the backend.
    pub fn submit<E>(
        &mut self,
        remember: bool,
        send: impl FnOnce(&str) -> Result<(), E>,
    ) -> Result<bool, E> {
        let command = self.line.entry.as_str();
        if command.trim().is_empty() {
            return Ok(false);
        }
        send(command)?;
        if remember && ENTRIES != 0 {
            self.history
                .record(command)
                .expect("validated command input");
        }
        self.line = Line::EMPTY;
        self.leave_recall();
        Ok(true)
    }

    fn leave_recall(&mut self) {
        self.draft = None;
        self.history.recalled_age = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn down_restores_multibyte_draft_and_original_cursor() {
        let mut line = CommandLine::<2, 16>::default();
        for command in ["older", "newer"] {
            line.insert(command).unwrap();
            assert_eq!(line.submit(true, |_| Ok::<_, ()>(())), Ok(true));
        }
        let draft = "a\u{1f642}z";
        line.insert(draft).unwrap();
        line.navigate(Direction::Left);
        assert_eq!(line.cursor(), 5);
        line.navigate(Direction::Up);
        assert_eq!(line.text(), "newer");
        line.navigate(Direction::Up);
        line.navigate(Direction::Up);
        assert_eq!(line.text(), "older");
        line.navigate(Direction::Down);
        line.navigate(Direction::Left);
        line.navigate(Direction::Down);
        assert_eq!(line.text(), draft);
        assert_eq!(line.cursor(), 5);
    }

    #[test]
    fn capacity_and_control_rejection_keep_recall_state_and_editing_detaches() {
        let mut line = CommandLine::<1, 6>::default();
        line.insert("a\u{1f642}z").unwrap();
        line.submit(true, |_| Ok::<_, ()>(())).unwrap();
        line.insert("draft").unwrap();
        line.navigate(Direction::Up);
        assert_eq!(line.insert("q"), Err(InputError::Capacity));
        line.navigate(Direction::Down);
        assert_eq!(line.text(), "draft");
        line.navigate(Direction::Up);
        line.navigate(Direction::Left);
        assert!(line.backspace());
        assert_eq!(line.text(), "az");
        line.navigate(Direction::Down);
        assert_eq!(line.text(), "az");
        assert_eq!(line.insert("x\n"), Err(InputError::Control));
        line.insert("\u{1f642}").unwrap();
        assert_eq!(line.text(), "a\u{1f642}z");
        assert_eq!(line.cursor(), 5);
    }

    #[test]
    fn rejected_send_keeps_recall_and_private_send_does_not_record() {
        let mut line = CommandLine::<2, 16>::default();
        line.insert("saved").unwrap();
        line.submit(true, |_| Ok::<_, ()>(())).unwrap();
        line.insert("private").unwrap();
        line.navigate(Direction::Up);
        let result = line.submit(true, |text| {
            assert_eq!(text, "saved");
            Err("backend busy")
        });
        assert_eq!(result, Err("backend busy"));
        assert_eq!(line.text(), "saved");
        line.navigate(Direction::Down);
        assert_eq!(line.text(), "private");
        assert_eq!(
            line.submit(false, |text| {
                assert_eq!(text, "private");
                Ok::<_, ()>(())
            }),
            Ok(true)
        );
        assert_eq!(line.text(), "");
        line.navigate(Direction::Up);
        assert_eq!(line.text(), "saved");
    }

    #[test]
    fn blank_input_and_disabled_history_are_supported() {
        let mut line = CommandLine::<0, 4>::default();
        line.insert(" ").unwrap();
        assert_eq!(
            line.submit(false, |_| -> Result<(), ()> { panic!("blank submission") }),
            Ok(false)
        );
        assert_eq!(line.text(), " ");
        line.insert("one").unwrap();
        assert_eq!(
            line.submit(true, |text| {
                assert_eq!(text, " one");
                Ok::<_, ()>(())
            }),
            Ok(true)
        );
        line.navigate(Direction::Up);
        assert_eq!(line.text(), "");
        assert!(!line.backspace());
    }
}
