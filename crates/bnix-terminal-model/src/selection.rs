//! UTF-8 extraction from a bounded selection of visible Terminal cells.

use crate::{
    scrollback::Scrollback,
    viewport::{Cell, Viewport},
};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Endpoint {
    pub row: usize,
    /// Gap before this column. The column count denotes the end of a row.
    pub column: usize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Endpoint,
    LengthOverflow,
    BufferTooSmall { required: usize },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Selection {
    anchor: Endpoint,
    head: Endpoint,
}

impl Selection {
    pub fn new<const ROWS: usize, const COLS: usize>(
        _viewport: &Viewport<ROWS, COLS>,
        anchor: Endpoint,
        head: Endpoint,
    ) -> Result<Self, Error> {
        Self::checked::<ROWS, COLS>(anchor, head)
    }

    pub const fn anchor(self) -> Endpoint {
        self.anchor
    }

    pub const fn head(self) -> Endpoint {
        self.head
    }

    /// Extend a selection without changing its anchor. Invalid geometry
    /// leaves the existing directional selection intact.
    pub fn extend<const ROWS: usize, const COLS: usize>(
        &mut self,
        viewport: &Viewport<ROWS, COLS>,
        head: Endpoint,
    ) -> Result<(), Error> {
        *self = Self::new(viewport, self.anchor, head)?;
        Ok(())
    }

    /// Return the number of UTF-8 bytes for the half-open selection. Blank
    /// cells are spaces and consecutive visual rows have an LF separator.
    /// Endpoints are in current viewport coordinates, so a caller clears or
    /// recomputes a selection when the visible scrollback content changes.
    pub fn encoded_length<const ROWS: usize, const COLS: usize>(
        self,
        viewport: &Viewport<ROWS, COLS>,
    ) -> Result<usize, Error> {
        self.encoded_length_from::<ROWS, COLS>(|index| viewport.row(index))
    }

    /// Encode complete text. An invalid selection or an undersized output
    /// buffer leaves all destination bytes unchanged.
    pub fn extract<'a, const ROWS: usize, const COLS: usize>(
        self,
        viewport: &Viewport<ROWS, COLS>,
        output: &'a mut [u8],
    ) -> Result<&'a str, Error> {
        self.extract_from::<ROWS, COLS>(|index| viewport.row(index), output)
    }

    fn checked<const ROWS: usize, const COLS: usize>(
        anchor: Endpoint,
        head: Endpoint,
    ) -> Result<Self, Error> {
        let selection = Self { anchor, head };
        selection.validate::<ROWS, COLS>()?;
        Ok(selection)
    }

    fn encoded_length_from<'screen, const ROWS: usize, const COLS: usize>(
        self,
        row: impl Fn(usize) -> Option<&'screen [Cell; COLS]>,
    ) -> Result<usize, Error> {
        let mut length = 0_usize;
        self.visit::<ROWS, COLS>(row, |scalar| {
            length = length
                .checked_add(scalar.len_utf8())
                .ok_or(Error::LengthOverflow)?;
            Ok(())
        })?;
        Ok(length)
    }

    fn extract_from<'screen, 'output, const ROWS: usize, const COLS: usize>(
        self,
        row: impl Fn(usize) -> Option<&'screen [Cell; COLS]>,
        output: &'output mut [u8],
    ) -> Result<&'output str, Error> {
        let required = self.encoded_length_from::<ROWS, COLS>(&row)?;
        let output = output
            .get_mut(..required)
            .ok_or(Error::BufferTooSmall { required })?;
        let mut offset = 0;
        self.visit::<ROWS, COLS>(row, |scalar| {
            let end = offset + scalar.len_utf8();
            scalar.encode_utf8(&mut output[offset..end]);
            offset = end;
            Ok(())
        })
        .expect("validated preflight on unchanged viewport");
        Ok(core::str::from_utf8(output).expect("encoded UTF-8 selection"))
    }

    fn validate<const ROWS: usize, const COLS: usize>(self) -> Result<(), Error> {
        for endpoint in [self.anchor, self.head] {
            if endpoint.row >= ROWS || endpoint.column > COLS {
                return Err(Error::Endpoint);
            }
        }
        Ok(())
    }

    fn visit<'screen, const ROWS: usize, const COLS: usize>(
        self,
        row: impl Fn(usize) -> Option<&'screen [Cell; COLS]>,
        mut visit_scalar: impl FnMut(char) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.validate::<ROWS, COLS>()?;
        let start = self.anchor.min(self.head);
        let end = self.anchor.max(self.head);
        for index in start.row..=end.row {
            let row = row(index).expect("validated visible row");
            let left = if index == start.row { start.column } else { 0 };
            let right = if index == end.row { end.column } else { COLS };
            if index != start.row {
                visit_scalar('\n')?;
            }
            for cell in &row[left..right] {
                visit_scalar(cell.scalar.unwrap_or(' '))?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PublishError<E> {
    Selection(Error),
    Sink(E),
}

/// Selection tied to the exact visible retained and live rows. Output and
/// browsing require an exclusive borrow of the screen. Once the borrow ends,
/// a changed view needs a newly established selection in that view's coordinates.
///
/// ```compile_fail
/// use bnix_terminal_model::{scrollback::{Browse, Scrollback}, selection::Endpoint};
/// let mut screen = Scrollback::<2, 8, 4>::new().unwrap();
/// let start = Endpoint { row: 0, column: 0 };
/// let end = Endpoint { row: 1, column: 4 };
/// let selection = screen.select_visible(start, end).unwrap();
/// screen.browse(Browse::Earlier);
/// selection.publish(&mut [0; 32], |_| Ok::<_, ()>(())).unwrap();
/// ```
pub struct VisibleSelection<'a, const ROWS: usize, const COLS: usize, const CAPACITY: usize> {
    screen: &'a Scrollback<ROWS, COLS, CAPACITY>,
    selection: Selection,
}

impl<const ROWS: usize, const COLS: usize, const CAPACITY: usize> Scrollback<ROWS, COLS, CAPACITY> {
    pub fn select_visible(
        &self,
        anchor: Endpoint,
        head: Endpoint,
    ) -> Result<VisibleSelection<'_, ROWS, COLS, CAPACITY>, Error> {
        Ok(VisibleSelection {
            screen: self,
            selection: Selection::checked::<ROWS, COLS>(anchor, head)?,
        })
    }
}

impl<const ROWS: usize, const COLS: usize, const CAPACITY: usize>
    VisibleSelection<'_, ROWS, COLS, CAPACITY>
{
    pub const fn anchor(&self) -> Endpoint {
        self.selection.anchor()
    }

    pub const fn head(&self) -> Endpoint {
        self.selection.head()
    }

    /// Extend against the same visible rows. Failed validation preserves the head.
    pub fn extend(&mut self, head: Endpoint) -> Result<(), Error> {
        self.selection = Selection::checked::<ROWS, COLS>(self.anchor(), head)?;
        Ok(())
    }

    /// Publish complete selected text to the caller's authorized destination.
    /// Empty selections return false without a call. Invalid or undersized
    /// scratch prevents publication. The sink owns authorization and any
    /// external side effects, including when it reports an error.
    pub fn publish<E>(
        &self,
        scratch: &mut [u8],
        sink: impl FnOnce(&str) -> Result<(), E>,
    ) -> Result<bool, PublishError<E>> {
        let selected = self
            .selection
            .extract_from::<ROWS, COLS>(|index| self.screen.row(index), scratch)
            .map_err(PublishError::Selection)?;
        if selected.is_empty() {
            return Ok(false);
        }
        sink(selected).map_err(PublishError::Sink)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests;
