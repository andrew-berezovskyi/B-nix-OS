use std::{
    env,
    error::Error,
    fs::File,
    io::{self, BufWriter, Write},
};

use bnix_render::{Layout, PixelFormat, Rect, SurfaceMut};
use bnix_ui_theme::{
    Color, Mode,
    controls::{Control, Interaction},
    tokens,
};

const WIDTH: u32 = 392;
const HEIGHT: u32 = 128;
const CANVAS: Rect = Rect {
    x: 0,
    y: 0,
    width: WIDTH,
    height: HEIGHT,
};

fn main() -> Result<(), Box<dyn Error>> {
    const USAGE: &str = "usage: bnix-sdk-ui-components light|dark|high-contrast OUTPUT.ppm";
    let mut args = env::args_os().skip(1);
    let theme = args.next().ok_or(USAGE)?;
    let output = args.next().ok_or(USAGE)?;
    if args.next().is_some() {
        return Err(USAGE.into());
    }
    let mode = match theme.to_str() {
        Some("light") => Mode::Light,
        Some("dark") => Mode::Dark,
        Some("high-contrast") => Mode::HighContrast,
        _ => return Err(USAGE.into()),
    };
    let pixels = render(mode)?;
    let file = BufWriter::new(File::create(output)?);
    write_ppm(file, &pixels)?;
    Ok(())
}

fn render(mode: Mode) -> io::Result<Vec<u8>> {
    let layout = Layout::new(WIDTH, HEIGHT, WIDTH as usize * 4, PixelFormat::Rgba8888)
        .map_err(|error| io::Error::other(format!("surface layout: {error:?}")))?;
    let mut rgba = vec![0; layout.required_bytes()];
    let mut surface = SurfaceMut::new(layout, &mut rgba)
        .map_err(|error| io::Error::other(format!("surface buffer: {error:?}")))?;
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
    Ok(rgba)
}

const fn rgb(color: Color) -> [u8; 3] {
    [color.red, color.green, color.blue]
}

fn write_ppm(mut file: impl Write, rgba: &[u8]) -> io::Result<()> {
    write!(file, "P6\n{WIDTH} {HEIGHT}\n255\n")?;
    // All layers paint opaque colors. PPM uses three channels with no padding.
    for pixel in rgba.as_chunks::<4>().0 {
        file.write_all(&pixel[..3])?;
    }
    file.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ppm_records_canvas_focus_and_selection_for_each_theme() {
        let header = b"P6\n392 128\n255\n";
        for (mode, background, accent, focus, selection) in [
            (
                Mode::Light,
                [246, 247, 249],
                [53, 75, 55],
                [255, 255, 255],
                [64, 91, 66],
            ),
            (
                Mode::Dark,
                [14, 16, 19],
                [170, 180, 160],
                [14, 16, 19],
                [199, 208, 194],
            ),
            (
                Mode::HighContrast,
                [14, 16, 19],
                [246, 247, 249],
                [14, 16, 19],
                [255, 255, 255],
            ),
        ] {
            let mut ppm = Vec::new();
            write_ppm(&mut ppm, &render(mode).unwrap()).unwrap();
            let pixels = ppm.strip_prefix(header).unwrap();
            assert_eq!(pixels.len(), 392 * 128 * 3);
            let pixel = |x: usize, y: usize| {
                let offset = (y * 392 + x) * 3;
                &pixels[offset..offset + 3]
            };
            assert_eq!(pixel(0, 0), background);
            assert_eq!(pixel(76, 47), accent);
            assert_eq!(pixel(196, 47), focus);
            assert_eq!(pixel(196, 64), accent);
            assert_eq!(pixel(316, 64), selection);
        }
    }
}
