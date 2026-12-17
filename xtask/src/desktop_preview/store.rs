//! Host-only Store rendering over explicit local manifests.

use super::{Paint, Profile, png, rgb};
use bnix_package::{
    MAX_BYTES, Manifest, Version,
    store::{Availability, Catalog, Filter, Language, Offer, Section, Sort},
};
use bnix_render::{Layout, PixelFormat, SurfaceMut};
use bnix_text_layout::Face;
use bnix_ui_theme::{Color, Mode, controls::Control, controls::Interaction, tokens};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
};

const MAX_CARDS: usize = 6;

pub(crate) fn run(
    output: &Path,
    theme: &str,
    language: &str,
    query: &str,
    paths: &[&str],
) -> crate::Result {
    let mode = match theme {
        "light" => Mode::Light,
        "dark" => Mode::Dark,
        "contrast" => Mode::HighContrast,
        _ => return Err("Store preview theme must be light, dark, or contrast".into()),
    };
    let language = match language {
        "en" => Language::English,
        "uk" => Language::Ukrainian,
        _ => return Err("Store preview language must be en or uk".into()),
    };
    if paths.is_empty() || paths.len() > MAX_CARDS {
        return Err("Store preview requires one to six local manifests".into());
    }
    let buffers: Vec<_> = paths
        .iter()
        .map(|path| read_manifest(Path::new(path)))
        .collect::<Result<_, _>>()?;
    let manifests: Vec<_> = paths
        .iter()
        .zip(&buffers)
        .map(|(path, bytes)| {
            Manifest::parse(bytes).map_err(|error| format!("manifest {path}: {error:?}"))
        })
        .collect::<Result<_, _>>()?;
    let offers: Vec<_> = manifests
        .iter()
        .map(|manifest| Offer {
            manifest,
            availability: Availability::Offline,
        })
        .collect();
    let rows = Catalog::new(&offers, &[])
        .and_then(|catalog| {
            catalog.browse_localized::<MAX_CARDS>(
                Filter {
                    section: Section::Catalog,
                    query,
                    category: None,
                    sort: Sort::Name,
                },
                language,
            )
        })
        .map_err(|error| format!("Store preview catalog: {error:?}"))?;
    let profile = Profile {
        name: "store-preview",
        mode,
        uk: language == Language::Ukrainian,
        scale: 2,
    };
    let image = Layout::new(1280, 720, 1280 * 4, PixelFormat::Rgba8888)
        .map_err(|error| format!("Store preview layout: {error:?}"))?;
    let mut pixels = vec![0; image.required_bytes()];
    let mut surface = SurfaceMut::new(image, &mut pixels)
        .map_err(|error| format!("Store preview surface: {error:?}"))?;
    let mut paint = Paint {
        surface: &mut surface,
        profile: &profile,
    };
    let mut inter = Face::from_bytes(include_bytes!("../../../assets/fonts/Inter-Regular.ttf"))
        .map_err(|error| format!("Inter: {error:?}"))?;
    let colors = mode.theme();
    let [banner, all_packages, empty] = match language {
        Language::English => [
            "Host preview \u{00b7} Local metadata \u{00b7} Installation unavailable",
            "All packages",
            "No matching packages",
        ],
        Language::Ukrainian => [
            "\u{425}\u{43e}\u{441}\u{442}\u{43e}\u{432}\u{435} \u{43f}\u{440}\u{435}\u{432}\u{2019}\u{44e} \u{00b7} \u{41b}\u{43e}\u{43a}\u{430}\u{43b}\u{44c}\u{43d}\u{456} \u{434}\u{430}\u{43d}\u{456} \u{00b7} \u{412}\u{441}\u{442}\u{430}\u{43d}\u{43e}\u{432}\u{43b}\u{435}\u{43d}\u{43d}\u{44f} \u{43d}\u{435}\u{434}\u{43e}\u{441}\u{442}\u{443}\u{43f}\u{43d}\u{435}",
            "\u{423}\u{441}\u{456} \u{43f}\u{430}\u{43a}\u{443}\u{43d}\u{43a}\u{438}",
            "\u{41f}\u{430}\u{43a}\u{443}\u{43d}\u{43a}\u{456}\u{432} \u{43d}\u{435} \u{437}\u{43d}\u{430}\u{439}\u{434}\u{435}\u{43d}\u{43e}",
        ],
    };
    let full = paint.rect(0, 0, 1280, 720);
    paint
        .surface
        .fill_rounded(full, 0, rgb(colors.background), full);
    let panel = paint.rect(188, 34, 904, 652);
    paint
        .surface
        .fill_rounded(panel, tokens::radius::PANEL, rgb(colors.elevated), full);
    paint.label(
        &mut inter,
        "B-nix Store",
        paint.rect(220, 56, 425, 28),
        tokens::HEADING,
        colors.text,
    )?;
    paint.label(
        &mut inter,
        banner,
        paint.rect(220, 89, 824, 20),
        tokens::BODY,
        colors.secondary_text,
    )?;
    let search = paint.rect(220, 122, 840, tokens::CONTROL_HEIGHT);
    paint.control(
        Control::TextField { invalid: false },
        search,
        colors,
        Interaction::Rest,
        false,
    );
    let search_text = if query.is_empty() {
        all_packages
    } else {
        query
    };
    draw_metadata(&mut paint, &mut inter, search_text, 134, 796, colors.text)?;
    if rows.rows().len() == 0 {
        paint.label(
            &mut inter,
            empty,
            paint.rect(232, 199, 760, 20),
            tokens::BODY,
            colors.text,
        )?;
    }
    for (index, row) in rows.rows().enumerate() {
        let top = 176 + 80 * index as u32;
        let card = paint.rect(220, top, 840, 72);
        paint.control(Control::Menu, card, colors, Interaction::Rest, false);
        let (title, description) = row.display_text(language);
        draw_metadata(&mut paint, &mut inter, title, top + 6, 806, colors.text)?;
        draw_metadata(
            &mut paint,
            &mut inter,
            description,
            top + 26,
            806,
            colors.secondary_text,
        )?;
        let Version(major, minor, patch) = row.manifest.version;
        draw_metadata(
            &mut paint,
            &mut inter,
            &format!("{} \u{00b7} {major}.{minor}.{patch}", row.manifest.category),
            top + 46,
            806,
            colors.secondary_text,
        )?;
    }
    let encoded = png::encode(1280, 720, &pixels)?;
    fs::File::create_new(output)
        .map_err(|error| format!("create new Store preview {}: {error}", output.display()))?
        .write_all(&encoded)?;
    println!(
        "{}: host Store preview, {} matching packages",
        output.display(),
        rows.rows().len()
    );
    Ok(())
}

fn read_manifest(path: &Path) -> crate::Result<Vec<u8>> {
    if !fs::metadata(path)?.is_file() {
        return Err(format!("{}: expected a local manifest file", path.display()).into());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_BYTES {
        return Err(format!("{}: manifest exceeds the package limit", path.display()).into());
    }
    Ok(bytes)
}

fn draw_metadata(
    paint: &mut Paint<'_, '_>,
    face: &mut Face,
    text: &str,
    top: u32,
    width: u32,
    color: Color,
) -> crate::Result {
    let displayed: String = text
        .chars()
        .map(|character| {
            if face.supports(character) {
                character
            } else {
                '?'
            }
        })
        .collect();
    paint.paint_text(
        face,
        &displayed,
        paint.rect(232, top, width, tokens::BODY.line_height),
        tokens::BODY,
        color,
    )?;
    Ok(())
}
