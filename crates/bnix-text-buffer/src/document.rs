//! Transactional save state for a bounded UTF-8 document.

use crate::{
    Direction, Error, TextBuffer,
    search::{FindError, FindMatch},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SaveOutcome {
    Unchanged,
    Saved,
}

/// Stores current text plus a bounded copy of its last acknowledged bytes.
pub struct Document<const CAPACITY: usize> {
    buffer: TextBuffer<CAPACITY>,
    saved: [u8; CAPACITY],
    saved_length: Option<usize>,
}

impl<const CAPACITY: usize> Document<CAPACITY> {
    /// Start a new untitled document. Even empty contents need an initial save.
    pub fn new(buffer: TextBuffer<CAPACITY>) -> Self {
        Self {
            buffer,
            saved: [0; CAPACITY],
            saved_length: None,
        }
    }

    /// Start from validated bytes already stored by the caller.
    pub fn open(bytes: &[u8]) -> Result<Self, Error> {
        let mut document = Self::new(TextBuffer::from_utf8(bytes)?);
        document.acknowledge_current();
        Ok(document)
    }

    pub const fn buffer(&self) -> &TextBuffer<CAPACITY> {
        &self.buffer
    }

    pub fn buffer_mut(&mut self) -> &mut TextBuffer<CAPACITY> {
        &mut self.buffer
    }

    /// Select a literal match using the current document text.
    ///
    /// The search changes only the selection. The acknowledged snapshot and
    /// whether a save is needed stay the same. See [`TextBuffer::find`] for
    /// the traversal and wrap rules.
    pub fn find(
        &mut self,
        query: &str,
        direction: Direction,
    ) -> Result<Option<FindMatch>, FindError> {
        self.buffer.find(query, direction)
    }

    /// Send a nonempty selection to the caller's authorized clipboard.
    /// An empty selection leaves the clipboard service untouched.
    pub fn copy_selection<E>(
        &self,
        publish: impl FnOnce(&[u8]) -> Result<(), E>,
    ) -> Result<bool, E> {
        let range = self.buffer.selection().range();
        if range.is_empty() {
            return Ok(false);
        }
        publish(&self.buffer.text().as_bytes()[range])?;
        Ok(true)
    }

    /// Delete the selected text only after the clipboard accepts it.
    pub fn cut_selection<E>(
        &mut self,
        publish: impl FnOnce(&[u8]) -> Result<(), E>,
    ) -> Result<bool, E> {
        if !self.copy_selection(publish)? {
            return Ok(false);
        }
        self.buffer.delete(Direction::Earlier);
        Ok(true)
    }

    pub fn saved_bytes(&self) -> Option<&[u8]> {
        self.saved_length.map(|length| &self.saved[..length])
    }

    /// True when a save is required to acknowledge the current contents.
    pub fn needs_save(&self) -> bool {
        self.saved_bytes() != Some(self.buffer.text().as_bytes())
    }

    /// Save to the document's current destination. Unchanged bytes skip the
    /// backend. The caller owns destination selection and atomicity of its
    /// write. It must acknowledge success only once all bytes are accepted.
    /// Errors preserve the existing saved baseline, text, and selection.
    pub fn save<E>(
        &mut self,
        write: impl FnOnce(&[u8]) -> Result<(), E>,
    ) -> Result<SaveOutcome, E> {
        if !self.needs_save() {
            return Ok(SaveOutcome::Unchanged);
        }
        write(self.buffer.text().as_bytes())?;
        self.acknowledge_current();
        Ok(SaveOutcome::Saved)
    }

    /// Explicitly replace edits with the acknowledged bytes and place the
    /// cursor at the start. An untitled document with no baseline is kept.
    pub fn restore_saved(&mut self) -> bool {
        let Some(saved) = self.saved_bytes() else {
            return false;
        };
        self.buffer = TextBuffer::from_utf8(saved).expect("validated saved document");
        true
    }

    fn acknowledge_current(&mut self) {
        let bytes = self.buffer.text().as_bytes();
        self.saved[..bytes.len()].copy_from_slice(bytes);
        self.saved[bytes.len()..].fill(0);
        self.saved_length = Some(bytes.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Selection;

    #[test]
    fn cut_preserves_utf8_selection_until_clipboard_accepts() {
        let original = "x\u{1f342}\u{0457}z";
        let mut document = Document::<16>::open(original.as_bytes()).unwrap();
        let selected = Selection {
            anchor: 7,
            cursor: 1,
        };
        document.buffer_mut().set_selection(selected).unwrap();
        assert_eq!(
            document.cut_selection(|bytes| {
                assert_eq!(bytes, "\u{1f342}\u{0457}".as_bytes());
                Err("clipboard locked")
            }),
            Err("clipboard locked")
        );
        assert_eq!(document.buffer().text(), original);
        assert_eq!(document.buffer().selection(), selected);
        assert!(!document.needs_save());

        let result: Result<_, ()> = document.cut_selection(|bytes| {
            assert_eq!(bytes, "\u{1f342}\u{0457}".as_bytes());
            Ok(())
        });
        assert_eq!(result, Ok(true));
        assert_eq!(document.buffer().text(), "xz");
        assert_eq!(document.saved_bytes(), Some(original.as_bytes()));
        assert!(document.needs_save());
        assert_eq!(
            document.cut_selection(|_| -> Result<(), ()> { panic!("empty cut") }),
            Ok(false)
        );
    }

    #[test]
    fn search_in_loaded_document_selects_matches_and_skips_save() {
        let original = "x\u{1f642}\r\n\u{1f642}";
        let mut document = Document::<12>::open(original.as_bytes()).unwrap();
        assert_eq!(
            document.find("\u{1f642}", Direction::Earlier),
            Ok(Some(FindMatch {
                range: 7..11,
                wrapped: true
            }))
        );
        let selected = Selection {
            anchor: 11,
            cursor: 7,
        };
        assert_eq!(document.buffer().selection(), selected);
        assert_eq!(document.saved_bytes(), Some(original.as_bytes()));
        assert!(!document.needs_save());
        let skipped: Result<_, ()> = document.save(|_| panic!("selection is not a content edit"));
        assert_eq!(skipped, Ok(SaveOutcome::Unchanged));
        assert_eq!(document.buffer().selection(), selected);
    }

    #[test]
    fn search_uses_unsaved_text_and_preserves_snapshot_through_save_retry() {
        let mut document = Document::<16>::open(b"original").unwrap();
        let revised = "A\u{03b2}Z";
        document.buffer_mut().replace(0..8, revised).unwrap();
        assert_eq!(document.find("original", Direction::Later), Ok(None));
        assert_eq!(
            document.find("\u{03b2}", Direction::Later),
            Ok(Some(FindMatch {
                range: 1..3,
                wrapped: true
            }))
        );
        let selected = Selection {
            anchor: 1,
            cursor: 3,
        };
        assert_eq!(
            document.find("", Direction::Earlier),
            Err(FindError::EmptyQuery)
        );
        assert_eq!(document.buffer().selection(), selected);
        assert_eq!(document.saved_bytes(), Some(b"original".as_slice()));
        assert!(document.needs_save());

        let failed = document.save(|bytes| {
            assert_eq!(bytes, revised.as_bytes());
            Err("backend refused the write")
        });
        assert_eq!(failed, Err("backend refused the write"));
        assert_eq!(document.saved_bytes(), Some(b"original".as_slice()));
        assert_eq!(document.buffer().selection(), selected);
        assert!(document.needs_save());

        let saved: Result<_, ()> = document.save(|bytes| {
            assert_eq!(bytes, revised.as_bytes());
            Ok(())
        });
        assert_eq!(saved, Ok(SaveOutcome::Saved));
        assert_eq!(document.saved_bytes(), Some(revised.as_bytes()));
        assert_eq!(document.buffer().selection(), selected);
        assert!(!document.needs_save());
    }

    #[test]
    fn keeps_exact_utf8_and_selection_on_failed_save_then_allows_retry() {
        let mut document = Document::<24>::open("x\u{0416}\r\n".as_bytes()).unwrap();
        document.buffer_mut().replace(0..1, "\u{1f680}").unwrap();
        let selection = Selection {
            anchor: 6,
            cursor: 4,
        };
        document.buffer_mut().set_selection(selection).unwrap();
        let expected = "\u{1f680}\u{0416}\r\n".as_bytes();
        let result = document.save(|bytes| {
            assert_eq!(bytes, expected);
            Err("write failed")
        });
        assert_eq!(result, Err("write failed"));
        assert_eq!(document.saved_bytes(), Some("x\u{0416}\r\n".as_bytes()));
        assert_eq!(document.buffer().text().as_bytes(), expected);
        assert_eq!(document.buffer().selection(), selection);
        assert!(document.needs_save());

        let result: Result<_, ()> = document.save(|bytes| {
            assert_eq!(bytes, expected);
            Ok(())
        });
        assert_eq!(result, Ok(SaveOutcome::Saved));
        assert_eq!(document.saved_bytes(), Some(expected));
        assert_eq!(document.buffer().selection(), selection);
        assert!(!document.needs_save());
    }

    #[test]
    fn equivalent_edits_skip_save_and_explicit_restore_recovers_bytes() {
        let mut document = Document::<8>::open(b"open").unwrap();
        document.buffer_mut().replace(0..1, "O").unwrap();
        assert!(document.needs_save());
        document.buffer_mut().replace(0..1, "o").unwrap();
        let result: Result<_, ()> =
            document.save(|_| panic!("unchanged text must not be submitted"));
        assert_eq!(result, Ok(SaveOutcome::Unchanged));
        document.buffer_mut().replace(0..4, "other").unwrap();
        assert!(document.restore_saved());
        assert_eq!(document.buffer().text(), "open");
        assert_eq!(document.buffer().selection(), Selection::default());
        assert!(!document.needs_save());
    }

    #[test]
    fn untitled_documents_can_commit_empty_bytes_and_failed_load_is_explicit() {
        assert!(matches!(
            Document::<4>::open(&[0xff]),
            Err(Error::InvalidUtf8)
        ));
        assert!(matches!(Document::<0>::open(b"x"), Err(Error::Capacity)));
        let mut document = Document::<0>::new(TextBuffer::default());
        assert_eq!(document.saved_bytes(), None);
        assert!(document.needs_save());
        assert!(!document.restore_saved());
        let result: Result<_, ()> = document.save(|bytes| {
            assert!(bytes.is_empty());
            Ok(())
        });
        assert_eq!(result, Ok(SaveOutcome::Saved));
        assert_eq!(document.saved_bytes(), Some([].as_slice()));
        assert!(!document.needs_save());
    }
}
