use super::*;

const MODES: [Mode; 3] = [Mode::Light, Mode::Dark, Mode::HighContrast];

// Follow the W3C sRGB relative luminance formula independently of the tokens.
fn luminance(color: Color) -> f64 {
    fn linear(channel: u8) -> f64 {
        let sample = f64::from(channel) / 255.0;
        if sample <= 0.04045 {
            sample / 12.92
        } else {
            ((sample + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * linear(color.red) + 0.7152 * linear(color.green) + 0.0722 * linear(color.blue)
}

fn ratio(foreground: Color, background: Color) -> f64 {
    let a = luminance(foreground);
    let b = luminance(background);
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn require(mode: Mode, minimum: f64, foreground: Color, background: Color) {
    let contrast = ratio(foreground, background);
    assert!(
        contrast >= minimum,
        "{mode:?}: {foreground:?} against {background:?} = {contrast:.3}, expected at least {minimum}",
    );
}

#[test]
fn contrast_reference_includes_mathematical_endpoints() {
    let black = Color {
        red: 0,
        green: 0,
        blue: 0,
    };
    assert!((ratio(PURE_WHITE, black) - 21.0).abs() < 0.00001);
    assert!((ratio(black, PURE_WHITE) - 21.0).abs() < 0.00001);
    assert!((ratio(BIRCH_SAGE, BIRCH_SAGE) - 1.0).abs() < 0.00001);
}

#[test]
fn normal_and_large_text_contrast_on_every_supported_surface() {
    for mode in MODES {
        let theme = mode.theme();
        for background in [theme.background, theme.secondary_background, theme.elevated] {
            let normal_threshold = if mode == Mode::HighContrast { 7.0 } else { 4.5 };
            for foreground in [
                theme.text,
                theme.secondary_text,
                theme.disabled_text,
                theme.destructive,
                theme.warning,
                theme.success,
                theme.information,
            ] {
                require(mode, normal_threshold, foreground, background);
            }
            require(
                mode,
                if mode == Mode::HighContrast { 4.5 } else { 3.0 },
                theme.large_text,
                background,
            );
        }
    }
}

#[test]
fn focus_rings_control_boundaries_and_labels_are_visible() {
    for mode in MODES {
        let theme = mode.theme();
        for background in [theme.background, theme.secondary_background, theme.elevated] {
            for boundary in [
                theme.border,
                theme.focus.on_surface,
                theme.selection.background,
                theme.accent.background,
            ] {
                require(mode, 3.0, boundary, background);
            }
        }
        for (pair, focus) in [
            (theme.selection, theme.focus.on_selection),
            (theme.accent, theme.focus.on_accent),
        ] {
            require(mode, 3.0, focus, pair.background);
            require(
                mode,
                if mode == Mode::HighContrast { 7.0 } else { 4.5 },
                pair.foreground,
                pair.background,
            );
        }
    }
}

#[test]
fn base_palette_preserves_the_approved_hex_values() {
    for (color, expected) in [
        (CARBON_BLACK, [14, 16, 19]),
        (MIDNIGHT_GRAPHITE, [18, 19, 22]),
        (GRAPHITE, [43, 47, 54]),
        (BIRCH_SAGE, [170, 180, 160]),
        (BIRCH_MIST, [199, 208, 194]),
        (SILVER_WHITE, [246, 247, 249]),
        (PURE_WHITE, [255, 255, 255]),
    ] {
        assert_eq!([color.red, color.green, color.blue], expected);
    }
}

#[test]
fn control_labels_boundaries_and_focus_contrast_in_each_mode() {
    use controls::{Control, Interaction};
    for mode in MODES {
        let theme = mode.theme();
        for control in [
            Control::Button { primary: false },
            Control::Button { primary: true },
            Control::TextField { invalid: false },
            Control::TextField { invalid: true },
            Control::Switch { checked: false },
            Control::Switch { checked: true },
            Control::Menu,
            Control::MenuItem { selected: false },
            Control::MenuItem { selected: true },
        ] {
            for interaction in [
                Interaction::Rest,
                Interaction::Hovered,
                Interaction::Pressed,
                Interaction::Disabled,
            ] {
                let style = control.style(theme, interaction, true);
                require(mode, 4.5, style.colors.foreground, style.colors.background);
                if let Some(focus) = style.focus {
                    require(mode, 3.0, focus, style.colors.background);
                } else {
                    assert!(interaction == Interaction::Disabled || control == Control::Menu);
                }
                if let Some(border) = style.border {
                    require(mode, 3.0, border, theme.background);
                }
                if let Some(thumb) = style.indicator {
                    require(mode, 3.0, thumb, style.colors.background);
                }
            }
        }
    }
}

#[test]
fn semantic_states_reuse_one_visual_scale() {
    use controls::{Control, Interaction};
    for mode in MODES {
        let theme = mode.theme();
        let button = Control::Button { primary: true };
        let normal = button.style(theme, Interaction::Rest, false);
        assert_eq!(normal.colors, theme.accent);
        assert_ne!(
            button.style(theme, Interaction::Pressed, false).colors,
            normal.colors
        );
        assert_eq!(normal.text, tokens::BUTTON);
        assert_eq!(normal.horizontal_padding, tokens::space::MEDIUM);
        let invalid = Control::TextField { invalid: true };
        assert_eq!(
            invalid.style(theme, Interaction::Rest, false).border,
            Some(theme.destructive)
        );
        assert_eq!(
            invalid.style(theme, Interaction::Disabled, true).border,
            Some(theme.border)
        );
        let selected = Control::MenuItem { selected: true };
        assert_eq!(
            selected.style(theme, Interaction::Rest, false).colors,
            theme.selection
        );
        assert_ne!(
            selected.style(theme, Interaction::Pressed, false).colors,
            theme.selection
        );
        assert_eq!(
            Control::Menu.style(theme, Interaction::Rest, false).radius,
            tokens::radius::MENU
        );
    }
    assert_eq!(tokens::BODY.face, tokens::Typeface::Inter);
    assert_eq!(tokens::CODE.face, tokens::Typeface::JetBrainsMono);
}

#[test]
fn control_chrome_renders_rounded_focus_thumb_and_clip_with_odd_stride() {
    use bnix_render::{Layout, PixelFormat, Rect, SurfaceMut};
    use controls::{Control, Interaction};
    const STRIDE: usize = 163;
    const EMPTY: [u8; 4] = [0x5a; 4];
    let rect = Rect {
        x: 1,
        y: 1,
        width: 34,
        height: 20,
    };
    let full = Rect {
        x: 0,
        y: 0,
        width: 40,
        height: 24,
    };
    let pixel = |bytes: &[u8], x: usize, y: usize| {
        let start = y * STRIDE + x * 4;
        <[u8; 4]>::try_from(&bytes[start..start + 4]).unwrap()
    };
    let bgra = |c: Color| [c.blue, c.green, c.red, 255];
    for mode in [Mode::Light, Mode::Dark] {
        let theme = mode.theme();
        let mut bytes = [0x5a; STRIDE * 24];
        let layout = Layout::new(40, 24, STRIDE, PixelFormat::Bgra8888).unwrap();
        let button = Control::Button { primary: true };
        let style = button.style(theme, Interaction::Rest, true);
        button.paint(
            &mut SurfaceMut::new(layout, &mut bytes).unwrap(),
            rect,
            full,
            style,
        );
        assert_eq!(pixel(&bytes, 1, 1), EMPTY);
        assert_eq!(pixel(&bytes, 16, 1), bgra(style.border.unwrap()));
        assert_eq!(pixel(&bytes, 16, 2), bgra(style.focus.unwrap()));
        assert_eq!(pixel(&bytes, 16, 4), bgra(style.colors.background));
        assert!(
            bytes
                .chunks_exact(STRIDE)
                .all(|row| row[160..] == [0x5a; 3])
        );
        bytes.fill(0x5a);
        let field = Control::TextField { invalid: true };
        let style = field.style(theme, Interaction::Rest, true);
        field.paint(
            &mut SurfaceMut::new(layout, &mut bytes).unwrap(),
            rect,
            full,
            style,
        );
        assert_eq!(pixel(&bytes, 16, 1), bgra(theme.destructive));
        assert_eq!(pixel(&bytes, 16, 2), bgra(theme.focus.on_surface));
        assert_eq!(pixel(&bytes, 16, 4), bgra(theme.elevated));

        bytes.fill(0x5a);
        let menu = Control::Menu;
        let selected = Control::MenuItem { selected: true };
        let row = Rect {
            x: 5,
            y: 6,
            width: 26,
            height: 10,
        };
        let mut surface = SurfaceMut::new(layout, &mut bytes).unwrap();
        menu.paint(
            &mut surface,
            rect,
            full,
            menu.style(theme, Interaction::Rest, false),
        );
        selected.paint(
            &mut surface,
            row,
            full,
            selected.style(theme, Interaction::Rest, false),
        );
        assert_eq!(pixel(&bytes, 16, 12), bgra(theme.selection.background));
        assert_eq!(pixel(&bytes, 16, 4), bgra(theme.elevated));

        for checked in [false, true] {
            bytes.fill(0x5a);
            let switch = Control::Switch { checked };
            let style = switch.style(theme, Interaction::Rest, false);
            let damage = Rect {
                x: 2,
                y: 9,
                width: 32,
                height: 4,
            };
            switch.paint(
                &mut SurfaceMut::new(layout, &mut bytes).unwrap(),
                rect,
                damage,
                style,
            );
            let (thumb, track) = if checked { (24, 10) } else { (10, 24) };
            assert_eq!(pixel(&bytes, thumb, 10), bgra(style.indicator.unwrap()));
            assert_eq!(pixel(&bytes, track, 10), bgra(style.colors.background));
            assert_eq!(pixel(&bytes, thumb, 8), EMPTY);
            assert_eq!(pixel(&bytes, thumb, 13), EMPTY);
        }
    }
}
