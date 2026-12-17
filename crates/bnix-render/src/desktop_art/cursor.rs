//! Original cursor silhouettes on the same 32-unit grid as the app artwork.

use super::{
    ArtError, Color, CursorArtwork, CursorStyle, GRID, Point, UNITS, circle, opaque, paint,
    polygon, rounded,
};
use crate::SurfaceMut;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CursorShape {
    Arrow,
    Text,
    Link,
    Move,
    ResizeHorizontal,
    ResizeVertical,
    ResizeDiagonalNwSe,
    ResizeDiagonalNeSw,
    NotAllowed,
}

impl CursorShape {
    const fn hotspot(self) -> (u32, u32) {
        match self {
            Self::Arrow => (3, 3),
            Self::Link => (13, 3),
            _ => (16, 16),
        }
    }
}

/// Composite the requested cursor and return its bitmap-local hotspot.
/// Callers select the shape from current input state and cache by size/style.
pub fn paint_cursor_shape(
    target: &mut SurfaceMut<'_>,
    shape: CursorShape,
    style: CursorStyle,
    origin: (i32, i32),
    size: u32,
) -> Result<CursorArtwork, ArtError> {
    paint(target, origin, size, |point| sample(shape, style, point))?;
    let (x, y) = shape.hotspot();
    Ok(CursorArtwork {
        size,
        hotspot: (x * size / UNITS as u32, y * size / UNITS as u32),
    })
}

fn sample(shape: CursorShape, style: CursorStyle, point: Point) -> Color {
    let light = [246, 247, 249];
    let dark = [14, 16, 19];
    let (face, edge) = match style {
        CursorStyle::Light => (light, dark),
        CursorStyle::Dark => (dark, light),
    };
    if covers(shape, point, true) {
        opaque(face)
    } else if covers(shape, point, false) {
        opaque(edge)
    } else {
        [0; 4]
    }
}

fn covers(shape: CursorShape, point: Point, inner: bool) -> bool {
    let (x, y) = point;
    match shape {
        CursorShape::Arrow => arrow(point, inner),
        CursorShape::Text => text(point, inner),
        CursorShape::Link => link(point, inner),
        CursorShape::Move => resize_axis(point, inner) || resize_axis((y, x), inner),
        CursorShape::ResizeHorizontal => resize_axis(point, inner),
        CursorShape::ResizeVertical => resize_axis((y, x), inner),
        CursorShape::ResizeDiagonalNwSe => resize_diagonal(point, inner),
        CursorShape::ResizeDiagonalNeSw => resize_diagonal((UNITS * GRID - x, y), inner),
        CursorShape::NotAllowed => not_allowed(point, inner),
    }
}

fn arrow(p: Point, inner: bool) -> bool {
    const BODY: &[Point] = &[
        (6, 6),
        (21, 19),
        (13, 19),
        (17, 27),
        (16, 28),
        (11, 20),
        (7, 24),
    ];
    const OUTLINE: &[Point] = &[
        (3, 3),
        (5, 2),
        (24, 18),
        (25, 21),
        (16, 22),
        (20, 28),
        (18, 30),
        (15, 30),
        (11, 23),
        (6, 27),
        (4, 26),
    ];
    polygon(p, if inner { BODY } else { OUTLINE })
}

fn text(p: Point, inner: bool) -> bool {
    let strokes = if inner {
        [(10, 4, 22, 8), (14, 6, 18, 26), (10, 24, 22, 28)]
    } else {
        [(8, 3, 24, 9), (12, 7, 20, 25), (8, 23, 24, 29)]
    };
    strokes.into_iter().any(|stroke| rounded(p, stroke, 1))
}

fn link(p: Point, inner: bool) -> bool {
    // Upright index, staggered folded fingers, and a curved thumb silhouette.
    const OUTLINE: &[Point] = &[
        (10, 5),
        (12, 3),
        (15, 3),
        (17, 5),
        (17, 12),
        (20, 11),
        (22, 14),
        (25, 14),
        (27, 17),
        (26, 23),
        (22, 29),
        (12, 29),
        (10, 25),
        (5, 20),
        (4, 17),
        (6, 15),
        (9, 16),
        (10, 18),
    ];
    const FACE: &[Point] = &[
        (12, 6),
        (13, 5),
        (14, 5),
        (15, 6),
        (15, 16),
        (19, 13),
        (20, 17),
        (24, 16),
        (25, 18),
        (24, 22),
        (21, 27),
        (13, 27),
        (12, 24),
        (7, 19),
        (6, 17),
        (8, 18),
        (12, 22),
    ];
    polygon(p, if inner { FACE } else { OUTLINE })
}

fn resize_axis(p: Point, inner: bool) -> bool {
    const OUTLINE: &[Point] = &[
        (2, 16),
        (11, 6),
        (11, 12),
        (21, 12),
        (21, 6),
        (30, 16),
        (21, 26),
        (21, 20),
        (11, 20),
        (11, 26),
    ];
    const FACE: &[Point] = &[
        (5, 16),
        (9, 11),
        (9, 14),
        (23, 14),
        (23, 11),
        (27, 16),
        (23, 21),
        (23, 18),
        (9, 18),
        (9, 21),
    ];
    polygon(p, if inner { FACE } else { OUTLINE })
}

fn resize_diagonal(p: Point, inner: bool) -> bool {
    const OUTLINE: &[Point] = &[
        (4, 4),
        (15, 4),
        (15, 9),
        (11, 9),
        (23, 21),
        (23, 17),
        (28, 17),
        (28, 28),
        (17, 28),
        (17, 23),
        (21, 23),
        (9, 11),
        (9, 15),
        (4, 15),
    ];
    const FACE: &[Point] = &[
        (6, 6),
        (13, 6),
        (13, 7),
        (9, 7),
        (25, 23),
        (25, 19),
        (26, 19),
        (26, 26),
        (19, 26),
        (19, 25),
        (23, 25),
        (7, 9),
        (7, 13),
        (6, 13),
    ];
    polygon(p, if inner { FACE } else { OUTLINE })
}

fn not_allowed(p: Point, inner: bool) -> bool {
    let (radius, hole, stroke) = if inner { (11, 8, 2) } else { (12, 7, 4) };
    circle(p, (16, 16), radius) && (!circle(p, (16, 16), hole) || (p.0 - p.1).abs() < stroke * GRID)
}
