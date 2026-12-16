//! Transactional save state for a bounded UTF-8 document.

use crate::{Error, TextBuffer};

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
