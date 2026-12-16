//! A bounded descriptor for a linear premultiplied 32-bit pixel buffer.

use crate::{Error, HEADER_BYTES, decode_frame, frame_header};

const OPCODE: u16 = 3;
pub const FRAME_BYTES: usize = HEADER_BYTES + 24;
pub const MAX_DIMENSION: u32 = 16_384;
pub const MAX_PITCH: u32 = 256 * 1024;
pub const MAX_BACKING_BYTES: u64 = 512 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    Rgba8888,
    Bgra8888,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Limits {
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub backing_bytes: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SurfaceError {
    Frame(Error),
    Format,
    Empty,
    Pitch,
    ResourceLimit,
    BackingExtent,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Surface {
    width: u32,
    height: u32,
    pitch: u32,
    format: Format,
    backing_bytes: u64,
}

impl Surface {
    /// Validate a value against protocol limits, caller budgets, and the
    /// independently known extent of the actual backing allocation.
    pub fn new(
        width: u32,
        height: u32,
        pitch: u32,
        format: Format,
        backing_bytes: u64,
        limits: Limits,
        available_backing: u64,
    ) -> Result<Self, SurfaceError> {
        if width == 0 || height == 0 {
            return Err(SurfaceError::Empty);
        }
        if width > limits.width.min(MAX_DIMENSION)
            || height > limits.height.min(MAX_DIMENSION)
            || pitch > limits.pitch.min(MAX_PITCH)
            || backing_bytes > limits.backing_bytes.min(MAX_BACKING_BYTES)
        {
            return Err(SurfaceError::ResourceLimit);
        }
        let row_bytes = u64::from(width) * 4;
        if u64::from(pitch) < row_bytes {
            return Err(SurfaceError::Pitch);
        }
        let required = u64::from(height - 1) * u64::from(pitch) + row_bytes;
        if required > backing_bytes || backing_bytes > available_backing {
            return Err(SurfaceError::BackingExtent);
        }
        Ok(Self {
            width,
            height,
            pitch,
            format,
            backing_bytes,
        })
    }

    pub const fn dimensions(self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub const fn pitch(self) -> u32 {
        self.pitch
    }

    pub const fn format(self) -> Format {
        self.format
    }

    pub const fn backing_bytes(self) -> u64 {
        self.backing_bytes
    }

    pub fn decode(
        bytes: &[u8],
        limits: Limits,
        available_backing: u64,
    ) -> Result<Self, SurfaceError> {
        let (opcode, payload) = decode_frame(bytes).map_err(SurfaceError::Frame)?;
        if opcode != OPCODE {
            return Err(SurfaceError::Frame(Error::UnknownOpcode));
        }
        let (fields, _) = payload.as_chunks::<4>();
        let &[width, height, pitch, format, backing_low, backing_high] = fields else {
            return Err(SurfaceError::Frame(Error::Length));
        };
        if bytes.len() != FRAME_BYTES {
            return Err(SurfaceError::Frame(Error::Length));
        }
        let format = match u32::from_le_bytes(format) {
            1 => Format::Rgba8888,
            2 => Format::Bgra8888,
            _ => return Err(SurfaceError::Format),
        };
        let backing_bytes = u64::from(u32::from_le_bytes(backing_low))
            | (u64::from(u32::from_le_bytes(backing_high)) << 32);
        Self::new(
            u32::from_le_bytes(width),
            u32::from_le_bytes(height),
            u32::from_le_bytes(pitch),
            format,
            backing_bytes,
            limits,
            available_backing,
        )
    }

    pub fn encode(self) -> [u8; FRAME_BYTES] {
        let mut bytes = [0; FRAME_BYTES];
        frame_header(&mut bytes, OPCODE);
        let format: u32 = match self.format {
            Format::Rgba8888 => 1,
            Format::Bgra8888 => 2,
        };
        bytes[16..20].copy_from_slice(&self.width.to_le_bytes());
        bytes[20..24].copy_from_slice(&self.height.to_le_bytes());
        bytes[24..28].copy_from_slice(&self.pitch.to_le_bytes());
        bytes[28..32].copy_from_slice(&format.to_le_bytes());
        bytes[32..40].copy_from_slice(&self.backing_bytes.to_le_bytes());
        bytes
    }
}

#[cfg(test)]
mod tests;
