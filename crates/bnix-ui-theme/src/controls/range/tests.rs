use super::*;
use crate::Mode;
use bnix_render::{Layout, PixelFormat};

const STRIDE: usize = 39 * 4 + 3;
const HEIGHT: usize = 24;
const EMPTY: [u8; 4] = [0x5a; 4];

fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn nz(value: u32) -> NonZeroU32 {
    NonZeroU32::new(value).unwrap()
}

fn pixel(bytes: &[u8], x: usize, y: usize) -> [u8; 4] {
    let index = y * STRIDE + x * 4;
    bytes[index..index + 4].try_into().unwrap()
}

fn bgra(color: crate::Color) -> [u8; 4] {
    [color.blue, color.green, color.red, 255]
}

fn surface(bytes: &mut [u8]) -> SurfaceMut<'_> {
    SurfaceMut::new(
        Layout::new(39, HEIGHT as u32, STRIDE, PixelFormat::Bgra8888).unwrap(),
        bytes,
    )
    .unwrap()
}

#[test]
fn checked_slider_values_keyboard_and_disabled_state() {
    assert_eq!(Slider::new(8, 8, 8, nz(1)), Err(InvalidValue));
    assert_eq!(Slider::new(8, 12, 7, nz(1)), Err(InvalidValue));
    let mut slider = Slider::new(-10, 10, -3, nz(6)).unwrap();
    assert!(slider.adjust(Key::Lower, Interaction::Rest));
    assert_eq!(slider.value(), -9);
    assert!(slider.adjust(Key::Lower, Interaction::Rest));
    assert_eq!(slider.value(), -10);
    assert!(!slider.adjust(Key::Lower, Interaction::Rest));
    assert!(!slider.adjust(Key::Maximum, Interaction::Disabled));
    assert_eq!(slider.value(), -10);
    assert!(slider.adjust(Key::Maximum, Interaction::Rest));
    assert_eq!(slider.value(), 10);
    assert!(slider.adjust(Key::Minimum, Interaction::Rest));
    assert_eq!(slider.value(), -10);

    let mut full = Slider::new(i32::MIN, i32::MAX, i32::MIN, nz(u32::MAX)).unwrap();
    assert!(full.adjust(Key::Raise, Interaction::Rest));
    assert_eq!(full.value(), i32::MAX);
    assert_eq!(full.offset(u32::MAX), u32::MAX);
    assert!(full.adjust(Key::Lower, Interaction::Rest));
    assert_eq!(full.value(), i32::MIN);
    assert_eq!(full.offset(u32::MAX), 0);
}

#[test]
fn progress_paint_uses_validated_fraction_or_explicit_phase() {
    assert_eq!(Completion::new(4, nz(3)), Err(InvalidValue));
    for mode in [Mode::Light, Mode::Dark, Mode::HighContrast] {
        let theme = mode.theme();
        let mut bytes = [0x5a; STRIDE * HEIGHT];
        let bounds = rect(2, 2, 30, 12);
        let full = rect(0, 0, 39, HEIGHT as u32);
        Progress::Determinate(Completion::new(0, nz(2)).unwrap()).paint(
            &mut surface(&mut bytes),
            bounds,
            full,
            theme,
        );
        assert_eq!(pixel(&bytes, 10, 7), bgra(theme.border));
        Progress::Determinate(Completion::new(1, nz(2)).unwrap()).paint(
            &mut surface(&mut bytes),
            bounds,
            full,
            theme,
        );
        assert_eq!(pixel(&bytes, 10, 7), bgra(theme.accent.background));
        assert_eq!(pixel(&bytes, 25, 7), bgra(theme.border));
        Progress::Determinate(Completion::new(2, nz(2)).unwrap()).paint(
            &mut surface(&mut bytes),
            bounds,
            full,
            theme,
        );
        assert_eq!(pixel(&bytes, 25, 7), bgra(theme.accent.background));
        Progress::Indeterminate { phase: 255 }.paint(&mut surface(&mut bytes), bounds, full, theme);
        assert_eq!(pixel(&bytes, 10, 7), bgra(theme.border));
        assert_eq!(pixel(&bytes, 26, 7), bgra(theme.accent.background));
        assert_eq!(pixel(&bytes, 10, 3), EMPTY);
    }
}

#[test]
fn slider_focus_disabled_and_progress_obey_clip_and_preserve_padding() {
    for mode in [Mode::Light, Mode::Dark, Mode::HighContrast] {
        let theme = mode.theme();
        let mut bytes = [0x5a; STRIDE * HEIGHT];
        let bounds = rect(2, 2, 32, 18);
        let slider = Slider::new(0, 10, 5, nz(1)).unwrap();
        let band = rect(17, 3, 3, 14);
        slider.paint(
            &mut surface(&mut bytes),
            bounds,
            band,
            theme,
            Interaction::Rest,
            true,
        );
        assert_eq!(pixel(&bytes, 17, 3), bgra(theme.focus.on_surface));
        assert_eq!(pixel(&bytes, 17, 6), bgra(theme.accent.background));
        assert_eq!(pixel(&bytes, 17, 17), EMPTY);
        assert_eq!(pixel(&bytes, 16, 8), EMPTY);
        bytes.fill(0x5a);
        slider.paint(
            &mut surface(&mut bytes),
            bounds,
            band,
            theme,
            Interaction::Disabled,
            true,
        );
        assert_eq!(pixel(&bytes, 17, 3), bgra(theme.disabled_text));
        assert_eq!(pixel(&bytes, 16, 8), EMPTY);
        bytes.fill(0x5a);
        let narrow = rect(8, 8, 4, 2);
        Progress::Indeterminate { phase: 0 }.paint(&mut surface(&mut bytes), bounds, narrow, theme);
        assert_eq!(pixel(&bytes, 8, 8), bgra(theme.accent.background));
        assert_eq!(pixel(&bytes, 12, 8), EMPTY);
        assert_eq!(pixel(&bytes, 8, 10), EMPTY);
        assert!(
            bytes
                .chunks_exact(STRIDE)
                .all(|row| row[39 * 4..] == [0x5a; 3])
        );
    }
}
