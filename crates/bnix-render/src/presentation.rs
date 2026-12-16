//! Safe conversion from a software frame to an opaque 32-bit output buffer.

use crate::{Coverage, LayoutError, PIXEL_BYTES, Surface, blend_sample, visible_bytes};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OutputFormat {
    shifts: [u8; 3],
}

impl OutputFormat {
    /// Describe three non-overlapping 8-bit RGB fields in a 32-bit
    /// little-endian pixel. All remaining bits are written as zero.
    pub fn rgb(red_shift: u8, green_shift: u8, blue_shift: u8) -> Result<Self, OutputError> {
        let shifts = [red_shift, green_shift, blue_shift];
        if shifts.iter().any(|shift| *shift > 24)
            || red_shift.abs_diff(green_shift) < 8
            || red_shift.abs_diff(blue_shift) < 8
            || green_shift.abs_diff(blue_shift) < 8
        {
            return Err(OutputError::Format);
        }
        Ok(Self { shifts })
    }

    fn pack(self, red: u8, green: u8, blue: u8) -> [u8; PIXEL_BYTES] {
        let [r, g, b] = self.shifts;
        ((u32::from(red) << r) | (u32::from(green) << g) | (u32::from(blue) << b)).to_le_bytes()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OutputError {
    Format,
    Layout(LayoutError),
    Dimensions,
}

/// A mutable linear pixel buffer. The owner establishes ordinary writable
/// memory, synchronization, and any hardware-specific publication separately.
pub struct OutputBuffer<'a> {
    width: u32,
    height: u32,
    pitch: usize,
    format: OutputFormat,
    bytes: &'a mut [u8],
}

impl<'a> OutputBuffer<'a> {
    pub fn new(
        width: u32,
        height: u32,
        pitch: usize,
        format: OutputFormat,
        bytes: &'a mut [u8],
    ) -> Result<Self, OutputError> {
        let required = visible_bytes(width, height, pitch).map_err(OutputError::Layout)?;
        let bytes = bytes
            .get_mut(..required)
            .ok_or(OutputError::Layout(LayoutError::ShortBuffer))?;
        Ok(Self {
            width,
            height,
            pitch,
            format,
            bytes,
        })
    }

    pub(crate) const fn extent(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Convert one clipped damage rectangle from a same-size software frame.
    /// Premultiplied inputs are flattened against the supplied opaque RGB
    /// background. Pixels outside the rectangle and row padding are preserved.
    pub fn present(
        &mut self,
        frame: &Surface<'_>,
        damage: Coverage,
        background: [u8; 3],
    ) -> Result<Option<Coverage>, OutputError> {
        if (self.width, self.height) != (frame.layout.width, frame.layout.height) {
            return Err(OutputError::Dimensions);
        }
        let right = damage.x.saturating_add(damage.width).min(self.width);
        let bottom = damage.y.saturating_add(damage.height).min(self.height);
        if damage.x >= right || damage.y >= bottom {
            return Ok(None);
        }
        let x = damage.x as usize * PIXEL_BYTES;
        let row_bytes = (right - damage.x) as usize * PIXEL_BYTES;
        for y in damage.y as usize..bottom as usize {
            let input = frame.layout.offset(damage.x as usize, y);
            let output = y * self.pitch + x;
            let source = frame.bytes[input..input + row_bytes]
                .as_chunks::<PIXEL_BYTES>()
                .0;
            let target = self.bytes[output..output + row_bytes]
                .as_chunks_mut::<PIXEL_BYTES>()
                .0;
            for (&pixel, destination) in source.iter().zip(target) {
                let [r, g, b, alpha] = frame.layout.format.rgba(pixel);
                let [bg_r, bg_g, bg_b] = background;
                *destination = self.format.pack(
                    blend_sample(r.min(alpha), bg_r, alpha),
                    blend_sample(g.min(alpha), bg_g, alpha),
                    blend_sample(b.min(alpha), bg_b, alpha),
                );
            }
        }
        Ok(Some(Coverage {
            x: damage.x,
            y: damage.y,
            width: right - damage.x,
            height: bottom - damage.y,
        }))
    }
}

#[cfg(test)]
mod tests;
