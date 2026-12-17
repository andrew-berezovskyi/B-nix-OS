use super::*;
use crate::{
    Layout, PixelFormat,
    animation::Motion,
    boot_contour::{BootContour, SETTLE_MS, SWEEP_PERIOD_MS},
};

#[test]
fn capsule_coverages_union_at_round_caps_and_shared_edges() {
    let mut rows = [[0; ROW_PIXELS]; 2];
    mark_band(&mut rows, (0, 0), 4, (4, 4), (20, 4), 4);
    assert_eq!(rows[0][1], u16::MAX);
    // Two full sample columns, one fully covered cap column and one
    // cap column with the two center samples.
    assert_eq!(rows[0][2].count_ones(), 14);
    assert_eq!(rows[0][0].count_ones(), 14);
    assert_eq!(rows[0][3], 0);
    assert_eq!(rows[1][0], 0);
    let first = rows;
    mark_band(&mut rows, (0, 0), 4, (4, 4), (20, 4), 4);
    assert_eq!(rows, first);
    mark_band(&mut rows, (0, 0), 4, (20, 4), (28, 4), 4);
    assert_eq!(rows[0][2], u16::MAX);
}

#[test]
fn approved_wrapped_seam_is_visible_once_and_clipping_preserves_padding() {
    const PITCH: usize = 401;
    const HEIGHT: u32 = 136;
    let layout = Layout::new(100, HEIGHT, PITCH, PixelFormat::Bgra8888).unwrap();
    let viewport = Rect {
        x: 0,
        y: 0,
        width: 100,
        height: HEIGHT,
    };
    let clip = Rect {
        x: 64,
        y: 8,
        width: 7,
        height: 22,
    };
    let stroke = LeafStroke::new((4, 5), 128, 2).unwrap();
    let mut boot = BootContour::new(0, Motion::Full);
    let time = SWEEP_PERIOD_MS - 60;
    boot.ready(time).unwrap();
    let frame = boot.sample(time + SETTLE_MS / 2).unwrap();
    assert_eq!(frame.contour.segments().len(), 2);
    assert_eq!(frame.leaf_opacity, 128);

    let mut original = [0x5a; PITCH * HEIGHT as usize + 1];
    for row in original[1..].chunks_exact_mut(PITCH) {
        row[..400].fill(0);
    }
    let mut full = original;
    let mut clipped = original;
    for (pixels, region) in [(&mut full, viewport), (&mut clipped, clip)] {
        let mut surface = SurfaceMut::new(layout, &mut pixels[1..]).unwrap();
        assert!(
            stroke
                .paint(&mut surface, &frame, [70, 110, 170], region)
                .unwrap()
                .is_some()
        );
    }
    // ViewBox origin plus the approved seam (66.096, 4.500).
    let seam = 1 + 9 * PITCH + 70 * 4;
    assert_eq!(&full[seam..seam + 4], &[85, 55, 35, 128]);
    assert_eq!(&clipped[seam..seam + 4], &full[seam..seam + 4]);
    for row in 0..HEIGHT as usize {
        for col in 0..100 {
            let offset = 1 + row * PITCH + col * 4;
            let expected = if (8..30).contains(&row) && (64..71).contains(&col) {
                &full[offset..offset + 4]
            } else {
                &original[offset..offset + 4]
            };
            assert_eq!(&clipped[offset..offset + 4], expected);
            assert!(full[offset + 3] <= 128);
        }
        assert_eq!(clipped[1 + row * PITCH + 400], 0x5a);
        assert_eq!(full[1 + row * PITCH + 400], 0x5a);
    }
    assert_eq!(full[0], 0x5a);
    assert_eq!(clipped[0], 0x5a);
}

#[test]
fn reduced_motion_uses_only_measured_intervals_and_respects_real_readiness() {
    let size = 48;
    let layout = Layout::new(size, size, size as usize * 4, PixelFormat::Rgba8888).unwrap();
    let boundary = Rect {
        x: 0,
        y: 0,
        width: size,
        height: size,
    };
    let stroke = LeafStroke::new((4, 4), 32, 2).unwrap();
    let mut boot = BootContour::new(0, Motion::Reduced);
    let mut pixels = [0; 48 * 48 * 4];
    let mut paint = |frame: &Frame| {
        pixels.fill(0);
        let mut surface = SurfaceMut::new(layout, &mut pixels).unwrap();
        let coverage = stroke
            .paint(&mut surface, frame, [199, 208, 194], boundary)
            .unwrap();
        let covered = pixels.chunks_exact(4).filter(|pixel| pixel[3] != 0).count();
        (coverage, covered)
    };
    assert_eq!(paint(&boot.sample(1).unwrap()), (None, 0));
    assert_eq!(paint(&boot.sample(900).unwrap()), (None, 0));
    boot.measure(1, 4, 1_000).unwrap();
    let partial = paint(&boot.sample(1_000).unwrap());
    assert!(partial.1 > 0);
    boot.measure(4, 4, 1_001).unwrap();
    let full = boot.sample(1_001).unwrap();
    assert!(paint(&full).1 > partial.1);
    assert!(!full.can_reveal());
    boot.ready(1_002).unwrap();
    let ready = boot.sample(1_002).unwrap();
    assert!(ready.can_reveal());
    assert_eq!(paint(&ready), (None, 0));
}

#[test]
fn geometry_limits_reject_unbounded_stroke_work() {
    assert!(matches!(LeafStroke::new((0, 0), 15, 1), Err(Error::Height)));
    assert!(matches!(
        LeafStroke::new((0, 0), MAX_HEIGHT + 1, 1),
        Err(Error::Height)
    ));
    assert!(matches!(
        LeafStroke::new((0, 0), 32, 0),
        Err(Error::Thickness)
    ));
    assert!(matches!(
        LeafStroke::new((0, 0), 32, MAX_THICKNESS + 1),
        Err(Error::Thickness)
    ));
    assert!(matches!(
        LeafStroke::new((i32::MIN, 0), 32, 1),
        Err(Error::Coordinate)
    ));
    assert!(matches!(
        LeafStroke::new((0, i32::MAX), 32, 1),
        Err(Error::Coordinate)
    ));
}
