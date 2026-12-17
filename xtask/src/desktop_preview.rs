//! Reproducible host-only previews using the Silver Birch renderer and typefaces.

pub(super) mod live;
mod png;
pub(super) mod store;

use std::{fs, path::Path, time::Instant};

use bnix_render::{
    Coverage, Layout, PixelFormat, Rect, Surface, SurfaceMut,
    presentation::{OutputBuffer, OutputFormat},
    scale::Extent,
    scene::{Scene, shell},
    shell_layout::{Items, ShellLayout},
};
use bnix_text_layout::{Align, Face, Options, Overflow};
use bnix_ui_theme::{
    Color, Mode, Theme,
    controls::{Control, Interaction},
    tokens,
};

struct Profile {
    name: &'static str,
    mode: Mode,
    uk: bool,
    scale: u32,
}

const PROFILES: [Profile; 5] = [
    Profile {
        name: "light-en-720p",
        mode: Mode::Light,
        uk: false,
        scale: 2,
    },
    Profile {
        name: "dark-uk-720p",
        mode: Mode::Dark,
        uk: true,
        scale: 2,
    },
    Profile {
        name: "light-uk-1080p",
        mode: Mode::Light,
        uk: true,
        scale: 3,
    },
    Profile {
        name: "dark-en-1080p",
        mode: Mode::Dark,
        uk: false,
        scale: 3,
    },
    Profile {
        name: "contrast-en-720p",
        mode: Mode::HighContrast,
        uk: false,
        scale: 2,
    },
];

pub(super) fn run(output: &Path) -> crate::Result {
    fs::create_dir_all(output)?;
    let mut inter = Face::from_bytes(include_bytes!("../../assets/fonts/Inter-Regular.ttf"))
        .map_err(|error| format!("Inter: {error:?}"))?;
    let mut mono = Face::from_bytes(include_bytes!(
        "../../assets/fonts/JetBrainsMono-Regular.ttf"
    ))
    .map_err(|error| format!("JetBrains Mono: {error:?}"))?;
    for profile in PROFILES {
        let width = 640 * profile.scale;
        let height = 360 * profile.scale;
        let layout = Layout::new(width, height, width as usize * 4, PixelFormat::Rgba8888)
            .map_err(|error| format!("preview buffer layout: {error:?}"))?;
        let mut pixels = vec![0; layout.required_bytes()];
        let mut output_bytes = vec![0; layout.required_bytes()];
        let mut samples = Vec::new();
        let theme = profile.mode.theme();
        let show_menu = profile.mode == Mode::HighContrast;
        let chrome = ShellLayout::new(
            Extent { width, height },
            Items {
                apps: 3,
                open_menu_items: u8::from(show_menu) * 3,
                ..Items::default()
            },
        )
        .map_err(|error| format!("preview shell layout: {error:?}"))?;
        let slots = ChromeSlots {
            dock: std::array::from_fn(|index| chrome.dock_app(index as u8).unwrap()),
            menu: show_menu
                .then(|| std::array::from_fn(|index| chrome.menu_item(index as u8).unwrap())),
        };
        let shell = shell::Shell::new(
            chrome,
            shell::Palette {
                panel: rgb(theme.elevated),
                dock: rgb(theme.elevated),
                menu: rgb(theme.elevated),
                selected: rgb(theme.selection.background),
            },
            shell::Selection {
                app: Some(2),
                menu: show_menu.then_some(0),
                ..shell::Selection::default()
            },
        )
        .map_err(|error| format!("preview shell: {error:?}"))?;
        let format = OutputFormat::rgb(0, 8, 16)
            .map_err(|error| format!("preview output format: {error:?}"))?;
        let mut packed =
            OutputBuffer::new(width, height, width as usize * 4, format, &mut output_bytes)
                .map_err(|error| format!("preview output buffer: {error:?}"))?;
        let mut scene = Scene::new(layout, rgb(theme.background))
            .map_err(|error| format!("preview scene: {error:?}"))?;
        scene
            .set_shell(Some(shell))
            .map_err(|error| format!("preview shell geometry: {error:?}"))?;
        for _ in 0..5 {
            let started = Instant::now();
            let mut surface = SurfaceMut::new(layout, &mut pixels)
                .map_err(|error| format!("preview surface: {error:?}"))?;
            scene.invalidate_output();
            scene
                .repaint(&[], &mut surface, &mut packed)
                .map_err(|error| format!("preview shell paint: {error:?}"))?;
            Paint {
                surface: &mut surface,
                profile: &profile,
            }
            .scene(&mut inter, &mut mono, &slots)?;
            samples.push(started.elapsed());
        }
        samples.sort_unstable();
        let path = output.join(format!("{}.png", profile.name));
        png::write(&path, width, height, &pixels)?;
        println!(
            "{}: host preview, median {:?} of five paints",
            path.display(),
            samples[2]
        );
    }
    Ok(())
}

struct ChromeSlots {
    dock: [Coverage; 3],
    menu: Option<[Coverage; 3]>,
}

struct EditText<'a> {
    text: &'a str,
    selection: core::ops::Range<usize>,
    caret: Option<usize>,
}

struct DisplayText {
    text: String,
    selection: core::ops::Range<usize>,
    caret: Option<usize>,
    offsets: Vec<(usize, usize)>,
}

struct EditHit {
    layout: bnix_text_layout::CaretLayout,
    offsets: Vec<(usize, usize)>,
}

impl EditHit {
    fn source_at(&self, x: i32, y: i32) -> Option<usize> {
        let byte = self.layout.hit_test(x, y).byte_offset;
        let index = self
            .offsets
            .binary_search_by_key(&byte, |&(_, visible)| visible)
            .ok()?;
        Some(self.offsets[index].0)
    }
}

fn display_text(face: &Face, run: EditText<'_>) -> DisplayText {
    let requested = [
        Some(run.selection.start),
        Some(run.selection.end),
        run.caret,
    ];
    let mut mapped = [None; 3];
    let mut text = String::with_capacity(run.text.len());
    let mut offsets = Vec::new();
    for (offset, character) in run.text.char_indices() {
        offsets.push((offset, text.len()));
        for (source, result) in requested.iter().zip(&mut mapped) {
            if *source == Some(offset) {
                *result = Some(text.len());
            }
        }
        let character = if character.is_control() {
            ' '
        } else {
            character
        };
        text.push(match character {
            // Editable rows need caret stops for trailing spaces. Use the
            // font's invisible, advancing nonbreaking-space glyph.
            ' ' if face.supports('\u{a0}') => '\u{a0}',
            character if face.supports(character) => character,
            _ => '?',
        });
    }
    offsets.push((run.text.len(), text.len()));
    for (source, result) in requested.iter().zip(&mut mapped) {
        if *source == Some(run.text.len()) {
            *result = Some(text.len());
        }
    }
    let [start, end, caret] = mapped;
    let selection = start.zip(end).map_or(0..0, |(start, end)| start..end);
    DisplayText {
        text,
        selection,
        caret,
        offsets,
    }
}

struct Paint<'a, 'surface> {
    surface: &'a mut SurfaceMut<'surface>,
    profile: &'a Profile,
}

impl Paint<'_, '_> {
    fn rect(&self, x: u32, y: u32, width: u32, height: u32) -> Rect {
        let scale = self.profile.scale;
        Rect {
            x: (x * scale / 2) as i32,
            y: (y * scale / 2) as i32,
            width: width * scale / 2,
            height: height * scale / 2,
        }
    }

    fn scene(&mut self, inter: &mut Face, mono: &mut Face, slots: &ChromeSlots) -> crate::Result {
        let theme = self.profile.mode.theme();
        let full = self.rect(0, 0, 1280, 720);
        let card = self.rect(320, 136, 640, 416);
        self.surface
            .fill_rounded(card, 16 * self.profile.scale / 2, rgb(theme.elevated), full);
        let words = if self.profile.uk {
            [
                "\u{425}\u{43e}\u{441}\u{442}\u{43e}\u{432}\u{435} \u{43f}\u{440}\u{435}\u{432}\u{2019}\u{44e}",
                "\u{41e}\u{444}\u{43e}\u{440}\u{43c}\u{43b}\u{435}\u{43d}\u{43d}\u{44f}",
                "\u{41f}\u{43e}\u{448}\u{443}\u{43a}",
                "\u{41c}\u{435}\u{43d}\u{448}\u{435} \u{440}\u{443}\u{445}\u{443}",
                "\u{417}\u{430}\u{441}\u{442}\u{43e}\u{441}\u{443}\u{432}\u{430}\u{442}\u{438}",
                "\u{422}\u{435}\u{43c}\u{430}",
            ]
        } else {
            [
                "Host preview",
                "Appearance",
                "Search",
                "Reduced motion",
                "Apply",
                "Theme",
            ]
        };
        self.label(
            inter,
            "B-nix Desktop",
            self.rect(20, 7, 200, 24),
            tokens::BUTTON,
            theme.text,
        )?;
        self.label(
            inter,
            words[0],
            self.rect(1070, 7, 190, 24),
            tokens::BODY,
            theme.secondary_text,
        )?;
        for (index, (label, bounds)) in ["F", ">_", "S"].into_iter().zip(slots.dock).enumerate() {
            let color = if index == 2 {
                theme.selection.foreground
            } else {
                theme.text
            };
            self.label(mono, label, inset_slot(bounds, 11, 12), tokens::CODE, color)?;
        }
        if let Some(menu) = slots.menu {
            for (index, (label, bounds)) in ["Settings", "Files", "Terminal"]
                .into_iter()
                .zip(menu)
                .enumerate()
            {
                let color = if index == 0 {
                    theme.selection.foreground
                } else {
                    theme.text
                };
                self.label(inter, label, inset_slot(bounds, 12, 7), tokens::BODY, color)?;
            }
        }
        self.label(
            inter,
            words[1],
            self.rect(356, 169, 348, 32),
            tokens::HEADING,
            theme.text,
        )?;
        self.label(
            inter,
            words[5],
            self.rect(357, 259, 210, 24),
            tokens::BODY,
            theme.text,
        )?;
        let search = self.rect(356, 207, 402, 37);
        self.control(
            Control::TextField { invalid: false },
            search,
            theme,
            Interaction::Rest,
            true,
        );
        self.label(
            inter,
            words[2],
            self.rect(370, 214, 376, 24),
            tokens::BODY,
            theme.secondary_text,
        )?;
        let menu = self.rect(356, 288, 246, 73);
        self.control(Control::Menu, menu, theme, Interaction::Rest, false);
        self.control(
            Control::MenuItem { selected: true },
            self.rect(361, 294, 236, 31),
            theme,
            Interaction::Rest,
            false,
        );
        let theme_name = match (self.profile.mode, self.profile.uk) {
            (Mode::Dark, true) => "\u{422}\u{435}\u{43c}\u{43d}\u{430}",
            (Mode::Light, true) => "\u{421}\u{432}\u{456}\u{442}\u{43b}\u{430}",
            (Mode::Dark, false) => "Dark",
            (Mode::Light, false) => "Light",
            (Mode::HighContrast, _) => "High contrast",
        };
        self.label(
            inter,
            theme_name,
            self.rect(370, 300, 216, 24),
            tokens::BODY,
            theme.selection.foreground,
        )?;
        self.label(
            inter,
            "Silver Birch",
            self.rect(370, 332, 210, 24),
            tokens::BODY,
            theme.text,
        )?;
        self.label(
            inter,
            words[3],
            self.rect(357, 394, 252, 24),
            tokens::BODY,
            theme.text,
        )?;
        self.control(
            Control::Switch { checked: true },
            self.rect(664, 390, 52, 28),
            theme,
            Interaction::Rest,
            false,
        );
        self.control(
            Control::Button { primary: true },
            self.rect(356, 464, 156, 36),
            theme,
            Interaction::Rest,
            false,
        );
        self.label(
            inter,
            words[4],
            self.rect(369, 471, 140, 24),
            tokens::BUTTON,
            theme.accent.foreground,
        )?;
        self.label(
            mono,
            "B-nix / UTF-8",
            self.rect(729, 498, 196, 24),
            tokens::CODE,
            theme.secondary_text,
        )?;
        Ok(())
    }

    fn control(
        &mut self,
        control: Control,
        rect: Rect,
        theme: Theme,
        state: Interaction,
        focused: bool,
    ) {
        let mut style = control.style(theme, state, focused);
        style.radius = (style.radius * self.profile.scale).div_ceil(2);
        control.paint(self.surface, rect, rect, style);
    }

    fn label(
        &mut self,
        face: &mut Face,
        text: &str,
        bounds: Rect,
        style: tokens::TextStyle,
        color: Color,
    ) -> crate::Result {
        if self.paint_text(face, text, bounds, style, color)? {
            return Err(format!("preview label exceeds its bounds: {text:?}").into());
        }
        Ok(())
    }

    fn paint_text(
        &mut self,
        face: &mut Face,
        text: &str,
        bounds: Rect,
        style: tokens::TextStyle,
        color: Color,
    ) -> crate::Result<bool> {
        let settings = self.text_options(bounds, style);
        let layout = face
            .layout(text, settings)
            .map_err(|error| format!("preview text: {error:?}"))?;
        self.paint_glyphs(face, &layout, bounds, bounds, settings.pixels, color)?;
        Ok(layout.clipped)
    }

    fn paint_edit_text(
        &mut self,
        face: &mut Face,
        run: EditText<'_>,
        bounds: Rect,
        style: tokens::TextStyle,
    ) -> crate::Result<EditHit> {
        let theme = self.profile.mode.theme();
        let settings = self.text_options(bounds, style);
        let display = display_text(face, run);
        let layout = face
            .layout_with_carets(&display.text, settings)
            .map_err(|error| format!("preview editable text: {error:?}"))?;
        if let Some(selected) = layout.selection_rects(display.selection).next() {
            let x = u32::from(selected.x);
            let width = u32::from(selected.width);
            let area = |start, width| Rect {
                x: bounds.x + start as i32,
                width,
                ..bounds
            };
            let background = Rect {
                y: bounds.y + selected.top as i32,
                height: u32::from(selected.height).min(bounds.height),
                ..area(x, width)
            };
            self.surface
                .fill_rounded(background, 0, rgb(theme.selection.background), bounds);
            for (clip, color) in [
                (area(0, x), theme.text),
                (area(x, width), theme.selection.foreground),
                (area(x + width, bounds.width - x - width), theme.text),
            ] {
                if clip.width != 0 {
                    self.paint_glyphs(face, layout.layout(), bounds, clip, settings.pixels, color)?;
                }
            }
        } else {
            self.paint_glyphs(
                face,
                layout.layout(),
                bounds,
                bounds,
                settings.pixels,
                theme.text,
            )?;
        }
        if let Some(caret) = display.caret.and_then(|byte| layout.caret_at(byte)) {
            let caret = Rect {
                x: bounds.x + u32::from(caret.x).min(bounds.width.saturating_sub(1)) as i32,
                y: bounds.y + caret.top as i32 + 1,
                width: 1,
                height: u32::from(caret.height).saturating_sub(2),
            };
            self.surface.fill_rounded(caret, 0, rgb(theme.text), bounds);
        }
        Ok(EditHit {
            layout,
            offsets: display.offsets,
        })
    }

    fn text_options(&self, bounds: Rect, style: tokens::TextStyle) -> Options {
        let scale = self.profile.scale;
        let px = (style.size * scale).div_ceil(2) as u16;
        Options {
            pixels: px,
            width: bounds.width as u16,
            line_height: (style.line_height * scale).div_ceil(2) as u16,
            max_lines: 1,
            align: Align::Start,
            overflow: Overflow::Clip,
        }
    }

    fn paint_glyphs(
        &mut self,
        face: &mut Face,
        layout: &bnix_text_layout::Layout,
        bounds: Rect,
        clip: Rect,
        px: u16,
        color: Color,
    ) -> crate::Result {
        for glyph in &layout.glyphs {
            let bitmap = face
                .rasterize(glyph.character, px)
                .map_err(|error| format!("preview glyph: {error:?}"))?;
            let m = bitmap.metrics;
            if m.width == 0 || m.height == 0 {
                continue;
            }
            let rgba: Vec<u8> = bitmap
                .alpha
                .iter()
                .flat_map(|&alpha| {
                    let premul = rgb(color)
                        .map(|value| ((u16::from(value) * u16::from(alpha) + 127) / 255) as u8);
                    [premul[0], premul[1], premul[2], alpha]
                })
                .collect();
            let layout = Layout::new(
                m.width as u32,
                m.height as u32,
                m.width * 4,
                PixelFormat::Rgba8888,
            )
            .map_err(|error| format!("preview glyph layout: {error:?}"))?;
            let glyph_surface = Surface::new(layout, &rgba)
                .map_err(|error| format!("preview glyph surface: {error:?}"))?;
            self.surface.composite_over(
                glyph_surface,
                bounds.x + i32::from(glyph.x) + m.xmin,
                bounds.y + glyph.baseline as i32 - m.height as i32 - m.ymin,
                clip,
            );
        }
        Ok(())
    }
}

fn inset_slot(bounds: Coverage, x: u32, y: u32) -> Rect {
    Rect {
        x: (bounds.x + x) as i32,
        y: (bounds.y + y) as i32,
        width: bounds.width - x,
        height: bounds.height - y,
    }
}

fn rgb(c: Color) -> [u8; 3] {
    [c.red, c.green, c.blue]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editable_text_maps_substitutions_and_paints_selection_and_caret() {
        let mut face = Face::from_bytes(include_bytes!(
            "../../assets/fonts/JetBrainsMono-Regular.ttf"
        ))
        .unwrap();
        let text = "A\t\u{10ffff}\u{457} ";
        let run = || EditText {
            text,
            selection: 1..8,
            caret: Some(text.len()),
        };
        let display = display_text(&face, run());
        assert_eq!(display.text, "A\u{a0}?\u{457}\u{a0}");
        assert_eq!(display.selection, 1..6);
        assert_eq!(display.caret, Some(8));
        let profile = Profile {
            name: "selection-test",
            mode: Mode::Dark,
            uk: false,
            scale: 2,
        };
        let surface_layout = Layout::new(100, 30, 400, PixelFormat::Rgba8888).unwrap();
        let bounds = Rect {
            x: 3,
            y: 4,
            width: 70,
            height: 20,
        };
        let mut pixels = vec![0; surface_layout.required_bytes()];
        let (selection_x, caret_x) = {
            let mut surface = SurfaceMut::new(surface_layout, &mut pixels).unwrap();
            let mut paint = Paint {
                surface: &mut surface,
                profile: &profile,
            };
            let map = face
                .layout_with_carets(&display.text, paint.text_options(bounds, tokens::CODE))
                .unwrap();
            let selection = map.selection_rects(display.selection).next().unwrap();
            let caret = map.caret_at(display.caret.unwrap()).unwrap();
            paint
                .paint_edit_text(&mut face, run(), bounds, tokens::CODE)
                .unwrap();
            (
                bounds.x as usize + usize::from(selection.x),
                bounds.x as usize + usize::from(caret.x),
            )
        };
        let pixel = |x: usize, y: usize| &pixels[(y * 100 + x) * 4..][..3];
        let theme = profile.mode.theme();
        assert_eq!(pixel(selection_x, 4), rgb(theme.selection.background));
        assert_eq!(pixel(caret_x, 5), rgb(theme.text));
        assert_eq!(pixel(selection_x, 3), [0; 3]);
        assert_eq!(pixel(caret_x + 1, 5), [0; 3]);

        pixels.fill(0);
        let mut surface = SurfaceMut::new(surface_layout, &mut pixels).unwrap();
        let mut paint = Paint {
            surface: &mut surface,
            profile: &profile,
        };
        let clipped = Rect { width: 8, ..bounds };
        paint
            .paint_edit_text(&mut face, run(), clipped, tokens::CODE)
            .unwrap();
        assert!(pixels.iter().all(|&byte| byte == 0));
    }
}
