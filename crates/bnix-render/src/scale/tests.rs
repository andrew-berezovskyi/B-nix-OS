use super::*;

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
