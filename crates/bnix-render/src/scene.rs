//! Portable software scene repaint using compositor order and output damage.

use crate::{
    Coverage, Layout, PIXEL_BYTES, Rect, Surface, SurfaceMut,
    presentation::{OutputBuffer, OutputError},
    window_stack::{MAX_WINDOWS, WindowId, WindowStack},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SceneError {
    OutputGeometry,
    TooManyLayers,
    UnknownLayer(WindowId),
    DuplicateLayer(WindowId),
    MissingLayer(WindowId),
    LayerGeometry(WindowId),
    CursorFrame,
    Presentation(OutputError),
}

/// One immutable, compositor-owned window frame.
pub struct Layer<'a> {
    pub window: WindowId,
    pub surface: Surface<'a>,
}

pub const MAX_CURSOR_EDGE: u32 = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CursorError {
    Size,
    Hotspot,
    Coordinate,
}

/// Geometry of a compositor-owned software cursor in physical output pixels.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Cursor {
    bounds: Rect,
}

impl Cursor {
    pub fn new(
        position: (i32, i32),
        hotspot: (u32, u32),
        size: (u32, u32),
    ) -> Result<Self, CursorError> {
        let (width, height) = size;
        if !(1..=MAX_CURSOR_EDGE).contains(&width) || !(1..=MAX_CURSOR_EDGE).contains(&height) {
            return Err(CursorError::Size);
        }
        if hotspot.0 >= width || hotspot.1 >= height {
            return Err(CursorError::Hotspot);
        }
        let x = position
            .0
            .checked_sub(hotspot.0 as i32)
            .ok_or(CursorError::Coordinate)?;
        let y = position
            .1
            .checked_sub(hotspot.1 as i32)
            .ok_or(CursorError::Coordinate)?;
        Ok(Self {
            bounds: Rect {
                x,
                y,
                width,
                height,
            },
        })
    }
}

pub struct Scene {
    stack: WindowStack,
    background: [u8; 3],
    cursor: Option<Cursor>,
}

impl Scene {
    pub fn new(output: Layout, background: [u8; 3]) -> Result<Self, SceneError> {
        if output.width > i32::MAX as u32 || output.height > i32::MAX as u32 {
            return Err(SceneError::OutputGeometry);
        }
        let mut scene = Self {
            stack: WindowStack::new(output),
            background,
            cursor: None,
        };
        scene.invalidate_output();
        Ok(scene)
    }

    pub fn windows(&mut self) -> &mut WindowStack {
        &mut self.stack
    }

    /// Use when the output contents have been discarded or replaced.
    pub fn invalidate_output(&mut self) {
        self.stack.invalidate_output();
    }

    pub fn set_background(&mut self, background: [u8; 3]) {
        if self.background != background {
            self.background = background;
            self.invalidate_output();
        }
    }

    /// Replace, move or hide the cursor. Reapplying the same geometry
    /// invalidates it when its pixels change without a move.
    pub fn set_cursor(&mut self, cursor: Option<Cursor>) {
        for old_or_new in [self.cursor, cursor].into_iter().flatten() {
            self.stack.invalidate_rect(old_or_new.bounds);
        }
        self.cursor = cursor;
    }

    /// Rebuild dirty regions from the opaque background and the complete
    /// visible scene, then convert them to the persistent output buffer.
    /// Invalid frame sets or output dimensions leave both buffers and damage
    /// untouched. Keep the output until the next repaint or invalidate it.
    pub fn repaint(
        &mut self,
        layers: &[Layer<'_>],
        scratch: &mut SurfaceMut<'_>,
        output: &mut OutputBuffer<'_>,
    ) -> Result<(), SceneError> {
        self.repaint_with_cursor(layers, None, scratch, output)
    }

    /// Repaint with the matching cursor bitmap, if a cursor is visible.
    /// The software cursor is blended last and is excluded from hit testing.
    pub fn repaint_with_cursor(
        &mut self,
        layers: &[Layer<'_>],
        cursor_frame: Option<Surface<'_>>,
        scratch: &mut SurfaceMut<'_>,
        output: &mut OutputBuffer<'_>,
    ) -> Result<(), SceneError> {
        let cursor = match (self.cursor, cursor_frame) {
            (None, None) => None,
            (Some(cursor), Some(frame))
                if (cursor.bounds.width, cursor.bounds.height)
                    == (frame.layout.width, frame.layout.height) =>
            {
                Some((cursor.bounds, frame))
            }
            _ => return Err(SceneError::CursorFrame),
        };
        let output_extent = self.stack.output_extent();
        if output_extent != (scratch.layout.width, scratch.layout.height)
            || output_extent != output.extent()
        {
            return Err(SceneError::OutputGeometry);
        }
        let windows = self.stack.windows();
        if layers.len() > MAX_WINDOWS {
            return Err(SceneError::TooManyLayers);
        }
        let mut by_order = [None; MAX_WINDOWS];
        for layer in layers {
            let index = windows
                .iter()
                .position(|window| window.id == layer.window)
                .ok_or(SceneError::UnknownLayer(layer.window))?;
            if by_order[index].is_some() {
                return Err(SceneError::DuplicateLayer(layer.window));
            }
            let bounds = windows[index].bounds;
            if (bounds.width, bounds.height)
                != (layer.surface.layout.width, layer.surface.layout.height)
            {
                return Err(SceneError::LayerGeometry(layer.window));
            }
            by_order[index] = Some(&layer.surface);
        }
        let ordered = windows.iter().zip(by_order);
        for (window, frame) in ordered.clone() {
            if window.visible && frame.is_none() {
                return Err(SceneError::MissingLayer(window.id));
            }
        }

        for &damage in self.stack.damage() {
            fill(scratch, damage, self.background);
            let clip = Rect {
                x: damage.x as i32,
                y: damage.y as i32,
                width: damage.width,
                height: damage.height,
            };
            for (window, frame) in ordered.clone() {
                if window.visible {
                    let frame = *frame.expect("visible layer belongs to the verified frame set");
                    scratch.composite_over(frame, window.bounds.x, window.bounds.y, clip);
                }
            }
            if let Some((bounds, cursor)) = cursor {
                scratch.composite_over(cursor, bounds.x, bounds.y, clip);
            }
            let composed = Surface {
                layout: scratch.layout,
                bytes: scratch.bytes,
            };
            output
                .present(&composed, damage, self.background)
                .map_err(SceneError::Presentation)?;
        }
        self.stack.clear_damage();
        Ok(())
    }
}

fn fill(surface: &mut SurfaceMut<'_>, coverage: Coverage, background: [u8; 3]) {
    let [r, g, b] = background;
    let encoded = surface.layout.format.rgba([r, g, b, 255]);
    for y in coverage.y as usize..(coverage.y + coverage.height) as usize {
        let start = surface.layout.offset(coverage.x as usize, y);
        let end = start + coverage.width as usize * PIXEL_BYTES;
        for pixel in surface.bytes[start..end].as_chunks_mut::<PIXEL_BYTES>().0 {
            *pixel = encoded;
        }
    }
}

#[cfg(test)]
mod tests;
