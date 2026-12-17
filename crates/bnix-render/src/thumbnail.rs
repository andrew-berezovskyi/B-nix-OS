//! Bounded workspace thumbnail painting from live compositor-owned frames.

use crate::{
    Coverage, PIXEL_BYTES, Rect, Surface, SurfaceMut, blend_over,
    scale::{Extent, Point, WidthFit},
    window_stack::{WindowId, WindowStack},
    workspace::{WorkspaceId, Workspaces},
};

pub const MAX_TILE_EDGE: u32 = 320;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Extent,
    Coordinate,
}

/// The trusted session policy grants previews only for eligible content.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Access {
    Allowed,
    PrivateOrForeign,
    Locked,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Paint {
    /// Clipped tile damage, including the opaque area behind the thumbnail.
    pub damage: Coverage,
    pub has_frame: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Tile {
    workspace: WorkspaceId,
    window: WindowId,
    bounds: Rect,
    background: [u8; 3],
}

impl Tile {
    pub fn new(
        workspace: WorkspaceId,
        window: WindowId,
        bounds: Rect,
        background: [u8; 3],
    ) -> Result<Self, Error> {
        if !(1..=MAX_TILE_EDGE).contains(&bounds.width)
            || !(1..=MAX_TILE_EDGE).contains(&bounds.height)
        {
            return Err(Error::Extent);
        }
        if bounds.x.checked_add(bounds.width as i32).is_none()
            || bounds.y.checked_add(bounds.height as i32).is_none()
        {
            return Err(Error::Coordinate);
        }
        Ok(Self {
            workspace,
            window,
            bounds,
            background,
        })
    }

    /// Repaint the clipped tile from scratch. A denied, hidden, stale or
    /// unavailable frame leaves only the opaque placeholder color.
    ///
    /// The caller pairs this tile with the same session's window stack and
    /// workspace model. The provider must return the exact current immutable
    /// attachment generation for the requested window in that session. No
    /// frame lookup occurs before authorization, membership and clip checks.
    /// To remove or relocate a tile, invalidate its previous bounds too.
    pub fn paint<'frame>(
        self,
        target: &mut SurfaceMut<'_>,
        workspaces: &Workspaces,
        stack: &WindowStack,
        access: Access,
        clip: Rect,
        current_frame: impl FnOnce(WindowId) -> Option<Surface<'frame>>,
    ) -> Option<Paint> {
        let damage = target.clipped(self.bounds, clip)?;
        let sampled = if access == Access::Allowed {
            workspaces
                .overview(stack, self.workspace)
                .ok()
                .and_then(|mut members| {
                    let window =
                        members.find(|member| member.id == self.window && member.visible)?;
                    let source_extent = Extent {
                        width: window.bounds.width,
                        height: window.bounds.height,
                    };
                    let (fit, bounds) = self.fit(source_extent)?;
                    let area = target.clipped(bounds, clip)?;
                    let frame = current_frame(window.id)?;
                    (frame.layout.width == source_extent.width
                        && frame.layout.height == source_extent.height)
                        .then_some((frame, fit, bounds, area))
                })
        } else {
            None
        };
        target.fill_rounded(self.bounds, 0, self.background, clip);
        if let Some((frame, fit, bounds, area)) = sampled {
            blend_fitted(target, frame, fit, bounds, area);
        }
        Some(Paint {
            damage,
            has_frame: sampled.is_some(),
        })
    }

    fn fit(self, source: Extent) -> Option<(WidthFit, Rect)> {
        let height_limited_width =
            u64::from(self.bounds.height) * u64::from(source.width) / u64::from(source.height);
        let width = height_limited_width.min(u64::from(self.bounds.width.min(source.width))) as u32;
        let fit = WidthFit::new(source, width)?;
        let destination = fit.destination();
        Some((
            fit,
            Rect {
                x: self.bounds.x + ((self.bounds.width - destination.width) / 2) as i32,
                y: self.bounds.y + ((self.bounds.height - destination.height) / 2) as i32,
                width: destination.width,
                height: destination.height,
            },
        ))
    }
}

fn blend_fitted(
    target: &mut SurfaceMut<'_>,
    frame: Surface<'_>,
    fit: WidthFit,
    bounds: Rect,
    area: Coverage,
) {
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            let local = Point {
                x: (i64::from(x) - i64::from(bounds.x)) as u32,
                y: (i64::from(y) - i64::from(bounds.y)) as u32,
            };
            let point = fit.sample(local).expect("within the clipped fitted extent");
            let offset = frame.layout.offset(point.x as usize, point.y as usize);
            let pixel = frame.bytes[offset..offset + PIXEL_BYTES]
                .try_into()
                .expect("checked frame pixel");
            let rgba = frame.layout.format.rgba(pixel);
            let offset = target.layout.offset(x as usize, y as usize);
            let target_pixel = (&mut target.bytes[offset..offset + PIXEL_BYTES])
                .try_into()
                .expect("checked target pixel");
            blend_over(target.layout.format, rgba, target_pixel);
        }
    }
}

#[cfg(test)]
mod tests;
