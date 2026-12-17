use super::*;
use crate::{Layout, PixelFormat};

fn point(x: u32, y: u32) -> Point {
    Point { x, y }
}

fn extent(width: u32, height: u32) -> Extent {
    Extent { width, height }
}

fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn coverage(x: u32, y: u32, width: u32, height: u32) -> Coverage {
    Coverage {
        x,
        y,
        width,
        height,
    }
}

#[test]
fn width_fit_copy_matches_floor_sample_with_offsets_and_odd_strides() {
    const SOURCE_STRIDE: usize = 35;
    const TARGET_STRIDE: usize = 51;
    let mut source_bytes = [0xa7; SOURCE_STRIDE * 6];
    for y in 0..6 {
        for x in 0..8 {
            let at = y * SOURCE_STRIDE + x * 4;
            source_bytes[at..at + 4].copy_from_slice(&[x as u8, y as u8, 99, 180]);
        }
    }
    let source_layout = Layout::new(8, 6, SOURCE_STRIDE, PixelFormat::Rgba8888).unwrap();
    let source = Surface::new(source_layout, &source_bytes).unwrap();
    for format in [PixelFormat::Rgba8888, PixelFormat::Bgra8888] {
        for width in [3, 5, 9] {
            let fit = WidthFit::new(extent(5, 4), width).unwrap();
            let height = 4 * width / 5;
            assert_eq!(fit.destination(), extent(width, height));
            let mut actual = [0xd2; TARGET_STRIDE * 10];
            let mut expected = actual;
            let layout = Layout::new(12, 10, TARGET_STRIDE, format).unwrap();
            SurfaceMut::new(layout, &mut actual)
                .unwrap()
                .copy_width_fit(source, point(2, 1), point(1, 1), fit)
                .unwrap();
            for y in 0..height {
                for x in 0..width {
                    let sample = point(x * 5 / width, y * 5 / width);
                    assert_eq!(fit.sample(point(x, y)), Some(sample));
                    let color = format.rgba([(sample.x + 2) as u8, (sample.y + 1) as u8, 99, 180]);
                    let dst = (y as usize + 1) * TARGET_STRIDE + (x as usize + 1) * 4;
                    expected[dst..dst + 4].copy_from_slice(&color);
                }
            }
            assert_eq!(actual, expected);
            assert_eq!(fit.sample(point(width, 0)), None);
            assert_eq!(fit.sample(point(0, height)), None);
        }
    }
}

#[test]
fn invalid_fit_regions_leave_the_destination_unmodified() {
    for (source, width) in [
        (extent(0, 2), 1),
        (extent(2, 0), 1),
        (extent(9, 1), 1),
        (extent(4, 2), 0),
        (extent(1, u32::MAX), 2),
    ] {
        assert_eq!(WidthFit::new(source, width), None);
    }

    let layout = Layout::new(5, 5, 23, PixelFormat::Rgba8888).unwrap();
    let source_bytes = [0x75; 115];
    let source = Surface::new(layout, &source_bytes).unwrap();
    let fit = WidthFit::new(extent(3, 3), 4).unwrap();
    for (src, dst) in [
        (point(3, 0), point(0, 0)),
        (point(0, 3), point(0, 0)),
        (point(0, 0), point(2, 0)),
        (point(0, 0), point(0, u32::MAX)),
    ] {
        let mut pixels = [0x6f; 115];
        let result = SurfaceMut::new(layout, &mut pixels)
            .unwrap()
            .copy_width_fit(source, src, dst, fit);
        assert_eq!(result, Err(ScaleError::RasterBounds));
        assert_eq!(pixels, [0x6f; 115]);
    }
}

#[test]
fn presets_match_reduced_custom_values_and_limits_are_checked() {
    for (preset, percent) in [
        (Scale::P100, 100),
        (Scale::P125, 125),
        (Scale::P150, 150),
        (Scale::P175, 175),
        (Scale::P200, 200),
    ] {
        assert_eq!(Scale::custom(percent, 100), Ok(preset));
    }
    assert_eq!(Scale::custom(6, 5).unwrap().ratio(), (6, 5));
    assert_eq!(Scale::custom(1, 2).unwrap().ratio(), (1, 2));
    assert_eq!(Scale::custom(4, 1).unwrap().ratio(), (4, 1));
    for (n, d) in [(0, 1), (1, 0), (u32::MAX, 1024), (1, 1025)] {
        assert_eq!(Scale::custom(n, d), Err(ScaleError::Component));
    }
    for (n, d) in [(49, 100), (401, 100)] {
        assert_eq!(Scale::custom(n, d), Err(ScaleError::Range));
    }
}

#[test]
fn mixed_scale_outputs_keep_hit_coordinates_local() {
    let ordinary = OutputScale::new(extent(1280, 720), Scale::P100).unwrap();
    let dense = OutputScale::new(extent(1920, 1080), Scale::P150).unwrap();
    assert_eq!(ordinary.logical_extent(), extent(1280, 720));
    assert_eq!(dense.logical_extent(), ordinary.logical_extent());
    assert_eq!(
        ordinary.logical_point(point(481, 321)),
        Some(point(481, 321))
    );
    assert_eq!(dense.logical_point(point(722, 482)), Some(point(481, 321)));
    assert_eq!(dense.physical_point(point(481, 321)), Some(point(721, 481)));
    assert_eq!(dense.logical_point(point(721, 481)), Some(point(480, 320)));
    assert_eq!(ordinary.logical_point(point(1280, 719)), None);
    assert_eq!(dense.logical_point(point(1919, 1080)), None);
    assert_eq!(dense.physical_point(point(1280, 719)), None);
}

#[test]
fn fractional_rectangles_round_outward_and_clip_both_domains() {
    let scale = OutputScale::new(extent(9, 7), Scale::P125).unwrap();
    assert_eq!(scale.logical_extent(), extent(8, 6));
    assert_eq!(scale.logical_point(point(8, 6)), Some(point(6, 4)));
    assert_eq!(scale.physical_point(point(7, 5)), Some(point(8, 6)));
    assert_eq!(
        scale.physical_damage(rect(1, 1, 2, 2)),
        Some(coverage(1, 1, 3, 3))
    );
    assert_eq!(
        scale.physical_damage(rect(-3, -2, 5, 4)),
        Some(coverage(0, 0, 3, 3))
    );
    assert_eq!(
        scale.physical_damage(rect(6, 4, 9, 9)),
        Some(coverage(7, 5, 2, 2))
    );
    assert_eq!(scale.physical_damage(rect(1, 1, 0, 2)), None);
    assert_eq!(
        scale.logical_damage(rect(8, 6, 4, 4)),
        Some(coverage(6, 4, 2, 2))
    );
    assert_eq!(scale.logical_damage(rect(9, 0, 4, 4)), None);
    assert_eq!(scale.logical_damage(rect(-1, -1, 1, 1)), None);
}

#[test]
fn rejects_empty_and_excessive_outputs_and_handles_extreme_rectangles() {
    let half = Scale::custom(1, 2).unwrap();
    assert_eq!(
        OutputScale::new(extent(0, 10), Scale::P100),
        Err(ScaleError::EmptyOutput)
    );
    assert_eq!(
        OutputScale::new(extent(u32::MAX, 10), half),
        Err(ScaleError::LogicalExtent)
    );
    let huge = OutputScale::new(extent(u32::MAX, u32::MAX), Scale::P200).unwrap();
    assert_eq!(huge.logical_extent(), extent(2_147_483_648, 2_147_483_648));
    assert_eq!(
        huge.physical_point(point(2_147_483_647, 0)),
        Some(point(4_294_967_294, 0))
    );
    assert_eq!(
        huge.physical_damage(rect(i32::MAX, i32::MAX, u32::MAX, u32::MAX)),
        Some(coverage(4_294_967_294, 4_294_967_294, 1, 1))
    );
    assert_eq!(huge.physical_damage(rect(i32::MIN, 0, 1, 1)), None);
}
