//! Interaction state for the Text Editor's literal find panel.

use crate::{
    Direction, Error, Selection, TextBuffer,
    document::Document,
    search::{FindError, FindMatch, MAX_QUERY_BYTES},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Control {
    Query,
    Previous,
    Next,
    Close,
}

const TAB_ORDER: [Control; 4] = [
    Control::Query,
    Control::Previous,
    Control::Next,
    Control::Close,
];

pub enum QueryEdit<'a> {
    Insert(&'a str),
    Replace(&'a str),
    Move(Direction),
    Delete(Direction),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueryError {
    FieldNotFocused,
    Buffer(Error),
}

/// A view can show or localize the outcome returned by each user action.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Outcome {
    Inactive,
    Dismissed,
    EmptyQuery,
    NoMatch,
    Match(FindMatch),
}

/// The owner routes keyboard events and restores editor focus on dismissal.
#[derive(Default)]
pub struct FindPanel {
    query: TextBuffer<MAX_QUERY_BYTES>,
    focused: Option<Control>,
}

impl FindPanel {
    /// Focus the query field. The panel retains the query between openings.
    pub fn open(&mut self) {
        self.focused = Some(Control::Query);
    }

    pub fn close(&mut self) {
        self.focused = None;
    }

    pub const fn focused(&self) -> Option<Control> {
        self.focused
    }

    pub fn query(&self) -> &str {
        self.query.text()
    }

    pub const fn query_selection(&self) -> Selection {
        self.query.selection()
    }

    pub fn set_focus(&mut self, control: Control) -> bool {
        if !self.is_enabled(control) {
            return false;
        }
        self.focused = Some(control);
        true
    }

    /// Tab and Shift-Tab wrap within the panel and skip unavailable controls.
    pub fn step_focus(&mut self, direction: Direction) -> Option<Control> {
        let focused = self.focused?;
        let mut index = TAB_ORDER
            .iter()
            .position(|&control| control == focused)
            .unwrap();
        for _ in TAB_ORDER {
            index = match direction {
                Direction::Later => (index + 1) % TAB_ORDER.len(),
                Direction::Earlier => (index + TAB_ORDER.len() - 1) % TAB_ORDER.len(),
            };
            let control = TAB_ORDER[index];
            if self.set_focus(control) {
                return Some(control);
            }
        }
        None
    }

    pub fn is_enabled(&self, control: Control) -> bool {
        self.focused.is_some()
            && match control {
                Control::Previous | Control::Next => !self.query().is_empty(),
                Control::Query | Control::Close => true,
            }
    }

    /// Apply an edit only while the query field owns focus. Rejected edits
    /// preserve the query and caret. This operation never edits the document.
    pub fn edit_query(&mut self, edit: QueryEdit<'_>) -> Result<(), QueryError> {
        if self.focused != Some(Control::Query) {
            return Err(QueryError::FieldNotFocused);
        }
        match edit {
            QueryEdit::Insert(text) => self.query.paste_graphemes(text.as_bytes()),
            QueryEdit::Replace(text) => self.query.replace(0..self.query.text().len(), text),
            QueryEdit::Move(direction) => {
                self.query.move_grapheme(direction, false);
                Ok(())
            }
            QueryEdit::Delete(direction) => {
                self.query.delete_grapheme(direction);
                Ok(())
            }
        }
        .map_err(QueryError::Buffer)
    }

    /// Query activation advances to the next match, as does the Next button.
    pub fn activate<const N: usize>(&mut self, document: &mut Document<N>) -> Outcome {
        match self.focused {
            Some(Control::Query | Control::Next) => self.find(document, Direction::Later),
            Some(Control::Previous) => self.find(document, Direction::Earlier),
            Some(Control::Close) => {
                self.close();
                Outcome::Dismissed
            }
            None => Outcome::Inactive,
        }
    }

    /// Run an open-panel search, for example through a Find Next shortcut.
    /// Only the document's selection changes on a successful match.
    pub fn find<const N: usize>(
        &self,
        document: &mut Document<N>,
        direction: Direction,
    ) -> Outcome {
        if self.focused.is_none() {
            return Outcome::Inactive;
        }
        match document.find(self.query(), direction) {
            Ok(Some(matched)) => Outcome::Match(matched),
            Ok(None) => Outcome::NoMatch,
            Err(FindError::EmptyQuery) => Outcome::EmptyQuery,
            Err(FindError::QueryTooLong) => unreachable!("query buffer uses the search size limit"),
        }
    }
}

#[cfg(test)]
mod tests;
