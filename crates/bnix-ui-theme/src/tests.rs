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
