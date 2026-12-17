//! UTF-8 extraction from a bounded selection of visible Terminal cells.

use crate::viewport::Viewport;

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
        let selection = Self { anchor, head };
        selection.validate::<ROWS, COLS>()?;
        Ok(selection)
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
        let mut length = 0_usize;
        self.visit(viewport, |scalar| {
            length = length
                .checked_add(scalar.len_utf8())
                .ok_or(Error::LengthOverflow)?;
            Ok(())
        })?;
        Ok(length)
    }

    /// Encode complete text. An invalid selection or an undersized output
    /// buffer leaves all destination bytes unchanged.
    pub fn extract<'a, const ROWS: usize, const COLS: usize>(
        self,
        viewport: &Viewport<ROWS, COLS>,
        output: &'a mut [u8],
    ) -> Result<&'a str, Error> {
        let required = self.encoded_length(viewport)?;
        let output = output
            .get_mut(..required)
            .ok_or(Error::BufferTooSmall { required })?;
        let mut offset = 0;
        self.visit(viewport, |scalar| {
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

    fn visit<const ROWS: usize, const COLS: usize>(
        self,
        viewport: &Viewport<ROWS, COLS>,
        mut visit_scalar: impl FnMut(char) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.validate::<ROWS, COLS>()?;
        let start = self.anchor.min(self.head);
        let end = self.anchor.max(self.head);
        for index in start.row..=end.row {
            let row = viewport.row(index).expect("validated visible row");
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

#[cfg(test)]
mod tests;
