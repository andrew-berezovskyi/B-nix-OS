//! Scalar composition for software-owned pixel buffers.
#![no_std]
#![forbid(unsafe_code)]

pub mod animation;
pub mod boot_contour;
pub mod damage;
pub mod desktop_art;
pub mod dock;
pub mod effects;
pub mod launcher;
pub mod notifications;
pub mod presentation;
pub mod scale;
pub mod scene;
pub mod shell_layout;
pub mod thumbnail;
pub mod window_chrome;
pub mod window_stack;
pub mod workspace;

const PIXEL_BYTES: usize = 4;

/// Byte order in memory. Both formats store 8-bit premultiplied color.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PixelFormat {
    Rgba8888,
    Bgra8888,
}

impl PixelFormat {
    fn rgba(self, mut bytes: [u8; 4]) -> [u8; 4] {
        if self == Self::Bgra8888 {
            bytes.swap(0, 2);
        }
        bytes
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LayoutError {
    Empty,
    Stride,
    Overflow,
    ShortBuffer,
}

/// A non-owning buffer layout for 32-bit pixels. Stride is measured in bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Layout {
    width: u32,
    height: u32,
    stride: usize,
    required_bytes: usize,
    format: PixelFormat,
}

impl Layout {
    pub fn new(
        width: u32,
        height: u32,
        stride: usize,
        format: PixelFormat,
    ) -> Result<Self, LayoutError> {
        let required_bytes = visible_bytes(width, height, stride)?;
        Ok(Self {
            width,
            height,
            stride,
            required_bytes,
            format,
        })
    }

    /// Visible pixels must fit. Padding after the last row is optional.
    pub const fn required_bytes(self) -> usize {
        self.required_bytes
    }

    fn offset(self, x: usize, y: usize) -> usize {
        y * self.stride + x * PIXEL_BYTES
    }
}

fn visible_bytes(width: u32, height: u32, stride: usize) -> Result<usize, LayoutError> {
    if width == 0 || height == 0 {
        return Err(LayoutError::Empty);
    }
    let row_bytes = (width as usize)
        .checked_mul(PIXEL_BYTES)
        .ok_or(LayoutError::Overflow)?;
    if stride < row_bytes {
        return Err(LayoutError::Stride);
    }
    (height as usize - 1)
        .checked_mul(stride)
        .and_then(|bytes| bytes.checked_add(row_bytes))
        .ok_or(LayoutError::Overflow)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Actual destination bounds covered by the clipped source.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Coverage {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy)]
pub struct Surface<'a> {
    layout: Layout,
    bytes: &'a [u8],
}

impl<'a> Surface<'a> {
    pub fn new(layout: Layout, bytes: &'a [u8]) -> Result<Self, LayoutError> {
        let bytes = bytes
            .get(..layout.required_bytes())
            .ok_or(LayoutError::ShortBuffer)?;
        Ok(Self { layout, bytes })
    }
}

pub struct SurfaceMut<'a> {
    layout: Layout,
    bytes: &'a mut [u8],
}

impl<'a> SurfaceMut<'a> {
    pub fn new(layout: Layout, bytes: &'a mut [u8]) -> Result<Self, LayoutError> {
        let bytes = bytes
            .get_mut(..layout.required_bytes())
            .ok_or(LayoutError::ShortBuffer)?;
        Ok(Self { layout, bytes })
    }

    /// Paint an opaque rounded rectangle in surface pixels. The radius
    /// clamps to half the shorter side. Corners use binary pixel coverage.
    pub fn fill_rounded(&mut self, rect: Rect, radius: u32, rgb: [u8; 3], clip: Rect) {
        let x = i64::from(rect.x);
        let y = i64::from(rect.y);
        let width = i64::from(rect.width);
        let height = i64::from(rect.height);
        let left = x.max(i64::from(clip.x)).max(0);
        let top = y.max(i64::from(clip.y)).max(0);
        let right = (x + width)
            .min(i64::from(clip.x) + i64::from(clip.width))
            .min(i64::from(self.layout.width));
        let bottom = (y + height)
            .min(i64::from(clip.y) + i64::from(clip.height))
            .min(i64::from(self.layout.height));
        if left >= right || top >= bottom {
            return;
        }
        let radius = i64::from(radius).min(width.min(height) / 2);
        let pixel = self.layout.format.rgba([rgb[0], rgb[1], rgb[2], 255]);
        for row in top..bottom {
            let near_y = (row - y).min(y + height - 1 - row);
            for column in left..right {
                let near_x = (column - x).min(x + width - 1 - column);
                if near_x < radius && near_y < radius {
                    let dx = i128::from(2 * (radius - near_x) - 1);
                    let dy = i128::from(2 * (radius - near_y) - 1);
                    let diameter = i128::from(2 * radius);
                    if dx * dx + dy * dy > diameter * diameter {
                        continue;
                    }
                }
                let offset = self.layout.offset(column as usize, row as usize);
                self.bytes[offset..offset + PIXEL_BYTES].copy_from_slice(&pixel);
            }
        }
    }

    /// Composite source-over at the given signed position, clipped to the
    /// destination and the supplied rectangle. Returns the processed bounds.
    ///
    /// Alpha math is integer and operates on stored samples without color
    /// space conversion. Channels outside the premultiplied range are clamped
    /// when read. A fully transparent source leaves destination bytes alone.
    pub fn composite_over(
        &mut self,
        source: Surface<'_>,
        x: i32,
        y: i32,
        clip: Rect,
    ) -> Option<Coverage> {
        let covered = self.clipped(
            Rect {
                x,
                y,
                width: source.layout.width,
                height: source.layout.height,
            },
            clip,
        )?;
        let row_bytes = covered.width as usize * PIXEL_BYTES;
        let source_x = (i64::from(covered.x) - i64::from(x)) as usize;
        for row in covered.y..covered.y + covered.height {
            let src = source
                .layout
                .offset(source_x, (i64::from(row) - i64::from(y)) as usize);
            let dst = self.layout.offset(covered.x as usize, row as usize);
            let src_pixels = source.bytes[src..src + row_bytes].as_chunks::<4>().0;
            let dst_pixels = self.bytes[dst..dst + row_bytes].as_chunks_mut::<4>().0;

            for (&src, dst) in src_pixels.iter().zip(dst_pixels) {
                if src[3] == 0 {
                    continue;
                }
                let src = source.layout.format.rgba(src);
                blend_over(self.layout.format, src, dst);
            }
        }
        Some(covered)
    }

    /// Composite an opaque RGB color through a tightly packed 8-bit coverage
    /// mask. `bounds` describes the whole mask before clipping. Validation
    /// happens before any destination write. No temporary RGBA surface is needed.
    pub fn composite_mask(
        &mut self,
        mask: &[u8],
        bounds: Rect,
        color: [u8; 3],
        clip: Rect,
    ) -> Result<Option<Coverage>, LayoutError> {
        if bounds.width == 0 || bounds.height == 0 {
            return Err(LayoutError::Empty);
        }
        let stride = bounds.width as usize;
        let required = stride
            .checked_mul(bounds.height as usize)
            .ok_or(LayoutError::Overflow)?;
        if mask.len() < required {
            return Err(LayoutError::ShortBuffer);
        }
        let Some(covered) = self.clipped(bounds, clip) else {
            return Ok(None);
        };
        let width = covered.width as usize;
        let source_x = (i64::from(covered.x) - i64::from(bounds.x)) as usize;
        let opaque = self.layout.format.rgba([color[0], color[1], color[2], 255]);
        for row in covered.y..covered.y + covered.height {
            let source_y = (i64::from(row) - i64::from(bounds.y)) as usize;
            let src = source_y * stride + source_x;
            let dst = self.layout.offset(covered.x as usize, row as usize);
            let pixels = self.bytes[dst..dst + width * PIXEL_BYTES]
                .as_chunks_mut::<4>()
                .0;
            for (&alpha, pixel) in mask[src..src + width].iter().zip(pixels) {
                match alpha {
                    0 => (),
                    255 => *pixel = opaque,
                    _ => {
                        let destination_alpha = pixel[3];
                        for channel in 0..3 {
                            let source =
                                ((u16::from(opaque[channel]) * u16::from(alpha) + 127) / 255) as u8;
                            pixel[channel] =
                                blend_sample(source, pixel[channel].min(destination_alpha), alpha);
                        }
                        pixel[3] = blend_sample(alpha, destination_alpha, alpha);
                    }
                }
            }
        }
        Ok(Some(covered))
    }

    fn clipped(&self, bounds: Rect, clip: Rect) -> Option<Coverage> {
        let x = i64::from(bounds.x);
        let y = i64::from(bounds.y);
        let left = x.max(i64::from(clip.x)).max(0);
        let top = y.max(i64::from(clip.y)).max(0);
        let right = (x + i64::from(bounds.width))
            .min(i64::from(clip.x) + i64::from(clip.width))
            .min(i64::from(self.layout.width));
        let bottom = (y + i64::from(bounds.height))
            .min(i64::from(clip.y) + i64::from(clip.height))
            .min(i64::from(self.layout.height));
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
}

fn blend_over(format: PixelFormat, source: [u8; 4], dest: &mut [u8; 4]) {
    let old = format.rgba(*dest);
    let alpha = source[3];
    let out = core::array::from_fn(|channel| {
        blend_sample(source[channel].min(alpha), old[channel].min(old[3]), alpha)
    });
    *dest = format.rgba(out);
}

fn blend_sample(source: u8, destination: u8, alpha: u8) -> u8 {
    let inverse_alpha = 255 - u16::from(alpha);
    (u16::from(source) + (u16::from(destination) * inverse_alpha + 127) / 255) as u8
}

#[cfg(test)]
mod tests;
