use std::{
    env,
    error::Error,
    fs::File,
    io::{self, BufWriter, Write},
};

use bnix_sdk_ui_components::{HEIGHT, RGBA_BYTES, WIDTH, render};
use bnix_ui_theme::Mode;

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
    let mut pixels = vec![0; RGBA_BYTES];
    render(mode, &mut pixels).map_err(|error| io::Error::other(format!("surface: {error:?}")))?;
    let file = BufWriter::new(File::create(output)?);
    write_ppm(file, &pixels)?;
    Ok(())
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
        for (mode, [background, accent, focus, selection]) in bnix_sdk_ui_components::REFERENCES {
            let mut rgba = vec![0; RGBA_BYTES];
            render(mode, &mut rgba).unwrap();
            assert!(bnix_sdk_ui_components::checks_reference(mode, &rgba));
            let mut ppm = Vec::new();
            write_ppm(&mut ppm, &rgba).unwrap();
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

    #[test]
    fn verifier_rejects_a_corrupted_reference_and_non_frame_extent() {
        let mut rgba = vec![0; RGBA_BYTES];
        render(Mode::Dark, &mut rgba).unwrap();
        assert!(bnix_sdk_ui_components::checks_reference(Mode::Dark, &rgba));
        assert!(!bnix_sdk_ui_components::checks_reference(
            Mode::Light,
            &rgba
        ));
        assert!(!bnix_sdk_ui_components::checks_reference(
            Mode::Dark,
            &rgba[..RGBA_BYTES - 1]
        ));
        rgba[(47 * WIDTH as usize + 196) * 4 + 3] = 0;
        assert!(!bnix_sdk_ui_components::checks_reference(Mode::Dark, &rgba));
    }
}
