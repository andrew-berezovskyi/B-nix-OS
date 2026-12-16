//! Bounded dirty rectangles in the coordinate space of a validated surface.

use crate::{Error, HEADER_BYTES, decode_frame, frame_header, surface::Surface};

const OPCODE: u16 = 4;
const PREFIX_BYTES: usize = 4;
const RECT_BYTES: usize = 16;
pub const MAX_RECTS: usize = 32;
pub const MAX_DAMAGE_FRAME_BYTES: usize = HEADER_BYTES + PREFIX_BYTES + MAX_RECTS * RECT_BYTES;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Region {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DamageError {
    Frame(Error),
    Count,
    Bounds,
    Output,
}

pub struct Damage {
    count: usize,
    regions: [Region; MAX_RECTS],
}

impl Damage {
    /// Bind the bounds check to a validated surface and a per-call count budget.
    pub fn new(regions: &[Region], surface: Surface, limit: usize) -> Result<Self, DamageError> {
        let mut damage = Self::empty(regions.len(), limit)?;
        for (slot, &region) in damage.regions[..damage.count].iter_mut().zip(regions) {
            *slot = checked_region(region, surface)?;
        }
        Ok(damage)
    }

    fn empty(count: usize, limit: usize) -> Result<Self, DamageError> {
        if count == 0 || count > limit.min(MAX_RECTS) {
            return Err(DamageError::Count);
        }
        Ok(Self {
            count,
            regions: [Region::default(); MAX_RECTS],
        })
    }

    pub fn regions(&self) -> &[Region] {
        &self.regions[..self.count]
    }

    pub fn decode(bytes: &[u8], surface: Surface, limit: usize) -> Result<Self, DamageError> {
        let (opcode, payload) = decode_frame(bytes).map_err(DamageError::Frame)?;
        if opcode != OPCODE {
            return Err(DamageError::Frame(Error::UnknownOpcode));
        }
        let (prefix, records) = payload
            .split_at_checked(PREFIX_BYTES)
            .ok_or(DamageError::Frame(Error::Length))?;
        if prefix[2..4] != [0, 0] {
            return Err(DamageError::Frame(Error::Reserved));
        }
        let count = u16::from_le_bytes([prefix[0], prefix[1]]) as usize;
        let mut damage = Self::empty(count, limit)?;
        if records.len() != count * RECT_BYTES {
            return Err(DamageError::Frame(Error::Length));
        }
        let (records, _) = records.as_chunks::<RECT_BYTES>();
        for (slot, record) in damage.regions[..count].iter_mut().zip(records) {
            let (fields, _) = record.as_chunks::<4>();
            *slot = checked_region(
                Region {
                    x: u32::from_le_bytes(fields[0]),
                    y: u32::from_le_bytes(fields[1]),
                    width: u32::from_le_bytes(fields[2]),
                    height: u32::from_le_bytes(fields[3]),
                },
                surface,
            )?;
        }
        Ok(damage)
    }

    /// Encode into caller-owned storage. Return only the complete frame.
    pub fn encode<'a>(&self, output: &'a mut [u8]) -> Result<&'a [u8], DamageError> {
        let length = HEADER_BYTES + PREFIX_BYTES + self.count * RECT_BYTES;
        let frame = output.get_mut(..length).ok_or(DamageError::Output)?;
        frame_header(frame, OPCODE);
        frame[12..16].fill(0);
        frame[16..18].copy_from_slice(&(self.count as u16).to_le_bytes());
        frame[18..20].fill(0);
        let (records, _) = frame[20..].as_chunks_mut::<RECT_BYTES>();
        for (region, record) in self.regions().iter().zip(records) {
            for (field, value) in record.as_chunks_mut::<4>().0.iter_mut().zip([
                region.x,
                region.y,
                region.width,
                region.height,
            ]) {
                *field = value.to_le_bytes();
            }
        }
        Ok(frame)
    }
}

fn checked_region(region: Region, surface: Surface) -> Result<Region, DamageError> {
    let (width, height) = surface.dimensions();
    if region.width == 0
        || region.height == 0
        || u64::from(region.x) + u64::from(region.width) > u64::from(width)
        || u64::from(region.y) + u64::from(region.height) > u64::from(height)
    {
        return Err(DamageError::Bounds);
    }
    Ok(region)
}

#[cfg(test)]
mod tests;
