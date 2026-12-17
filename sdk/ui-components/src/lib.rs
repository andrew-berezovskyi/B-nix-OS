#![no_std]

//! Shared Silver Birch SDK pixel recipe and independent reference colors.

use bnix_render::{Layout, LayoutError, PixelFormat, Rect, SurfaceMut};
use bnix_ui_theme::{
    Color, Mode,
    controls::{Control, Interaction},
    tokens,
};

pub const WIDTH: u32 = 392;
pub const HEIGHT: u32 = 128;
pub const RGBA_BYTES: usize = WIDTH as usize * HEIGHT as usize * 4;
const CANVAS: Rect = Rect {
    x: 0,
    y: 0,
    width: WIDTH,
    height: HEIGHT,
};

/// Paint the shared SDK frame directly into the supplied private RGBA buffer.
pub fn render(mode: Mode, rgba: &mut [u8]) -> Result<(), LayoutError> {
    let layout = Layout::new(WIDTH, HEIGHT, WIDTH as usize * 4, PixelFormat::Rgba8888)?;
    let mut surface = SurfaceMut::new(layout, rgba)?;
    let theme = mode.theme();

    surface.fill_rounded(CANVAS, 0, rgb(theme.background), CANVAS);
    let panel = Rect {
        x: 12,
        y: 12,
        width: WIDTH - 24,
        height: HEIGHT - 24,
    };
    surface.fill_rounded(panel, tokens::radius::PANEL, rgb(theme.border), CANVAS);
    let panel_fill = Rect {
        x: 13,
        y: 13,
        width: panel.width - 2,
        height: panel.height - 2,
    };
    surface.fill_rounded(
        panel_fill,
        tokens::radius::PANEL - 1,
        rgb(theme.secondary_background),
        CANVAS,
    );

    let button = Control::Button { primary: true };
    let selected = Control::MenuItem { selected: true };
    for (x, control, focused) in [
        (28, button, false),
        (148, button, true),
        (268, selected, false),
    ] {
        let bounds = Rect {
            x,
            y: 46,
            width: 96,
            height: tokens::CONTROL_HEIGHT,
        };
        let style = control.style(theme, Interaction::Rest, focused);
        control.paint(&mut surface, bounds, panel_fill, style);
    }
    Ok(())
}

const fn rgb(color: Color) -> [u8; 3] {
    [color.red, color.green, color.blue]
}

/// Theme and literal RGB samples for background, accent, focus and selection.
pub const REFERENCES: [(Mode, [[u8; 3]; 4]); 3] = [
    (
        Mode::Light,
        [[246, 247, 249], [53, 75, 55], [255, 255, 255], [64, 91, 66]],
    ),
    (
        Mode::Dark,
        [[14, 16, 19], [170, 180, 160], [14, 16, 19], [199, 208, 194]],
    ),
    (
        Mode::HighContrast,
        [[14, 16, 19], [246, 247, 249], [14, 16, 19], [255, 255, 255]],
    ),
];

/// Check representative RGBA bytes from a complete frame.
pub fn checks_reference(mode: Mode, rgba: &[u8]) -> bool {
    if rgba.len() != RGBA_BYTES {
        return false;
    }
    let Some((_, [background, accent, focus, selection])) =
        REFERENCES.iter().find(|(theme, _)| *theme == mode)
    else {
        return false;
    };
    [
        (0, 0, background),
        (76, 47, accent),
        (196, 47, focus),
        (196, 64, accent),
        (316, 64, selection),
    ]
    .into_iter()
    .all(|(x, y, color)| {
        let offset = (y * WIDTH as usize + x) * 4;
        rgba[offset..offset + 3] == *color && rgba[offset + 3] == 255
    })
}
