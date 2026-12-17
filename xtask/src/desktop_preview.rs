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
        let scale = self.profile.scale;
        let px = (style.size * scale).div_ceil(2) as u16;
        let settings = Options {
            pixels: px,
            width: bounds.width as u16,
            line_height: (style.line_height * scale).div_ceil(2) as u16,
            max_lines: 1,
            align: Align::Start,
            overflow: Overflow::Clip,
        };
        let layout = face
            .layout(text, settings)
            .map_err(|error| format!("preview text: {error:?}"))?;
        for glyph in layout.glyphs {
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
                bounds,
            );
        }
        Ok(layout.clipped)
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
