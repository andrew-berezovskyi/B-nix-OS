extern crate std;

use super::*;
use crate::{Layout, PixelFormat};

#[test]
fn sculpted_icons_are_deterministic_distinct_and_freestanding_at_small_sizes() {
    let icons = [
        Icon::Files,
        Icon::Terminal,
        Icon::Settings,
        Icon::Store,
        Icon::Calculator,
        Icon::Editor,
        Icon::Monitor,
    ];
    for size in [16, 24, 32, 48] {
        let layout = Layout::new(size, size, size as usize * 4, PixelFormat::Rgba8888).unwrap();
        let bytes = layout.required_bytes();
        let mut previous = [[0_u8; 48 * 48 * 4]; 7];
        for (index, icon) in icons.into_iter().enumerate() {
            let sample = &mut previous[index][..bytes];
            paint_icon(
                &mut SurfaceMut::new(layout, sample).unwrap(),
                icon,
                (0, 0),
                size,
            )
            .unwrap();
            let mut second = [0_u8; 48 * 48 * 4];
            paint_icon(
                &mut SurfaceMut::new(layout, &mut second[..bytes]).unwrap(),
                icon,
                (0, 0),
                size,
            )
            .unwrap();
            assert_eq!(sample, &second[..bytes]);
            let occupied = sample.chunks_exact(4).filter(|pixel| pixel[3] != 0).count();
            let opaque = sample
                .chunks_exact(4)
                .filter(|pixel| pixel[3] == 255)
                .count();
            assert!(occupied > (size * size / 5) as usize);
            assert!(occupied < (size * size * 3 / 4) as usize);
            assert!(opaque > (size * size / 8) as usize);
            assert_eq!(&sample[..4], &[0, 0, 0, 0]);
            assert!(
                sample
                    .chunks_exact(4)
                    .any(|pixel| (1..255).contains(&pixel[3]))
            );
            assert!(
                sample
                    .chunks_exact(4)
                    .all(|pixel| pixel[..3].iter().all(|value| *value <= pixel[3]))
            );
        }
        for (index, sample) in previous.iter().enumerate() {
            for other in &previous[..index] {
                assert_ne!(&sample[..bytes], &other[..bytes]);
            }
        }
    }
}

#[test]
fn new_app_objects_keep_recognizable_silhouettes_and_contrasting_details() {
    const EDGE: u32 = 32;
    let layout = Layout::new(EDGE, EDGE, EDGE as usize * 4, PixelFormat::Rgba8888).unwrap();
    for (icon, detail, material, exterior) in [
        (Icon::Calculator, (15, 8), (15, 11), (4, 10)),
        (Icon::Editor, (12, 14), (12, 11), (23, 4)),
        (Icon::Monitor, (8, 15), (8, 10), (7, 23)),
    ] {
        let mut pixels = [0; EDGE as usize * EDGE as usize * 4];
        paint_icon(
            &mut SurfaceMut::new(layout, &mut pixels).unwrap(),
            icon,
            (0, 0),
            EDGE,
        )
        .unwrap();
        let pixel = |(x, y): (u32, u32)| {
            let offset = ((y * EDGE + x) * 4) as usize;
            &pixels[offset..offset + 4]
        };
        let detail = pixel(detail);
        let material = pixel(material);
        assert_eq!(detail[3], 255);
        assert_eq!(material[3], 255);
        assert_eq!(pixel(exterior), [0; 4]);
        assert!(
            detail[1].abs_diff(material[1]) > 55,
            "low contrast in {icon:?}"
        );
    }
}

#[test]
fn cursor_hotspot_scales_and_light_dark_contrast_survives_composition() {
    let light = [246, 247, 249, 255];
    let dark = [14, 16, 19, 255];
    for size in [16, 24, 32, 48] {
        let layout = Layout::new(size, size, size as usize * 4, PixelFormat::Rgba8888).unwrap();
        let bytes = layout.required_bytes();
        let mut transparent = [0_u8; 48 * 48 * 4];
        let a = paint_cursor(
            &mut SurfaceMut::new(layout, &mut transparent[..bytes]).unwrap(),
            CursorStyle::Light,
            (0, 0),
            size,
        )
        .unwrap();
        let (x, y) = a.hotspot;
        assert_eq!(
            a,
            CursorArtwork {
                size,
                hotspot: (3 * size / 32, 3 * size / 32)
            }
        );
        assert!(transparent[layout.offset(x as usize, y as usize) + 3] > 0);

        for (variant, bg, visible) in [
            (CursorStyle::Light, dark, light),
            (CursorStyle::Dark, light, dark),
        ] {
            let mut output = [0_u8; 48 * 48 * 4];
            for pixel in output[..bytes].chunks_exact_mut(4) {
                pixel.copy_from_slice(&bg);
            }
            let returned = paint_cursor(
                &mut SurfaceMut::new(layout, &mut output[..bytes]).unwrap(),
                variant,
                (0, 0),
                size,
            )
            .unwrap();
            assert_eq!(returned, a);
            let visible_pixels = output[..bytes]
                .chunks_exact(4)
                .filter(|pixel| *pixel == visible)
                .count();
            assert!(visible_pixels >= 4);
            assert_eq!(&output[..4], &bg);
        }
    }

    fn luminance(pixel: [u8; 4]) -> f64 {
        let linear = |v: u8| {
            let x = f64::from(v) / 255.0;
            if x <= 0.04045 {
                x / 12.92
            } else {
                ((x + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(pixel[0]) + 0.7152 * linear(pixel[1]) + 0.0722 * linear(pixel[2])
    }
    assert!((luminance(light) + 0.05) / (luminance(dark) + 0.05) > 7.0);
}

#[test]
fn clipped_paint_preserves_pitch_canaries_and_supports_rgba_and_bgra() {
    let rgba = Layout::new(12, 12, 49, PixelFormat::Rgba8888).unwrap();
    let bgra = Layout::new(12, 12, 49, PixelFormat::Bgra8888).unwrap();
    let mut a = [0x5a; 590];
    let mut b = [0x5a; 590];
    for y in 0..12 {
        a[1 + y * 49..1 + y * 49 + 48].fill(0);
        b[1 + y * 49..1 + y * 49 + 48].fill(0);
    }
    let mut x = SurfaceMut::new(rgba, &mut a[1..589]).unwrap();
    let mut y = SurfaceMut::new(bgra, &mut b[1..589]).unwrap();
    paint_icon(&mut x, Icon::Files, (-4, -2), 16).unwrap();
    paint_icon(&mut y, Icon::Files, (-4, -2), 16).unwrap();
    for row in 0..12 {
        let offset = 1 + row * 49;
        for (pixel_a, pixel_b) in a[offset..offset + 48]
            .chunks_exact(4)
            .zip(b[offset..offset + 48].chunks_exact(4))
        {
            assert_eq!(pixel_b, &[pixel_a[2], pixel_a[1], pixel_a[0], pixel_a[3]]);
        }
        assert_eq!(a[offset + 48], 0x5a);
        assert_eq!(b[offset + 48], 0x5a);
    }
    assert_eq!((a[0], a[589], b[0], b[589]), (0x5a, 0x5a, 0x5a, 0x5a));
}

#[test]
fn rejects_unsupported_sizes_before_writing_and_trims_extreme_origins() {
    let layout = Layout::new(1, 1, 4, PixelFormat::Rgba8888).unwrap();
    let mut pixels = [7, 8, 9, 255];
    let mut out = SurfaceMut::new(layout, &mut pixels).unwrap();
    assert_eq!(
        paint_icon(&mut out, Icon::Terminal, (0, 0), MIN_ART_EDGE - 1),
        Err(ArtError::Size)
    );
    assert_eq!(
        paint_cursor(&mut out, CursorStyle::Light, (0, 0), MAX_ART_EDGE + 1),
        Err(ArtError::Size)
    );
    paint_icon(&mut out, Icon::Store, (i32::MAX, i32::MIN), 32).unwrap();
    assert_eq!(pixels, [7, 8, 9, 255]);
}

const CURSOR_SHAPES: [CursorShape; 9] = [
    CursorShape::Arrow,
    CursorShape::Text,
    CursorShape::Link,
    CursorShape::Move,
    CursorShape::ResizeHorizontal,
    CursorShape::ResizeVertical,
    CursorShape::ResizeDiagonalNwSe,
    CursorShape::ResizeDiagonalNeSw,
    CursorShape::NotAllowed,
];

#[test]
fn every_cursor_keeps_a_distinct_two_tone_silhouette_at_small_sizes() {
    let light = [246, 247, 249, 255];
    let dark = [14, 16, 19, 255];
    for size in [16, 24, 32] {
        let layout = Layout::new(size, size, size as usize * 4, PixelFormat::Rgba8888).unwrap();
        let bytes = layout.required_bytes();
        let mut silhouettes = [[0; 32 * 32]; CURSOR_SHAPES.len()];
        for (index, shape) in CURSOR_SHAPES.into_iter().enumerate() {
            let mut rgba = [0; 32 * 32 * 4];
            let art = paint_cursor_shape(
                &mut SurfaceMut::new(layout, &mut rgba[..bytes]).unwrap(),
                shape,
                CursorStyle::Light,
                (0, 0),
                size,
            )
            .unwrap();
            let point = match shape {
                CursorShape::Arrow => (3, 3),
                CursorShape::Link => (13, 3),
                _ => (16, 16),
            };
            assert_eq!(art.hotspot, (point.0 * size / 32, point.1 * size / 32));
            assert!(rgba[layout.offset(art.hotspot.0 as usize, art.hotspot.1 as usize) + 3] > 0);
            for (pixel, alpha) in rgba[..bytes].chunks_exact(4).zip(&mut silhouettes[index]) {
                *alpha = pixel[3];
                assert!(pixel[..3].iter().all(|channel| *channel <= pixel[3]));
            }
            assert_eq!(&rgba[..4], &[0; 4]);
            let pixel_count = (size * size) as usize;
            assert!(
                silhouettes[index][..pixel_count]
                    .iter()
                    .any(|alpha| (1..255).contains(alpha)),
                "missing edge coverage for {shape:?} at {size}"
            );
            for previous in &silhouettes[..index] {
                assert_ne!(&silhouettes[index][..pixel_count], &previous[..pixel_count]);
            }

            for (style, background, face) in [
                (CursorStyle::Light, dark, light),
                (CursorStyle::Dark, light, dark),
            ] {
                for pixel in rgba[..bytes].chunks_exact_mut(4) {
                    pixel.copy_from_slice(&background);
                }
                assert_eq!(
                    paint_cursor_shape(
                        &mut SurfaceMut::new(layout, &mut rgba[..bytes]).unwrap(),
                        shape,
                        style,
                        (0, 0),
                        size,
                    ),
                    Ok(art)
                );
                let visible = rgba[..bytes]
                    .chunks_exact(4)
                    .filter(|pixel| *pixel == face)
                    .count();
                assert!(
                    visible >= 3,
                    "too few contrasting face pixels for {shape:?} at {size}"
                );
                assert_eq!(&rgba[..4], &background);
            }
        }
    }
}

#[test]
fn clipped_cursor_pixels_match_the_same_unclipped_geometry_and_hotspot() {
    let full_layout = Layout::new(24, 24, 96, PixelFormat::Rgba8888).unwrap();
    let clipped_layout = Layout::new(14, 16, 57, PixelFormat::Bgra8888).unwrap();
    for shape in CURSOR_SHAPES {
        let mut full = [0; 24 * 24 * 4];
        let expected = paint_cursor_shape(
            &mut SurfaceMut::new(full_layout, &mut full).unwrap(),
            shape,
            CursorStyle::Dark,
            (0, 0),
            24,
        )
        .unwrap();
        if shape == CursorShape::Arrow {
            let mut old_api = [0; 24 * 24 * 4];
            assert_eq!(
                paint_cursor(
                    &mut SurfaceMut::new(full_layout, &mut old_api).unwrap(),
                    CursorStyle::Dark,
                    (0, 0),
                    24,
                ),
                Ok(expected)
            );
            assert_eq!(old_api, full);
        }

        let mut clipped = [0x5a; 16 * 57 + 2];
        for row in 0..16 {
            clipped[1 + row * 57..1 + row * 57 + 56].fill(0);
        }
        assert_eq!(
            paint_cursor_shape(
                &mut SurfaceMut::new(clipped_layout, &mut clipped[1..]).unwrap(),
                shape,
                CursorStyle::Dark,
                (-4, -3),
                24,
            ),
            Ok(expected)
        );
        for row in 0..16 {
            for column in 0..14 {
                let reference = (row + 3) * 96 + (column + 4) * 4;
                let pixel = 1 + row * 57 + column * 4;
                let [r, g, b, a]: [u8; 4] = full[reference..reference + 4].try_into().unwrap();
                assert_eq!(clipped[pixel..pixel + 4], [b, g, r, a]);
            }
            assert_eq!(clipped[1 + row * 57 + 56], 0x5a);
        }
        assert_eq!((clipped[0], clipped[16 * 57 + 1]), (0x5a, 0x5a));
    }
}
