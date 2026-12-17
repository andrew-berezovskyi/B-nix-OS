//! Allocation-free software stroke for the approved boot leaf contour.

use super::{Frame, leaf};
use crate::{Coverage, LayoutError, Rect, SurfaceMut};

pub const MIN_HEIGHT: u32 = 16;
pub const MAX_HEIGHT: u32 = 512;
pub const MAX_THICKNESS: u32 = 8;

const BAND_ROWS: usize = 4;
const ROW_PIXELS: usize = (MAX_HEIGHT * 88 / 128 + MAX_THICKNESS) as usize;
const SUBPIXELS: i64 = 8;
const SAMPLE_SIDE: usize = 4;
const SAMPLES: u32 = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Height,
    Thickness,
    Coordinate,
}

#[derive(Clone, Copy, Debug)]
pub struct LeafStroke {
    origin: (i32, i32),
    height: u32,
    radius: i64,
    bounds: Rect,
}

impl LeafStroke {
    /// Position the approved viewBox at its physical top-left. Its width
    /// derives from its height and never stretches the mark.
    pub fn new(origin: (i32, i32), height: u32, thickness: u32) -> Result<Self, Error> {
        if !(MIN_HEIGHT..=MAX_HEIGHT).contains(&height) {
            return Err(Error::Height);
        }
        if !(1..=MAX_THICKNESS).contains(&thickness) {
            return Err(Error::Thickness);
        }
        let margin = thickness.div_ceil(2);
        let x = origin
            .0
            .checked_sub(margin as i32)
            .ok_or(Error::Coordinate)?;
        let y = origin
            .1
            .checked_sub(margin as i32)
            .ok_or(Error::Coordinate)?;
        let width = (height * 88).div_ceil(128) + 2 * margin;
        let expanded_height = height + 2 * margin;
        x.checked_add(width as i32).ok_or(Error::Coordinate)?;
        y.checked_add(expanded_height as i32)
            .ok_or(Error::Coordinate)?;
        Ok(Self {
            origin,
            height,
            radius: i64::from(thickness) * SUBPIXELS / 2,
            bounds: Rect {
                x,
                y,
                width,
                height: expanded_height,
            },
        })
    }

    /// Paint the frame's contour overlay. The approved underlying logo alpha
    /// is supplied independently by the presenter. Return a conservative
    /// clipped damage rectangle only when some stroke pixels were written.
    pub fn paint(
        self,
        target: &mut SurfaceMut<'_>,
        frame: &Frame,
        color: [u8; 3],
        clip: Rect,
    ) -> Result<Option<Coverage>, LayoutError> {
        if frame.leaf_opacity == 0 || frame.contour.segments().is_empty() {
            return Ok(None);
        }
        let Some(coverage) = target.clipped(self.bounds, clip) else {
            return Ok(None);
        };
        let width = coverage.width as usize;
        let mut wrote = false;
        for band_y in (coverage.y..coverage.y + coverage.height).step_by(BAND_ROWS) {
            let rows = BAND_ROWS.min((coverage.y + coverage.height - band_y) as usize);
            let mut samples = [[0; ROW_PIXELS]; BAND_ROWS];
            for span in frame.contour.leaf_spans() {
                let start = self.project(span.start);
                let end = self.project(span.end);
                mark_band(
                    &mut samples[..rows],
                    (coverage.x, band_y),
                    width,
                    start,
                    end,
                    self.radius,
                );
            }
            let mut mask = [0; ROW_PIXELS];
            for (row_index, row) in samples[..rows].iter().enumerate() {
                for (alpha, bits) in mask[..width].iter_mut().zip(&row[..width]) {
                    *alpha = ((bits.count_ones() * u32::from(frame.leaf_opacity) + SAMPLES / 2)
                        / SAMPLES) as u8;
                }
                if mask[..width].iter().any(|&alpha| alpha != 0) {
                    let bounds = Rect {
                        x: coverage.x as i32,
                        y: band_y as i32 + row_index as i32,
                        width: coverage.width,
                        height: 1,
                    };
                    target.composite_mask(&mask[..width], bounds, color, clip)?;
                    wrote = true;
                }
            }
        }
        Ok(wrote.then_some(coverage))
    }

    fn project(self, point: leaf::Point) -> (i64, i64) {
        let project = |coordinate: u32, origin: i32| {
            let numerator = i64::from(coordinate) * i64::from(self.height) * SUBPIXELS;
            let divisor = i64::from(leaf::LEAF_HEIGHT);
            i64::from(origin) * SUBPIXELS + (numerator + divisor / 2) / divisor
        };
        (
            project(point.x, self.origin.0),
            project(point.y, self.origin.1),
        )
    }
}

type EdgePoint = (i64, i64);

fn mark_band(
    rows: &mut [[u16; ROW_PIXELS]],
    origin: (u32, u32),
    width: usize,
    start: EdgePoint,
    end: EdgePoint,
    radius: i64,
) {
    let (left, top) = (i64::from(origin.0), i64::from(origin.1));
    let x_min = ((start.0.min(end.0) - radius).div_euclid(SUBPIXELS) - left).clamp(0, width as i64);
    let x_end =
        ((start.0.max(end.0) + radius).div_euclid(SUBPIXELS) - left + 1).clamp(0, width as i64);
    let y_min =
        ((start.1.min(end.1) - radius).div_euclid(SUBPIXELS) - top).clamp(0, rows.len() as i64);
    let y_end =
        ((start.1.max(end.1) + radius).div_euclid(SUBPIXELS) - top + 1).clamp(0, rows.len() as i64);
    for (row, pixels) in rows
        .iter_mut()
        .enumerate()
        .take(y_end as usize)
        .skip(y_min as usize)
    {
        for (column, bits) in pixels
            .iter_mut()
            .enumerate()
            .take(x_end as usize)
            .skip(x_min as usize)
        {
            let x = (left + column as i64) * SUBPIXELS;
            let y = (top + row as i64) * SUBPIXELS;
            for sy in 0..SAMPLE_SIDE {
                for sx in 0..SAMPLE_SIDE {
                    let bit = 1 << (sy * SAMPLE_SIDE + sx);
                    let point = (x + 2 * sx as i64 + 1, y + 2 * sy as i64 + 1);
                    if *bits & bit == 0 && in_capsule(point, start, end, radius) {
                        *bits |= bit;
                    }
                }
            }
        }
    }
}

fn in_capsule(point: EdgePoint, start: EdgePoint, end: EdgePoint, radius: i64) -> bool {
    let (dx, dy) = (end.0 - start.0, end.1 - start.1);
    let (x, y) = (point.0 - start.0, point.1 - start.1);
    let radius_squared = radius * radius;
    let length = dx * dx + dy * dy;
    let projection = x * dx + y * dy;
    if projection <= 0 {
        return x * x + y * y <= radius_squared;
    }
    if projection >= length {
        return (x - dx).pow(2) + (y - dy).pow(2) <= radius_squared;
    }
    // Differences are bounded by the maximum projected viewBox and margin.
    (x * dy - y * dx).pow(2) <= radius_squared * length
}

#[cfg(test)]
mod tests;
