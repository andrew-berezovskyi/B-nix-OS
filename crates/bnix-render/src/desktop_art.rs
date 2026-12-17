//! Original B-nix Sculpted app glyphs and pointer artwork.
//!
//! Shapes are defined on a common 32-unit square. A fixed 4×4 sample grid
//! gives small-size edge coverage without external asset decoders.

use crate::{PIXEL_BYTES, SurfaceMut, blend_sample};

pub const MIN_ART_EDGE: u32 = 16;
pub const MAX_ART_EDGE: u32 = 128;
const GRID: i32 = 16;
const UNITS: i32 = 32;
const SAMPLES_PER_AXIS: u32 = 4;
const SAMPLES: u32 = SAMPLES_PER_AXIS * SAMPLES_PER_AXIS;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Icon {
    Files,
    Terminal,
    Settings,
    Store,
    Calculator,
    Editor,
    Monitor,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CursorStyle {
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArtError {
    Size,
}

/// Cursor metadata is local to its square bitmap, independently of clipping.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CursorArtwork {
    pub size: u32,
    pub hotspot: (u32, u32),
}

/// Composite an original app object at the given signed output origin.
pub fn paint_icon(
    target: &mut SurfaceMut<'_>,
    icon: Icon,
    origin: (i32, i32),
    size: u32,
) -> Result<(), ArtError> {
    paint(target, origin, size, |point| icon_sample(icon, point))
}

/// Composite an original high-contrast arrow and return its bitmap hotspot.
pub fn paint_cursor(
    target: &mut SurfaceMut<'_>,
    style: CursorStyle,
    origin: (i32, i32),
    size: u32,
) -> Result<CursorArtwork, ArtError> {
    paint(target, origin, size, |point| cursor_sample(style, point))?;
    let tip = 3 * size / UNITS as u32;
    Ok(CursorArtwork {
        size,
        hotspot: (tip, tip),
    })
}

type Point = (i32, i32);
type Color = [u8; 4];

fn opaque(rgb: [u8; 3]) -> Color {
    [rgb[0], rgb[1], rgb[2], 255]
}

fn material(p: Point, top: i32, bottom: i32, light: [u8; 3], dark: [u8; 3]) -> Color {
    let span = GRID * (bottom - top);
    let t = (p.1 - GRID * top).clamp(0, span);
    opaque(core::array::from_fn(|i| {
        ((i32::from(light[i]) * (span - t) + i32::from(dark[i]) * t + span / 2) / span) as u8
    }))
}

fn icon_sample(icon: Icon, p: Point) -> Color {
    match icon {
        Icon::Files => files(p),
        Icon::Terminal => terminal(p),
        Icon::Settings => settings(p),
        Icon::Store => store(p),
        Icon::Calculator => calculator(p),
        Icon::Editor => editor(p),
        Icon::Monitor => monitor(p),
    }
}

fn files(p: Point) -> Color {
    if polygon(p, &[(5, 14), (26, 12), (28, 15), (25, 26), (7, 26)]) {
        material(p, 12, 26, [239, 244, 245], [131, 153, 157])
    } else if polygon(
        p,
        &[
            (4, 9),
            (7, 6),
            (15, 6),
            (18, 9),
            (26, 9),
            (28, 12),
            (26, 22),
            (5, 24),
        ],
    ) {
        material(p, 6, 24, [159, 182, 187], [73, 96, 104])
    } else {
        shadow(p, (6, 23, 27, 28))
    }
}

fn terminal(p: Point) -> Color {
    if polygon(
        p,
        &[(9, 11), (12, 11), (17, 15), (12, 20), (9, 20), (14, 15)],
    ) {
        opaque([197, 222, 181])
    } else if rounded(p, (17, 18, 23, 20), 1) {
        opaque([166, 193, 169])
    } else if rounded(p, (5, 8, 27, 23), 2) {
        material(p, 8, 23, [46, 55, 62], [14, 19, 24])
    } else if rounded(p, (3, 6, 29, 26), 4) {
        material(p, 6, 26, [170, 184, 188], [62, 77, 85])
    } else {
        shadow(p, (5, 23, 28, 28))
    }
}

fn settings(p: Point) -> Color {
    if circle(p, (16, 16), 4) {
        material(p, 12, 20, [172, 195, 170], [65, 92, 78])
    } else if circle(p, (16, 16), 7) {
        material(p, 9, 23, [66, 86, 91], [149, 167, 173])
    } else if polygon(
        p,
        &[
            (13, 3),
            (19, 3),
            (20, 7),
            (23, 9),
            (26, 7),
            (29, 12),
            (26, 15),
            (26, 18),
            (29, 20),
            (26, 25),
            (22, 24),
            (20, 26),
            (19, 29),
            (13, 29),
            (12, 26),
            (10, 24),
            (6, 25),
            (3, 20),
            (6, 18),
            (6, 15),
            (3, 12),
            (6, 7),
            (9, 9),
            (12, 7),
        ],
    ) {
        material(p, 3, 29, [229, 237, 239], [105, 125, 133])
    } else {
        shadow(p, (6, 25, 27, 31))
    }
}

fn store(p: Point) -> Color {
    if rounded(p, (12, 16, 20, 23), 2) {
        material(p, 16, 23, [232, 240, 224], [169, 192, 159])
    } else if polygon(
        p,
        &[(7, 10), (25, 10), (27, 25), (24, 28), (8, 28), (5, 25)],
    ) {
        material(p, 10, 28, [181, 203, 174], [75, 105, 88])
    } else if circle(p, (16, 10), 6) && !circle(p, (16, 10), 4) {
        material(p, 4, 12, [203, 215, 211], [98, 124, 119])
    } else {
        shadow(p, (6, 25, 27, 30))
    }
}

fn calculator(p: Point) -> Color {
    // The long sage key is a separate face and stays visible at Dock size.
    const KEYS: &[(i32, i32, i32, i32)] = &[
        (9, 13, 12, 16),
        (14, 13, 17, 16),
        (19, 13, 22, 16),
        (9, 18, 12, 21),
        (14, 18, 17, 21),
        (9, 23, 12, 26),
        (14, 23, 17, 26),
    ];
    if rounded(p, (9, 6, 23, 11), 1) {
        material(p, 6, 11, [219, 231, 211], [145, 169, 149])
    } else if rounded(p, (19, 18, 22, 26), 1) {
        material(p, 18, 26, [200, 213, 195], [128, 156, 135])
    } else if let Some(key) = KEYS.iter().find(|&&key| rounded(p, key, 1)) {
        material(p, key.1, key.3, [237, 241, 239], [161, 177, 179])
    } else if rounded(p, (7, 3, 25, 29), 4) {
        material(p, 3, 29, [82, 98, 105], [25, 33, 41])
    } else {
        shadow(p, (6, 25, 27, 31))
    }
}

fn editor(p: Point) -> Color {
    if polygon(p, &[(17, 25), (17, 20), (20, 23)]) {
        opaque([47, 61, 65])
    } else if polygon(p, &[(17, 20), (25, 11), (28, 11), (28, 15), (20, 23)]) {
        material(p, 11, 23, [145, 174, 152], [64, 101, 82])
    } else if polygon(p, &[(18, 3), (24, 9), (18, 9)]) {
        material(p, 3, 9, [169, 184, 185], [126, 145, 153])
    } else if [(10, 13, 21, 15), (10, 17, 17, 19), (10, 21, 14, 23)]
        .iter()
        .any(|&line| rounded(p, line, 1))
    {
        opaque([108, 129, 132])
    } else if polygon(
        p,
        &[
            (7, 4),
            (17, 4),
            (23, 10),
            (23, 25),
            (21, 27),
            (7, 27),
            (6, 25),
            (6, 6),
        ],
    ) {
        material(p, 4, 27, [247, 250, 248], [175, 193, 194])
    } else if polygon(
        p,
        &[
            (7, 3),
            (18, 3),
            (24, 9),
            (24, 26),
            (22, 28),
            (7, 28),
            (5, 26),
            (5, 5),
        ],
    ) {
        material(p, 3, 28, [154, 171, 174], [92, 111, 115])
    } else {
        shadow(p, (6, 25, 27, 31))
    }
}

fn monitor(p: Point) -> Color {
    const TRACE: &[Point] = &[
        (6, 14),
        (10, 14),
        (13, 9),
        (16, 15),
        (20, 14),
        (23, 10),
        (27, 10),
        (27, 12),
        (24, 12),
        (21, 16),
        (15, 17),
        (13, 13),
        (11, 16),
        (6, 16),
    ];
    if polygon(p, TRACE) {
        material(p, 9, 17, [217, 231, 208], [137, 179, 149])
    } else if rounded(p, (5, 6, 28, 19), 2) {
        material(p, 6, 19, [48, 67, 72], [19, 29, 38])
    } else if rounded(p, (3, 4, 30, 22), 4) {
        material(p, 4, 22, [191, 203, 205], [103, 126, 131])
    } else if rounded(p, (10, 25, 23, 28), 1) {
        material(p, 25, 28, [166, 187, 190], [92, 112, 119])
    } else if polygon(p, &[(14, 21), (19, 21), (20, 25), (13, 25)]) {
        material(p, 21, 25, [95, 112, 117], [156, 172, 178])
    } else {
        shadow(p, (8, 24, 26, 31))
    }
}

fn cursor_sample(style: CursorStyle, p: Point) -> Color {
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
    let light = [246, 247, 249];
    let dark = [14, 16, 19];
    let (face, edge) = match style {
        CursorStyle::Light => (light, dark),
        CursorStyle::Dark => (dark, light),
    };
    if polygon(p, BODY) {
        opaque(face)
    } else if polygon(p, OUTLINE) {
        opaque(edge)
    } else {
        [0; 4]
    }
}

fn shadow(p: Point, rect: (i32, i32, i32, i32)) -> Color {
    if rounded(p, rect, 2) {
        [11, 16, 20, 44]
    } else {
        [0; 4]
    }
}

fn circle(p: Point, center: Point, radius: i32) -> bool {
    let x = p.0 - center.0 * GRID;
    let y = p.1 - center.1 * GRID;
    x * x + y * y < (radius * GRID).pow(2)
}

fn rounded(p: Point, rect: (i32, i32, i32, i32), radius: i32) -> bool {
    let (left, top, right, bottom) = (rect.0 * GRID, rect.1 * GRID, rect.2 * GRID, rect.3 * GRID);
    if p.0 < left || p.0 >= right || p.1 < top || p.1 >= bottom {
        return false;
    }
    let r = radius * GRID;
    let x = p.0 - p.0.clamp(left + r, right - r);
    let y = p.1 - p.1.clamp(top + r, bottom - r);
    x * x + y * y <= r * r
}

fn polygon(p: Point, points: &[Point]) -> bool {
    let mut inside = false;
    let mut prior = points[points.len() - 1];
    for &next in points {
        let (x1, y1) = (prior.0 * GRID, prior.1 * GRID);
        let (x2, y2) = (next.0 * GRID, next.1 * GRID);
        if (y1 > p.1) != (y2 > p.1) {
            let a = (p.0 - x1) * (y2 - y1);
            let b = (p.1 - y1) * (x2 - x1);
            inside ^= if y2 > y1 { a < b } else { a > b };
        }
        prior = next;
    }
    inside
}

fn paint(
    target: &mut SurfaceMut<'_>,
    origin: (i32, i32),
    size: u32,
    sample: impl Fn(Point) -> Color,
) -> Result<(), ArtError> {
    if !(MIN_ART_EDGE..=MAX_ART_EDGE).contains(&size) {
        return Err(ArtError::Size);
    }
    let (ox, oy) = (i64::from(origin.0), i64::from(origin.1));
    let right = (ox + i64::from(size)).min(i64::from(target.layout.width));
    let bottom = (oy + i64::from(size)).min(i64::from(target.layout.height));
    for y in oy.max(0)..bottom {
        for x in ox.max(0)..right {
            let dx = (x - ox) as u32;
            let dy = (y - oy) as u32;
            let coordinate = |pixel, subpixel| {
                ((2 * SAMPLES_PER_AXIS * pixel + 2 * subpixel + 1) * (GRID * UNITS) as u32
                    / (2 * SAMPLES_PER_AXIS * size)) as i32
            };
            let mut coverage = 0;
            let mut rgb = [0; 3];
            for sy in 0..SAMPLES_PER_AXIS {
                for sx in 0..SAMPLES_PER_AXIS {
                    let [r, g, b, a] = sample((coordinate(dx, sx), coordinate(dy, sy)));
                    let alpha = u32::from(a);
                    coverage += alpha;
                    for (sum, channel) in rgb.iter_mut().zip([r, g, b]) {
                        *sum += u32::from(channel) * alpha;
                    }
                }
            }
            let alpha = ((coverage + SAMPLES / 2) / SAMPLES) as u8;
            if alpha == 0 {
                continue;
            }
            let offset = target.layout.offset(x as usize, y as usize);
            let out = target.bytes[offset..offset + PIXEL_BYTES]
                .as_chunks_mut::<4>()
                .0
                .first_mut()
                .expect("one checked pixel");
            let prior = target.layout.format.rgba(*out);
            let channels = core::array::from_fn::<u8, 3, _>(|i| {
                let source = ((rgb[i] + 255 * SAMPLES / 2) / (255 * SAMPLES)) as u8;
                blend_sample(source.min(alpha), prior[i].min(prior[3]), alpha)
            });
            *out = target.layout.format.rgba([
                channels[0],
                channels[1],
                channels[2],
                blend_sample(alpha, prior[3], alpha),
            ]);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
