use super::*;
use crate::{Layout, PixelFormat};

fn area(x: u32, y: u32, width: u32, height: u32) -> Coverage {
    Coverage {
        x,
        y,
        width,
        height,
    }
}

#[test]
fn validates_channel_fields_pitch_and_visible_extent() {
    assert_eq!(OutputFormat::rgb(0, 7, 24), Err(OutputError::Format));
    assert_eq!(OutputFormat::rgb(0, 8, 25), Err(OutputError::Format));
    assert_eq!(OutputFormat::rgb(16, 8, 16), Err(OutputError::Format));
    let format = OutputFormat::rgb(16, 8, 0).unwrap();
    let mut bytes = [0; 17];
    for (width, height, pitch, error) in [
        (0, 1, 4, LayoutError::Empty),
        (2, 1, 7, LayoutError::Stride),
        (1, 2, usize::MAX, LayoutError::Overflow),
        (2, 2, 10, LayoutError::ShortBuffer),
    ] {
        assert_eq!(
            OutputBuffer::new(width, height, pitch, format, &mut bytes).err(),
            Some(OutputError::Layout(error))
        );
    }
    assert!(OutputBuffer::new(2, 2, 9, format, &mut bytes).is_ok());
}

#[test]
fn flattens_alpha_and_converts_between_pixel_orders() {
    let layout = Layout::new(3, 1, 12, PixelFormat::Bgra8888).unwrap();
    let pixels = [0x56, 0x34, 0x12, 255, 16, 32, 64, 128, 100, 100, 100, 0];
    let frame = Surface::new(layout, &pixels).unwrap();
    let mut target = [0xff; 12];
    let mut output =
        OutputBuffer::new(3, 1, 12, OutputFormat::rgb(0, 8, 16).unwrap(), &mut target).unwrap();
    assert_eq!(
        output.present(&frame, area(0, 0, 3, 1), [10, 20, 30]),
        Ok(Some(area(0, 0, 3, 1)))
    );
    assert_eq!(target, [0x12, 0x34, 0x56, 0, 69, 42, 31, 0, 10, 20, 30, 0]);

    let mut target = [0; 12];
    let mut output =
        OutputBuffer::new(3, 1, 12, OutputFormat::rgb(1, 10, 21).unwrap(), &mut target).unwrap();
    output.present(&frame, area(0, 0, 1, 1), [0; 3]).unwrap();
    assert_eq!(target[..4], [0x24, 0xd0, 0xc0, 0x0a]);
}

#[test]
fn clipped_present_preserves_rows_padding_and_canaries_at_odd_pitches() {
    let frame_layout = Layout::new(2, 3, 9, PixelFormat::Rgba8888).unwrap();
    let pixels = [
        1, 2, 3, 255, 4, 5, 6, 255, 0xff, 7, 8, 9, 255, 10, 11, 12, 255, 0xff, 13, 14, 15, 255, 16,
        17, 18, 255,
    ];
    let frame = Surface::new(frame_layout, &pixels).unwrap();
    let mut target = [0x5a; 36];
    let mut output = OutputBuffer::new(
        2,
        3,
        11,
        OutputFormat::rgb(16, 8, 0).unwrap(),
        &mut target[1..35],
    )
    .unwrap();
    assert_eq!(
        output.present(&frame, area(1, 1, u32::MAX, u32::MAX), [0; 3]),
        Ok(Some(area(1, 1, 1, 2)))
    );
    assert_eq!(output.present(&frame, area(2, 1, 4, 1), [0; 3]), Ok(None));
    assert_eq!(output.present(&frame, area(1, 0, 0, 1), [0; 3]), Ok(None));
    let mut expected = [0x5a; 36];
    expected[16..20].copy_from_slice(&[12, 11, 10, 0]);
    expected[27..31].copy_from_slice(&[18, 17, 16, 0]);
    assert_eq!(target, expected);
}

#[test]
fn leaves_destination_untouched_when_dimensions_do_not_match() {
    let layout = Layout::new(1, 1, 4, PixelFormat::Rgba8888).unwrap();
    let source = [200, 220, 240, 255];
    let frame = Surface::new(layout, &source).unwrap();
    let mut target = [0xa5; 8];
    let mut output =
        OutputBuffer::new(2, 1, 8, OutputFormat::rgb(0, 8, 16).unwrap(), &mut target).unwrap();
    assert_eq!(
        output.present(&frame, area(0, 0, 2, 1), [0; 3]),
        Err(OutputError::Dimensions)
    );
    assert_eq!(target, [0xa5; 8]);
}
