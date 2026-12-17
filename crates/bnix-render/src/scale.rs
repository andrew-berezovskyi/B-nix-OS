//! Checked output-local coordinate conversion for fractional scaling.

use crate::{Coverage, PIXEL_BYTES, Rect, Surface, SurfaceMut};

/// Custom scale components are bounded before coordinate arithmetic.
pub const MAX_SCALE_COMPONENT: u32 = 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScaleError {
    Component,
    Range,
    EmptyOutput,
    LogicalExtent,
    RasterBounds,
}

/// Physical pixels per logical unit, stored as a reduced positive ratio.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Scale {
    numerator: u32,
    denominator: u32,
}

impl Scale {
    pub const P100: Self = Self {
        numerator: 1,
        denominator: 1,
    };
    pub const P125: Self = Self {
        numerator: 5,
        denominator: 4,
    };
    pub const P150: Self = Self {
        numerator: 3,
        denominator: 2,
    };
    pub const P175: Self = Self {
        numerator: 7,
        denominator: 4,
    };
    pub const P200: Self = Self {
        numerator: 2,
        denominator: 1,
    };

    /// Accept scales in the inclusive range 50–400 percent.
    pub fn custom(numerator: u32, denominator: u32) -> Result<Self, ScaleError> {
        if !(1..=MAX_SCALE_COMPONENT).contains(&numerator)
            || !(1..=MAX_SCALE_COMPONENT).contains(&denominator)
        {
            return Err(ScaleError::Component);
        }
        if numerator * 2 < denominator || numerator > denominator * 4 {
            return Err(ScaleError::Range);
        }
        let mut a = numerator;
        let mut b = denominator;
        while b != 0 {
            (a, b) = (b, a % b);
        }
        Ok(Self {
            numerator: numerator / a,
            denominator: denominator / a,
        })
    }

    pub const fn ratio(self) -> (u32, u32) {
        (self.numerator, self.denominator)
    }

    fn inverse(self) -> Self {
        Self {
            numerator: self.denominator,
            denominator: self.numerator,
        }
    }

    // All callers pass signed u32 extents or a signed i32 origin plus one u32
    // extent. Multiplication by at most 1024 fits comfortably in i64.
    fn floor(self, coordinate: i64) -> i64 {
        (coordinate * i64::from(self.numerator)).div_euclid(i64::from(self.denominator))
    }

    fn ceil(self, coordinate: i64) -> i64 {
        -self.floor(-coordinate)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Extent {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Point {
    pub x: u32,
    pub y: u32,
}

impl Extent {
    fn contains(self, point: Point) -> bool {
        point.x < self.width && point.y < self.height
    }
}

/// A uniform nearest-neighbor fit with an exact destination width. Height is
/// rounded down. Painting and input use the same floor-sampled source cells.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WidthFit {
    source: Extent,
    destination: Extent,
}

impl WidthFit {
    pub fn new(source: Extent, width: u32) -> Option<Self> {
        let height =
            (u64::from(source.height) * u64::from(width)).checked_div(u64::from(source.width))?;
        let height = u32::try_from(height).ok()?;
        (height != 0).then_some(Self {
            source,
            destination: Extent { width, height },
        })
    }

    pub const fn destination(self) -> Extent {
        self.destination
    }

    pub fn sample(self, destination: Point) -> Option<Point> {
        self.destination.contains(destination).then(|| Point {
            x: self.source_coordinate(destination.x),
            y: self.source_coordinate(destination.y),
        })
    }

    fn source_coordinate(self, coordinate: u32) -> u32 {
        (u64::from(coordinate) * u64::from(self.source.width) / u64::from(self.destination.width))
            as u32
    }
}

impl SurfaceMut<'_> {
    /// Replace a destination region with fitted samples from a source region.
    /// Both regions must fit before any bytes are changed. Channel order is
    /// converted when necessary and alpha bytes are copied without blending.
    pub fn copy_width_fit(
        &mut self,
        source: Surface<'_>,
        source_origin: Point,
        destination_origin: Point,
        fit: WidthFit,
    ) -> Result<(), ScaleError> {
        let fits = |origin: Point, region: Extent, width: u32, height: u32| {
            origin.x <= width
                && region.width <= width - origin.x
                && origin.y <= height
                && region.height <= height - origin.y
        };
        if !fits(
            source_origin,
            fit.source,
            source.layout.width,
            source.layout.height,
        ) || !fits(
            destination_origin,
            fit.destination,
            self.layout.width,
            self.layout.height,
        ) {
            return Err(ScaleError::RasterBounds);
        }
        let source_width = u64::from(fit.source.width);
        let width = u64::from(fit.destination.width);
        let advance = (source_width / width) as usize;
        let remainder = source_width % width;
        let swap_channels = self.layout.format != source.layout.format;
        for y in 0..fit.destination.height {
            let source_y = source_origin.y + fit.source_coordinate(y);
            let src = source
                .layout
                .offset(source_origin.x as usize, source_y as usize);
            let dst = self.layout.offset(
                destination_origin.x as usize,
                (destination_origin.y + y) as usize,
            );
            let src_pixels = source.bytes[src..src + fit.source.width as usize * PIXEL_BYTES]
                .as_chunks::<4>()
                .0;
            let dst_pixels = self.bytes[dst..dst + fit.destination.width as usize * PIXEL_BYTES]
                .as_chunks_mut::<4>()
                .0;
            let mut column = 0;
            let mut phase = 0;
            for pixel in dst_pixels {
                *pixel = src_pixels[column];
                if swap_channels {
                    pixel.swap(0, 2);
                }
                // Advance across floor-sampled columns without dividing per pixel.
                column += advance;
                phase += remainder;
                if phase >= width {
                    phase -= width;
                    column += 1;
                }
            }
        }
        Ok(())
    }
}

/// Transforms coordinates relative to one output. Layout and input callers
/// select the output and translate global coordinates to its local origin.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OutputScale {
    scale: Scale,
    physical: Extent,
    logical: Extent,
}

impl OutputScale {
    pub fn new(physical: Extent, scale: Scale) -> Result<Self, ScaleError> {
        if physical.width == 0 || physical.height == 0 {
            return Err(ScaleError::EmptyOutput);
        }
        let inverse = scale.inverse();
        let logical = Extent {
            width: u32::try_from(inverse.ceil(i64::from(physical.width)))
                .map_err(|_| ScaleError::LogicalExtent)?,
            height: u32::try_from(inverse.ceil(i64::from(physical.height)))
                .map_err(|_| ScaleError::LogicalExtent)?,
        };
        Ok(Self {
            scale,
            physical,
            logical,
        })
    }

    /// Partial logical units at the far edge count toward the extent.
    pub const fn logical_extent(self) -> Extent {
        self.logical
    }

    /// Map a physical sample to a logical hit-test point by flooring both axes.
    pub fn logical_point(self, physical: Point) -> Option<Point> {
        self.physical
            .contains(physical)
            .then(|| map_point(physical, self.scale.inverse()))
    }

    /// Map a logical point by flooring both axes. Fractional transforms are
    /// lossy and this direction is not an inverse of logical hit testing.
    pub fn physical_point(self, logical: Point) -> Option<Point> {
        self.logical
            .contains(logical)
            .then(|| map_point(logical, self.scale))
    }

    /// Round outward and clip to the output. Use for repaint coverage, since
    /// adjacent logical rectangles may cover the same physical pixel.
    pub fn physical_damage(self, logical: Rect) -> Option<Coverage> {
        project_rect(logical, self.scale, self.logical, self.physical)
    }

    /// Expand physical damage to the logical cells it may touch.
    pub fn logical_damage(self, physical: Rect) -> Option<Coverage> {
        project_rect(physical, self.scale.inverse(), self.physical, self.logical)
    }
}

fn map_point(point: Point, scale: Scale) -> Point {
    // The caller bounds the input by an output extent. The floored result
    // therefore fits the checked destination extent when converting either way.
    Point {
        x: scale.floor(i64::from(point.x)) as u32,
        y: scale.floor(i64::from(point.y)) as u32,
    }
}

fn project_rect(rect: Rect, scale: Scale, source: Extent, target: Extent) -> Option<Coverage> {
    let x = i64::from(rect.x);
    let y = i64::from(rect.y);
    let x_end = (x + i64::from(rect.width)).min(i64::from(source.width));
    let y_end = (y + i64::from(rect.height)).min(i64::from(source.height));
    let x = x.max(0);
    let y = y.max(0);
    if x >= x_end || y >= y_end {
        return None;
    }
    let left = scale.floor(x);
    let top = scale.floor(y);
    let right = scale.ceil(x_end).min(i64::from(target.width));
    let bottom = scale.ceil(y_end).min(i64::from(target.height));
    if left >= right || top >= bottom {
        return None;
    }
    Some(Coverage {
        x: left as u32,
        y: top as u32,
        width: (right - left) as u32,
        height: (bottom - top) as u32,
    })
}

#[cfg(test)]
mod tests;
