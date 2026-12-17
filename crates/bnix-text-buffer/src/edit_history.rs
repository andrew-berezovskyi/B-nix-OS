//! Bounded, transactional undo and redo for an editor document.

use crate::{TextBuffer, document::Document};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Diverged;

struct Edit<const CAPACITY: usize> {
    before: TextBuffer<CAPACITY>,
    after: TextBuffer<CAPACITY>,
}

/// A caller-selected number of exact before/after document snapshots.
/// One history belongs to one document. Clear it when switching documents
/// or explicitly discarding edits. Cursor motion and saves preserve history.
pub struct EditHistory<const CAPACITY: usize, const STEPS: usize> {
    entries: [Option<Edit<CAPACITY>>; STEPS],
    applied: usize,
}

impl<const CAPACITY: usize, const STEPS: usize> Default for EditHistory<CAPACITY, STEPS> {
    fn default() -> Self {
        Self {
            entries: [const { None }; STEPS],
            applied: 0,
        }
    }
}

impl<const CAPACITY: usize, const STEPS: usize> EditHistory<CAPACITY, STEPS> {
    pub const fn can_undo(&self) -> bool {
        self.applied != 0
    }

    pub fn can_redo(&self) -> bool {
        self.entries.get(self.applied).is_some_and(Option::is_some)
    }

    pub fn clear(&mut self) {
        self.entries.fill_with(|| None);
        self.applied = 0;
    }

    /// Apply one transaction using the ordinary buffer editing operations.
    /// Errors discard the working text and selection without changing
    /// either history branch. Successful selection-only changes are applied
    /// without recording a content edit. An edit after undo drops redo.
    pub fn transact<E>(
        &mut self,
        document: &mut Document<CAPACITY>,
        edit: impl FnOnce(&mut TextBuffer<CAPACITY>) -> Result<(), E>,
    ) -> Result<bool, E> {
        let before = document.buffer();
        let mut after = before.clone();
        edit(&mut after)?;
        let changed = before.text() != after.text();
        if changed && STEPS != 0 {
            if self
                .expected()
                .is_some_and(|expected| expected.text() != before.text())
            {
                // An external content edit started a different history.
                self.clear();
            }
            self.entries[self.applied..].fill_with(|| None);
            if self.applied == STEPS {
                self.entries.rotate_left(1);
                self.applied -= 1;
            }
            self.entries[self.applied] = Some(Edit {
                before: before.clone(),
                after: after.clone(),
            });
            self.applied += 1;
        }
        *document.buffer_mut() = after;
        Ok(changed)
    }

    /// Restore the exact prior text and oriented selection. A different
    /// current text indicates an external edit and refuses replay. Moving
    /// the caret or acknowledging a save does not prevent replay.
    pub fn undo(&mut self, document: &mut Document<CAPACITY>) -> Result<bool, Diverged> {
        let Some(index) = self.applied.checked_sub(1) else {
            return Ok(false);
        };
        let edit = self.entries[index].as_ref().expect("applied history entry");
        Self::replay(document, &edit.after, &edit.before)?;
        self.applied = index;
        Ok(true)
    }

    /// Reapply the exact post-edit text and selection from the redo branch.
    pub fn redo(&mut self, document: &mut Document<CAPACITY>) -> Result<bool, Diverged> {
        let Some(edit) = self.entries.get(self.applied).and_then(Option::as_ref) else {
            return Ok(false);
        };
        Self::replay(document, &edit.before, &edit.after)?;
        self.applied += 1;
        Ok(true)
    }

    fn expected(&self) -> Option<&TextBuffer<CAPACITY>> {
        if let Some(index) = self.applied.checked_sub(1) {
            self.entries[index].as_ref().map(|edit| &edit.after)
        } else {
            self.entries.first()?.as_ref().map(|edit| &edit.before)
        }
    }

    fn replay(
        document: &mut Document<CAPACITY>,
        expected: &TextBuffer<CAPACITY>,
        replacement: &TextBuffer<CAPACITY>,
    ) -> Result<(), Diverged> {
        if document.buffer().text() != expected.text() {
            return Err(Diverged);
        }
        *document.buffer_mut() = replacement.clone();
        Ok(())
    }
}

#[cfg(test)]
mod tests;
