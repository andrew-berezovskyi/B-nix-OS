use super::*;

const RGBA: PixelFormat = PixelFormat::Rgba8888;
const BGRA: PixelFormat = PixelFormat::Bgra8888;
const ALL: Rect = Rect {
    x: 0,
    y: 0,
    width: u32::MAX,
    height: u32::MAX,
};

#[test]
fn checks_pitch_extent_and_buffer_lengths() {
    assert_eq!(Layout::new(0, 1, 4, RGBA), Err(LayoutError::Empty));
    assert_eq!(Layout::new(2, 1, 7, RGBA), Err(LayoutError::Stride));
    assert_eq!(
        Layout::new(1, 2, usize::MAX, RGBA),
        Err(LayoutError::Overflow)
    );

    let layout = Layout::new(2, 3, 9, RGBA).unwrap();
    assert_eq!(layout.required_bytes(), 26);
    assert_eq!(
        Surface::new(layout, &[0; 25]).err(),
        Some(LayoutError::ShortBuffer)
    );
    assert_eq!(
        SurfaceMut::new(layout, &mut [0; 25]).err(),
        Some(LayoutError::ShortBuffer)
    );
    assert!(Surface::new(layout, &[0; 26]).is_ok());
}

#[test]
fn blends_partial_alpha_and_converts_channel_order() {
    let layout = Layout::new(1, 1, 4, RGBA).unwrap();
    let mut destination = [48, 32, 8, 64];
    let source_layout = Layout::new(1, 1, 4, BGRA).unwrap();
    let source = Surface::new(source_layout, &[7, 21, 90, 128]).unwrap();
    SurfaceMut::new(layout, &mut destination)
        .unwrap()
        .composite_over(source, 0, 0, ALL);
    assert_eq!(destination, [114, 37, 11, 160]);
}

#[test]
fn transparent_and_opaque_inputs_have_exact_endpoints() {
    let layout = Layout::new(2, 1, 8, RGBA).unwrap();
    let mut destination = [1, 2, 3, 4, 10, 11, 12, 13];
    let source = Surface::new(layout, &[99, 99, 99, 0, 5, 10, 20, 255]).unwrap();
    SurfaceMut::new(layout, &mut destination)
        .unwrap()
        .composite_over(source, 0, 0, ALL);
    assert_eq!(destination, [1, 2, 3, 4, 5, 10, 20, 255]);
}

#[test]
fn clamps_malformed_premultiplied_channels() {
    let layout = Layout::new(1, 1, 4, RGBA).unwrap();
    let mut destination = [255, 255, 255, 128];
    let source = Surface::new(layout, &[255, 255, 255, 128]).unwrap();
    SurfaceMut::new(layout, &mut destination)
        .unwrap()
        .composite_over(source, 0, 0, ALL);
    assert_eq!(destination, [192, 192, 192, 192]);
}

#[test]
fn clips_negative_origin_and_damage_without_touching_padding() {
    let source_layout = Layout::new(2, 3, 9, RGBA).unwrap();
    let source = [
        0, 0, 0, 255, 1, 2, 3, 255, 9, 0, 0, 0, 255, 4, 5, 6, 255, 9, 0, 0, 0, 255, 7, 8, 9, 255,
    ];
    let destination_layout = Layout::new(2, 2, 9, BGRA).unwrap();
    let mut destination = [42; 20];
    let clip = Rect {
        x: 0,
        y: 1,
        width: 1,
        height: 1,
    };
    let result = SurfaceMut::new(destination_layout, &mut destination)
        .unwrap()
        .composite_over(Surface::new(source_layout, &source).unwrap(), -1, -1, clip);
    assert_eq!(
        result,
        Some(Coverage {
            x: 0,
            y: 1,
            width: 1,
            height: 1
        })
    );
    assert_eq!(destination[..9], [42; 9]);
    assert_eq!(destination[9..13], [9, 8, 7, 255]);
    assert_eq!(destination[13..], [42; 7]);
}

#[test]
fn extreme_and_empty_rectangles_preserve_destination() {
    let layout = Layout::new(1, 1, 4, RGBA).unwrap();
    let mut bytes = [20, 30, 40, 50];
    let mut output = SurfaceMut::new(layout, &mut bytes).unwrap();
    let input = [1, 2, 3, 255];
    for (x, y, clip) in [
        (i32::MIN, 0, ALL),
        (0, i32::MAX, ALL),
        (
            0,
            0,
            Rect {
                x: i32::MAX,
                y: i32::MAX,
                width: u32::MAX,
                height: u32::MAX,
            },
        ),
        (
            0,
            0,
            Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 1,
            },
        ),
    ] {
        assert_eq!(
            output.composite_over(Surface::new(layout, &input).unwrap(), x, y, clip),
            None
        );
    }
    assert_eq!(bytes, [20, 30, 40, 50]);
}

#[test]
fn coverage_mask_matches_the_premultiplied_reference_with_clipping() {
    let color = [231, 88, 52];
    let coverage = [0u8, 255, 1, 115, 0, 71, 128, 229, 200, 17, 255, 0];
    let rgba: [u8; 48] = core::array::from_fn(|index| {
        let alpha = coverage[index / 4];
        match index % 4 {
            3 => alpha,
            channel => ((u16::from(color[channel]) * u16::from(alpha) + 127) / 255) as u8,
        }
    });
    let area = Rect {
        x: -1,
        y: 0,
        width: 4,
        height: 3,
    };
    let clip = Rect { y: 1, ..ALL };
    let source = Surface::new(Layout::new(4, 3, 16, RGBA).unwrap(), &rgba).unwrap();
    for format in [RGBA, BGRA] {
        let layout = Layout::new(4, 3, 19, format).unwrap();
        let mut reference = [180; 60];
        let mut destination = reference;
        let expected = SurfaceMut::new(layout, &mut reference)
            .unwrap()
            .composite_over(source, area.x, area.y, clip);
        let actual = SurfaceMut::new(layout, &mut destination)
            .unwrap()
            .composite_mask(&coverage, area, color, clip);
        assert_eq!(actual, Ok(expected));
        assert_eq!(destination, reference);
    }
}

#[test]
fn rejects_invalid_coverage_before_drawing_visible_pixels() {
    let mut destination = [20; 11];
    let layout = Layout::new(2, 1, 11, RGBA).unwrap();
    let mut surface = SurfaceMut::new(layout, &mut destination).unwrap();
    let area = Rect {
        width: 3,
        height: 1,
        ..ALL
    };
    assert_eq!(
        surface.composite_mask(&[255; 2], area, [31, 67, 110], ALL),
        Err(LayoutError::ShortBuffer)
    );
    assert_eq!(
        surface.composite_mask(&[], Rect { width: 0, ..area }, [0; 3], ALL),
        Err(LayoutError::Empty)
    );
    assert_eq!(
        surface.composite_mask(
            &[255; 3],
            Rect {
                x: i32::MIN,
                ..area
            },
            [0; 3],
            ALL
        ),
        Ok(None)
    );
    assert_eq!(destination, [20; 11]);
}
