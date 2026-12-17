use std::time::{SystemTime, UNIX_EPOCH};

use bnix_render::{
    Layout, PixelFormat, Rect, Surface, SurfaceMut,
    desktop_art::{Icon, paint_icon},
    presentation::{OutputBuffer, OutputFormat},
    scale::Point,
    scene::{Layer, shell},
    thumbnail::{Access, Tile},
    window_chrome::{self, TITLEBAR_HEIGHT, Titlebar},
    window_stack::Window,
};
use bnix_text_layout::Face;
use bnix_ui_theme::{
    Color, Mode, Theme,
    controls::{Control, Interaction},
    tokens,
};

use super::{
    APP_COUNT, APP_HEIGHT, APP_WIDTH, App, Command, HEIGHT, Overlay, Session, Target, WIDTH,
    WorkspaceDirection, WorkspaceId, app_from_id,
    arrangement::{compact_fit, workspace_tab},
    failure, workspace_panel,
};
use crate::desktop_preview::{EditHit, EditText, Paint, Profile, rgb};

const WALL_WIDTH: usize = 640;
const WALL_HEIGHT: usize = 360;
const WALL_BYTES: usize = WALL_WIDTH * WALL_HEIGHT * 3;
const LIGHT: &[u8; WALL_BYTES] = include_bytes!("../../../../assets/wallpapers/host/light.rgb");
const DARK: &[u8; WALL_BYTES] = include_bytes!("../../../../assets/wallpapers/host/dark.rgb");
const LEAF: &[u8; 4096] = include_bytes!("../../../../assets/wallpapers/host/leaf.alpha");

pub(super) struct Renderer {
    inter: Face,
    mono: Face,
    scratch: Vec<u8>,
    packed: Vec<u8>,
    compact_canvas: Vec<u8>,
    wallpaper: Option<(Mode, Vec<u8>)>,
}

impl Renderer {
    pub(super) fn new() -> crate::Result<Self> {
        Ok(Self {
            inter: Face::from_bytes(include_bytes!("../../../../assets/fonts/Inter-Regular.ttf"))
                .map_err(failure)?,
            mono: Face::from_bytes(include_bytes!(
                "../../../../assets/fonts/JetBrainsMono-Regular.ttf"
            ))
            .map_err(failure)?,
            scratch: vec![0; WIDTH as usize * HEIGHT as usize * 4],
            packed: vec![0; WIDTH as usize * HEIGHT as usize * 4],
            compact_canvas: Vec::new(),
            wallpaper: None,
        })
    }

    pub(super) fn installer_panel(
        &mut self,
        mode: Mode,
        draw: impl FnOnce(&mut Ui<'_, '_>) -> crate::Result,
    ) -> crate::Result<&[u8]> {
        let profile = Profile {
            name: "installer",
            mode,
            uk: false,
            scale: 2,
        };
        let theme = mode.theme();
        let image = Layout::new(WIDTH, HEIGHT, WIDTH as usize * 4, PixelFormat::Rgba8888)
            .map_err(failure)?;
        let mut surface = SurfaceMut::new(image, &mut self.scratch).map_err(failure)?;
        let full = rect(0, 0, WIDTH, HEIGHT);
        let frame = rect(268, 86, 744, 548);
        let interior = rect(269, 87, 742, 546);
        surface.fill_rounded(full, 0, rgb(theme.background), full);
        surface.fill_rounded(frame, 20, rgb(theme.border), full);
        surface.fill_rounded(interior, 19, rgb(theme.elevated), full);
        let mut ui = Ui {
            painter: Paint {
                surface: &mut surface,
                profile: &profile,
            },
            inter: &mut self.inter,
            mono: &mut self.mono,
            origin: (304, 115),
            actions: &mut Vec::new(),
            text_hits: None,
        };
        ui.leaf(ui.bounds(0, 0, 43, 43), theme.text)?;
        ui.text("B-nix OS Setup", 60, 8, 590, tokens::HEADING, theme.text)?;
        ui.origin.1 += 86;
        draw(&mut ui)?;
        Ok(&self.scratch)
    }

    pub(super) fn frame(&mut self, session: &mut Session) -> crate::Result<&[u8]> {
        let theme = session.mode.theme();
        let profile = Profile {
            name: "host session",
            mode: session.mode,
            uk: session.uk,
            scale: 2,
        };
        let hides_desktop = matches!(session.overlay, Some(Overlay::Welcome | Overlay::Lock));
        let focused = if hides_desktop {
            None
        } else {
            session.active()
        };
        let windows: Vec<_> = session
            .scene
            .windows()
            .windows()
            .iter()
            .copied()
            .filter(|window| !hides_desktop && window.visible)
            .collect();
        let mut frames = Vec::with_capacity(windows.len());
        for window in windows {
            let app = session
                .app_for(window.id)
                .expect("only host application windows");
            frames.push(self.window_frame(session, &profile, window, app, focused == Some(app))?);
        }
        let layers: Vec<_> = frames
            .iter()
            .map(|frame| {
                Surface::new(frame.layout, &frame.pixels).map(|surface| Layer {
                    window: frame.window.id,
                    surface,
                })
            })
            .collect::<Result<_, _>>()
            .map_err(failure)?;
        if !hides_desktop
            && session.mode != Mode::HighContrast
            && self.wallpaper.as_ref().map(|wall| wall.0) != Some(session.mode)
        {
            let source = if session.mode == Mode::Light {
                LIGHT
            } else {
                DARK
            };
            self.wallpaper = Some((session.mode, upsample(source)));
        }
        let backdrop = self
            .wallpaper
            .as_ref()
            .filter(|wall| wall.0 == session.mode)
            .map(|wall| Surface::new(session.layout, &wall.1))
            .transpose()
            .map_err(failure)?;
        session.refresh_dock()?;
        let chrome = session.shell_layout()?;
        let dock_slots: Vec<_> = session
            .dock
            .visible(&chrome)
            .enumerate()
            .filter(|_| !hides_desktop)
            .map(|(index, entry)| {
                let slot = chrome.dock_app(index as u8).expect("visible Dock slot");
                (*entry, slot)
            })
            .collect();
        let mut surface = SurfaceMut::new(session.layout, &mut self.scratch).map_err(failure)?;
        if hides_desktop {
            let full = rect(0, 0, WIDTH, HEIGHT);
            let panel = rect(0, 0, WIDTH, TITLEBAR_HEIGHT);
            surface.fill_rounded(full, 0, rgb(theme.background), full);
            surface.fill_rounded(panel, 0, rgb(theme.elevated), panel);
        } else {
            let shell = shell::Shell::new(
                chrome,
                shell::Palette {
                    panel: rgb(theme.elevated),
                    dock: rgb(theme.elevated),
                    menu: rgb(theme.elevated),
                    selected: rgb(theme.selection.background),
                },
                shell::Selection::default(),
            )
            .map_err(failure)?
            .with_dock_radius(13);
            session.scene.set_background(rgb(theme.background));
            session.scene.set_shell(Some(shell)).map_err(failure)?;
            // A host frame is requested only after input. Window buffers currently
            // repaint as a batch so Toolkit and shell state share the same revision.
            session.scene.invalidate_output();
            let format = OutputFormat::rgb(0, 8, 16).map_err(failure)?;
            let mut output =
                OutputBuffer::new(WIDTH, HEIGHT, WIDTH as usize * 4, format, &mut self.packed)
                    .map_err(failure)?;
            session
                .scene
                .repaint_with_backdrop(&layers, None, &[], backdrop, &mut surface, &mut output)
                .map_err(failure)?;
        }
        let mut ui = Ui {
            painter: Paint {
                surface: &mut surface,
                profile: &profile,
            },
            inter: &mut self.inter,
            mono: &mut self.mono,
            origin: (0, 0),
            actions: &mut Vec::new(),
            text_hits: None,
        };
        let uk = session.uk;
        let local = |english, ukrainian| if uk { ukrainian } else { english };

        ui.leaf(rect(10, 6, 24, 24), theme.text)?;
        ui.text(
            focused.map_or(local("B-nix Desktop", "\u{420}\u{43e}\u{431}\u{43e}\u{447}\u{438}\u{439} \u{441}\u{442}\u{456}\u{43b} B-nix"), |app| app.title(uk)),
            44,
            9,
            240,
            tokens::BUTTON,
            theme.text,
        )?;
        let painted_workspace_tabs = if hides_desktop {
            [None; 2]
        } else {
            workspace_panel::tabs(&session.workspaces)
        };
        for (index, workspace) in painted_workspace_tabs.into_iter().enumerate() {
            let Some(workspace) = workspace else { continue };
            let tab = workspace_tab(index);
            let active = session.workspaces.active() == workspace;
            if active {
                ui.painter
                    .surface
                    .fill_rounded(tab, 6, rgb(theme.selection.background), tab);
            }
            ui.text(
                &workspace_panel::label(&session.workspaces, workspace, uk),
                tab.x as u32 + 10,
                10,
                tab.width - 20,
                tokens::CAPTION,
                if active {
                    theme.selection.foreground
                } else {
                    theme.text
                },
            )?;
        }
        ui.text(
            local("Host preview", "\u{41f}\u{435}\u{440}\u{435}\u{433}\u{43b}\u{44f}\u{434} \u{43d}\u{430} \u{445}\u{43e}\u{441}\u{442}\u{456}"),
            584,
            10,
            125,
            tokens::CAPTION,
            theme.secondary_text,
        )?;
        ui.text(
            local(
                "Notifications",
                "\u{421}\u{43f}\u{43e}\u{432}\u{456}\u{449}\u{435}\u{43d}\u{43d}\u{44f}",
            ),
            1046,
            10,
            104,
            tokens::CAPTION,
            theme.text,
        )?;
        ui.text(
            local(
                "Controls",
                "\u{41a}\u{435}\u{440}\u{443}\u{432}\u{430}\u{43d}\u{43d}\u{44f}",
            ),
            1164,
            10,
            108,
            tokens::CAPTION,
            theme.text,
        )?;
        if session.clock.is_some() {
            ui.text(
                &format!("{} UTC", utc_clock(true)),
                947,
                10,
                86,
                tokens::CAPTION,
                theme.secondary_text,
            )?;
        }
        for (entry, slot) in dock_slots {
            let app = app_from_id(entry.app).ok_or("preview Dock entry has no application")?;
            let accent = focused == Some(app);
            let color = if accent {
                theme.selection.foreground
            } else {
                theme.text
            };
            if accent {
                let active = rect(slot.x + 2, slot.y + 1, slot.width - 4, slot.height - 2);
                ui.painter.surface.fill_rounded(
                    active,
                    10,
                    rgb(theme.selection.background),
                    active,
                );
            }
            ui.icon(app, slot.x + 6, slot.y + 4)?;
            if entry.running_windows != 0 {
                let dot = rect(slot.x + 20, slot.y + 39, 4, 3);
                ui.painter.surface.fill_rounded(dot, 1, rgb(color), dot);
            }
        }
        session.overlay_map.clear();
        if let Some(overlay) = session.overlay {
            draw_overlay(&mut ui, session, overlay, &layers)?;
        } else if let Some(notice) = session.notice_toast() {
            let bounds = super::notices::TOAST_BOUNDS;
            ui.painter
                .surface
                .fill_rounded(bounds, 14, rgb(theme.border), bounds);
            let inner = Rect {
                x: bounds.x + 1,
                y: bounds.y + 1,
                width: bounds.width - 2,
                height: bounds.height - 2,
            };
            ui.painter
                .surface
                .fill_rounded(inner, 13, rgb(theme.elevated), bounds);
            ui.origin = (bounds.x as u32 + 17, bounds.y as u32 + 10);
            ui.text(notice.title, 0, 0, 360, tokens::BUTTON, theme.text)?;
            ui.text(notice.body, 0, 26, 360, tokens::BODY, theme.secondary_text)?;
        }
        session.painted_workspace_tabs = painted_workspace_tabs;
        Ok(&self.scratch)
    }

    fn window_frame(
        &mut self,
        session: &mut Session,
        profile: &Profile,
        window: Window,
        app: App,
        focused: bool,
    ) -> crate::Result<Frame> {
        let (width, height) = (window.bounds.width, window.bounds.height);
        let layout = Layout::new(width, height, width as usize * 4, PixelFormat::Rgba8888)
            .map_err(failure)?;
        let mut pixels = vec![0; layout.required_bytes()];
        let mut surface = SurfaceMut::new(layout, &mut pixels).map_err(failure)?;
        let theme = profile.mode.theme();
        let whole = rect(0, 0, width, height);
        let inner = rect(1, 1, width - 2, height - 2);
        surface.fill_rounded(whole, 16, rgb(theme.border), whole);
        surface.fill_rounded(inner, 15, rgb(theme.elevated), whole);
        let cap = rect(1, 1, width - 2, TITLEBAR_HEIGHT + 16);
        let title_clip = rect(0, 0, width, TITLEBAR_HEIGHT);
        let header = if focused {
            theme.secondary_background
        } else {
            theme.elevated
        };
        surface.fill_rounded(cap, 15, rgb(header), title_clip);
        let line = rect(1, TITLEBAR_HEIGHT - 1, width - 2, 1);
        surface.fill_rounded(line, 0, rgb(theme.border), whole);
        if session.windows[app.offset()]
            .is_some_and(|record| record.placement.mode() == window_chrome::Mode::Floating)
        {
            for i in 0..3 {
                let grip = rect(width - 14 + i * 3, height - 7 - i * 2, 2, 2);
                surface.fill_rounded(grip, 1, rgb(theme.secondary_text), whole);
            }
        }
        let title = Titlebar::new(
            width,
            TITLEBAR_HEIGHT,
            session.side,
            session.windows[app.offset()]
                .is_some_and(|record| record.placement.mode() != window_chrome::Mode::Floating),
        )
        .map_err(failure)?;
        let actions = &mut session.action_maps[app.offset()];
        actions.clear();
        let text_hits = if app == App::Editor {
            session.editor_hits.clear();
            Some(&mut session.editor_hits)
        } else {
            None
        };
        let mut ui = Ui {
            painter: Paint {
                surface: &mut surface,
                profile,
            },
            inter: &mut self.inter,
            mono: &mut self.mono,
            origin: (0, 0),
            actions,
            text_hits,
        };
        let label_start = if session.side == window_chrome::Side::Left {
            112
        } else {
            16
        };
        ui.text(
            app.title(session.uk),
            label_start,
            9,
            width - 148,
            tokens::BUTTON,
            theme.text,
        )?;
        for button in title.buttons() {
            let (symbol, color) = match button.control {
                window_chrome::Control::Close => ("x", theme.destructive),
                window_chrome::Control::Minimize => ("-", theme.secondary_text),
                window_chrome::Control::Maximize => ("+", theme.text),
                window_chrome::Control::Restore => ("=", theme.text),
            };
            let background = rect(button.bounds.x + 4, 7, 24, 22);
            ui.painter
                .surface
                .fill_rounded(background, 6, rgb(theme.secondary_background), whole);
            ui.text(symbol, button.bounds.x + 12, 9, 16, tokens::BUTTON, color)?;
        }
        if width >= APP_WIDTH {
            ui.origin = (20, TITLEBAR_HEIGHT + 15);
            session.apps.draw(app, &mut ui)?;
        } else {
            // A compact window uses the complete application canvas. The
            // frame and title controls stay at the regular logical size.
            let canvas_layout = Layout::new(
                APP_WIDTH,
                APP_HEIGHT,
                APP_WIDTH as usize * 4,
                PixelFormat::Rgba8888,
            )
            .map_err(failure)?;
            self.compact_canvas
                .resize(canvas_layout.required_bytes(), 0);
            let Ui {
                inter,
                mono,
                actions,
                text_hits,
                ..
            } = ui;
            {
                let mut body =
                    SurfaceMut::new(canvas_layout, &mut self.compact_canvas).map_err(failure)?;
                let canvas_bounds = rect(0, 0, APP_WIDTH, APP_HEIGHT);
                body.fill_rounded(canvas_bounds, 0, rgb(theme.elevated), canvas_bounds);
                let mut body_ui = Ui {
                    painter: Paint {
                        surface: &mut body,
                        profile,
                    },
                    inter,
                    mono,
                    origin: (20, TITLEBAR_HEIGHT + 15),
                    actions,
                    text_hits,
                };
                session.apps.draw(app, &mut body_ui)?;
            }
            let source = Surface::new(canvas_layout, &self.compact_canvas).map_err(failure)?;
            let origin = Point {
                x: 1,
                y: TITLEBAR_HEIGHT,
            };
            let fit = compact_fit(width).ok_or("empty compact application canvas")?;
            surface
                .copy_width_fit(source, origin, origin, fit)
                .map_err(failure)?;
        }
        Ok(Frame {
            window,
            layout,
            pixels,
        })
    }
}

struct Frame {
    window: Window,
    layout: Layout,
    pixels: Vec<u8>,
}

pub(super) struct EditorHit {
    pub(super) bounds: Rect,
    source_start: usize,
    hit: EditHit,
}

impl EditorHit {
    pub(super) fn source_at(&self, x: u32, y: u32) -> Option<usize> {
        if !super::contains(self.bounds, x, y) {
            return None;
        }
        self.nearest_source_at(x, y)
    }

    pub(super) fn vertical_distance(&self, y: u32) -> u32 {
        let top = self.bounds.y as u32;
        y.abs_diff(y.clamp(top, top + self.bounds.height - 1))
    }

    pub(super) fn nearest_source_at(&self, x: u32, y: u32) -> Option<usize> {
        let offset = self
            .hit
            .source_at(x as i32 - self.bounds.x, y as i32 - self.bounds.y)?;
        self.source_start.checked_add(offset)
    }
}

pub(super) struct Ui<'a, 'b> {
    painter: Paint<'a, 'b>,
    inter: &'a mut Face,
    mono: &'a mut Face,
    origin: (u32, u32),
    actions: &'a mut Vec<Target<u8>>,
    text_hits: Option<&'a mut Vec<EditorHit>>,
}

impl Ui<'_, '_> {
    pub(super) fn theme(&self) -> Theme {
        self.painter.profile.mode.theme()
    }

    pub(super) fn locale_uk(&self) -> bool {
        self.painter.profile.uk
    }

    fn bounds(&self, x: u32, y: u32, w: u32, h: u32) -> Rect {
        rect(self.origin.0 + x, self.origin.1 + y, w, h)
    }

    pub(super) fn text(
        &mut self,
        text: &str,
        x: u32,
        y: u32,
        w: u32,
        style: tokens::TextStyle,
        color: Color,
    ) -> crate::Result {
        let bounds = self.bounds(x, y, w, style.line_height);
        let face = match style.face {
            tokens::Typeface::Inter => &mut self.inter,
            tokens::Typeface::JetBrainsMono => &mut self.mono,
        };
        let printable = text
            .chars()
            .map(|character| {
                if face.supports(character) {
                    character
                } else {
                    '?'
                }
            })
            .collect::<String>();
        self.painter
            .paint_text(face, &printable, bounds, style, color)?;
        Ok(())
    }

    pub(super) fn edit_text(
        &mut self,
        run: EditText<'_>,
        (x, y, width): (u32, u32, u32),
        style: tokens::TextStyle,
        source_start: Option<usize>,
    ) -> crate::Result {
        let bounds = self.bounds(x, y, width, style.line_height);
        let face = match style.face {
            tokens::Typeface::Inter => &mut self.inter,
            tokens::Typeface::JetBrainsMono => &mut self.mono,
        };
        let hit = self.painter.paint_edit_text(face, run, bounds, style)?;
        if let (Some(hits), Some(source_start)) = (&mut self.text_hits, source_start) {
            hits.push(EditorHit {
                bounds,
                hit,
                source_start,
            });
        }
        Ok(())
    }

    pub(super) fn edit_field(
        &mut self,
        run: EditText<'_>,
        (x, y, width): (u32, u32, u32),
        action: u8,
    ) -> crate::Result {
        let bounds = self.bounds(x, y, width, 34);
        self.painter.control(
            Control::TextField { invalid: false },
            bounds,
            self.theme(),
            Interaction::Rest,
            run.caret.is_some(),
        );
        self.edit_text(run, (x + 10, y + 7, width - 20), tokens::BODY, None)?;
        self.actions.push(Target { bounds, action });
        Ok(())
    }

    pub(super) fn field(&mut self, value: &str, x: u32, y: u32, w: u32) -> crate::Result {
        let bounds = self.bounds(x, y, w, 34);
        let theme = self.theme();
        self.painter.control(
            Control::TextField { invalid: false },
            bounds,
            theme,
            Interaction::Rest,
            false,
        );
        self.text(value, x + 10, y + 7, w - 20, tokens::BODY, theme.text)
    }

    pub(super) fn button(
        &mut self,
        caption: &str,
        x: u32,
        y: u32,
        w: u32,
        action: u8,
        selected: bool,
    ) -> crate::Result {
        let bounds = self.control(caption, x, y, w, selected, false)?;
        self.actions.push(Target { bounds, action });
        Ok(())
    }

    fn control(
        &mut self,
        caption: &str,
        x: u32,
        y: u32,
        w: u32,
        selected: bool,
        focused: bool,
    ) -> crate::Result<Rect> {
        let bounds = self.bounds(x, y, w, 34);
        let theme = self.theme();
        self.painter.control(
            Control::Button { primary: selected },
            bounds,
            theme,
            Interaction::Rest,
            focused,
        );
        self.text(
            caption,
            x + 10,
            y + 7,
            w - 20,
            tokens::BUTTON,
            if selected {
                theme.accent.foreground
            } else {
                theme.text
            },
        )?;
        Ok(bounds)
    }

    fn leaf(&mut self, destination: Rect, color: Color) -> crate::Result {
        let mut pixels = vec![0; destination.width as usize * destination.height as usize * 4];
        for (index, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (
                index % destination.width as usize,
                index / destination.width as usize,
            );
            let alpha = LEAF
                [y * 64 / destination.height as usize * 64 + x * 64 / destination.width as usize];
            let [r, g, b] =
                rgb(color).map(|channel| (u16::from(channel) * u16::from(alpha) / 255) as u8);
            *pixel = [r, g, b, alpha];
        }
        let layout = Layout::new(
            destination.width,
            destination.height,
            destination.width as usize * 4,
            PixelFormat::Rgba8888,
        )
        .map_err(failure)?;
        self.painter.surface.composite_over(
            Surface::new(layout, &pixels).map_err(failure)?,
            destination.x,
            destination.y,
            destination,
        );
        Ok(())
    }

    fn icon(&mut self, app: App, x: u32, y: u32) -> crate::Result {
        let icon = match app {
            App::Files => Icon::Files,
            App::Terminal => Icon::Terminal,
            App::Settings => Icon::Settings,
            App::Store => Icon::Store,
            App::Calculator => Icon::Calculator,
            App::Editor => Icon::Editor,
            App::Monitor => Icon::Monitor,
        };
        paint_icon(self.painter.surface, icon, (x as i32, y as i32), 32).map_err(failure)?;
        Ok(())
    }
}

pub(super) fn overlay_rect(overlay: Overlay) -> Rect {
    match overlay {
        Overlay::Launcher => rect(16, 49, 408, 424),
        Overlay::Controls => rect(862, 49, 402, 500),
        Overlay::Overview => rect(170, 58, 940, 584),
        Overlay::WorkspaceName => rect(415, 190, 450, 227),
        Overlay::WorkspaceManager | Overlay::WorkspaceOrder(_) => rect(360, 89, 560, 500),
        Overlay::WorkspaceTransfer(_) => rect(360, 105, 560, 430),
        Overlay::Notifications => rect(862, 49, 402, 376),
        Overlay::Welcome | Overlay::Lock => rect(396, 101, 488, 476),
    }
}

fn overview_title(uk: bool) -> &'static str {
    if uk {
        "\u{41e}\u{433}\u{43b}\u{44f}\u{434} \u{432}\u{456}\u{43a}\u{43e}\u{43d}"
    } else {
        "Window Overview"
    }
}

fn draw_overview(
    ui: &mut Ui<'_, '_>,
    session: &mut Session,
    clip: Rect,
    layers: &[Layer<'_>],
) -> crate::Result {
    const COLUMNS: usize = 3;
    const _: () = assert!(APP_COUNT <= COLUMNS * 3);

    let theme = ui.theme();
    let workspace = session.workspaces.active();
    let stack = session.scene.windows();
    let focused = stack.focused();
    let cards = session
        .workspaces
        .overview(stack, workspace)
        .map_err(failure)?
        .rev()
        .filter(|window| window.visible);
    for (index, window) in cards.enumerate() {
        let app = App::ALL
            .into_iter()
            .find(|app| session.windows[app.offset()].is_some_and(|entry| entry.id == window.id))
            .expect("only host application windows");
        let x = (index % COLUMNS) as u32 * 304;
        let y = 46 + (index / COLUMNS) as u32 * 170;
        let bounds = ui.bounds(x, y, 292, 158);
        let action = Command::ActivateOverview(workspace, window.id);
        let is_active = focused == Some(window.id);
        ui.painter.control(
            Control::Button { primary: is_active },
            bounds,
            theme,
            Interaction::Rest,
            session.overlay_focus == Some(action),
        );
        ui.text(
            app.title(session.uk),
            x + 10,
            y + 7,
            bounds.width - 20,
            tokens::BUTTON,
            if is_active {
                theme.accent.foreground
            } else {
                theme.text
            },
        )?;
        let thumbnail = ui.bounds(x + 8, y + 32, bounds.width - 16, 118);
        let tile =
            Tile::new(workspace, window.id, thumbnail, rgb(theme.background)).map_err(failure)?;
        // The host session creates and owns all of these current frames.
        tile.paint(
            ui.painter.surface,
            &session.workspaces,
            stack,
            Access::Allowed,
            clip,
            |id| {
                layers
                    .iter()
                    .find(|layer| layer.window == id)
                    .map(|layer| layer.surface)
            },
        );
        session.overlay_map.push(Target { bounds, action });
    }
    if session.overlay_map.is_empty() {
        ui.text(
            if session.uk {
                "\u{41d}\u{435}\u{43c}\u{430}\u{454} \u{432}\u{456}\u{434}\u{43a}\u{440}\u{438}\u{442}\u{438}\u{445} \u{432}\u{456}\u{43a}\u{43e}\u{43d}"
            } else {
                "No visible windows on this desktop"
            },
            0, 49, clip.width - 40, tokens::BODY, theme.secondary_text,
        )?;
    }
    let name = workspace_panel::label(&session.workspaces, workspace, session.uk);
    ui.text(&name, 320, 7, 176, tokens::BODY, theme.secondary_text)?;
    let action = Command::OpenWorkspaceName(workspace);
    let control = ui.control(
        if session.uk {
            "\u{41f}\u{435}\u{440}\u{435}\u{439}\u{43c}\u{435}\u{43d}\u{443}\u{432}\u{430}\u{442}\u{438} \u{441}\u{442}\u{456}\u{43b}"
        } else {
            "Rename Desktop"
        },
        695, 0, 205, false, session.overlay_focus == Some(action),
    )?;
    session.overlay_map.push(Target {
        bounds: control,
        action,
    });
    let action = Command::Overlay(Overlay::WorkspaceManager);
    let control = ui.control(
        workspace_manager_title(session.uk),
        510,
        0,
        174,
        false,
        session.overlay_focus == Some(action),
    )?;
    session.overlay_map.push(Target {
        bounds: control,
        action,
    });
    Ok(())
}

fn workspace_manager_title(uk: bool) -> &'static str {
    if uk {
        "\u{420}\u{43e}\u{431}\u{43e}\u{447}\u{456} \u{441}\u{442}\u{43e}\u{43b}\u{438}"
    } else {
        "Manage Desktops"
    }
}

fn draw_workspace_manager(ui: &mut Ui<'_, '_>, session: &mut Session) -> crate::Result {
    use bnix_render::workspace::MAX_WORKSPACES;

    let theme = ui.theme();
    let uk = session.uk;
    let local = |english, translation| if uk { translation } else { english };
    let active = session.workspaces.active();
    let stack = session.scene.windows();
    let push = |ui: &mut Ui<'_, '_>,
                targets: &mut Vec<Target<Command>>,
                caption: &str,
                at: (u32, u32, u32),
                action: Command,
                primary: bool|
     -> crate::Result {
        let (x, y, width) = at;
        let bounds = ui.control(
            caption,
            x,
            y,
            width,
            primary,
            session.overlay_focus == Some(action),
        )?;
        targets.push(Target { bounds, action });
        Ok(())
    };

    for (index, id) in session.workspaces.ids().enumerate() {
        let y = 49 + index as u32 * 43;
        let name = workspace_panel::label(&session.workspaces, id, uk);
        push(
            ui,
            &mut session.overlay_map,
            &name,
            (0, y, 352),
            Command::SelectManagedWorkspace(id),
            id == active,
        )?;
        if id != active
            && session
                .workspaces
                .overview(stack, id)
                .map_err(failure)?
                .next()
                .is_none()
        {
            let remove = local(
                "Remove empty",
                "\u{412}\u{438}\u{434}\u{430}\u{43b}\u{438}\u{442}\u{438}",
            );
            push(
                ui,
                &mut session.overlay_map,
                remove,
                (364, y, 155),
                Command::RemoveWorkspace(id),
                false,
            )?;
        }
    }

    if session.workspaces.ids().count() < MAX_WORKSPACES {
        push(
            ui,
            &mut session.overlay_map,
            local(
                "New Desktop",
                "\u{41d}\u{43e}\u{432}\u{438}\u{439} \u{441}\u{442}\u{456}\u{43b}",
            ),
            (0, 395, 174),
            Command::CreateWorkspace,
            false,
        )?;
    }
    push(
        ui,
        &mut session.overlay_map,
        workspace_order_title(uk),
        (195, 395, 195),
        Command::OpenWorkspaceOrder,
        false,
    )?;
    ui.text(
        local(
            "Only inactive, empty desktops can be removed.",
            "\u{412}\u{438}\u{434}\u{430}\u{43b}\u{44f}\u{44e}\u{442}\u{44c}\u{441}\u{44f} \u{442}\u{456}\u{43b}\u{44c}\u{43a}\u{438} \u{43d}\u{435}\u{430}\u{43a}\u{442}\u{438}\u{432}\u{43d}\u{456} \u{43f}\u{43e}\u{440}\u{43e}\u{436}\u{43d}\u{456} \u{441}\u{442}\u{43e}\u{43b}\u{438}.",
        ),
        0, 442, 519, tokens::BODY, theme.secondary_text,
    )?;
    Ok(())
}

fn workspace_order_title(uk: bool) -> &'static str {
    if uk {
        "\u{41f}\u{43e}\u{440}\u{44f}\u{434}\u{43e}\u{43a} \u{441}\u{442}\u{43e}\u{43b}\u{456}\u{432}"
    } else {
        "Reorder Desktops"
    }
}

fn draw_workspace_order(
    ui: &mut Ui<'_, '_>,
    session: &mut Session,
    selected: WorkspaceId,
) -> crate::Result {
    let theme = ui.theme();
    let count = session.workspaces.ids().count();
    let uk = session.uk;
    let local = |english, translation| if uk { translation } else { english };
    let push = |ui: &mut Ui<'_, '_>,
                targets: &mut Vec<Target<Command>>,
                caption: &str,
                at: (u32, u32, u32),
                action: Command,
                primary: bool|
     -> crate::Result {
        let (x, y, width) = at;
        let bounds = ui.control(
            caption,
            x,
            y,
            width,
            primary,
            session.overlay_focus == Some(action),
        )?;
        targets.push(Target { bounds, action });
        Ok(())
    };

    let mut selected_index = None;
    for (index, id) in session.workspaces.ids().enumerate() {
        if id == selected {
            selected_index = Some(index);
        }
        push(
            ui,
            &mut session.overlay_map,
            &workspace_panel::label(&session.workspaces, id, uk),
            (0, 49 + index as u32 * 43, 519),
            Command::SelectOrderedWorkspace(id),
            id == selected,
        )?;
    }
    if let Some(index) = selected_index {
        for (direction, x, text) in [
            (
                WorkspaceDirection::Previous,
                0,
                local(
                    "Move Earlier",
                    "\u{41f}\u{435}\u{440}\u{435}\u{43c}\u{456}\u{441}\u{442}\u{438}\u{442}\u{438} \u{432}\u{438}\u{449}\u{435}",
                ),
            ),
            (
                WorkspaceDirection::Next,
                200,
                local(
                    "Move Later",
                    "\u{41f}\u{435}\u{440}\u{435}\u{43c}\u{456}\u{441}\u{442}\u{438}\u{442}\u{438} \u{43d}\u{438}\u{436}\u{447}\u{435}",
                ),
            ),
        ] {
            if workspace_panel::order_neighbor(index, count, direction).is_some() {
                push(
                    ui,
                    &mut session.overlay_map,
                    text,
                    (x, 395, 187),
                    Command::MoveOrderedWorkspace(selected, direction),
                    false,
                )?;
            }
        }
    }
    ui.text(
        local(
            "Select a desktop, then move it earlier or later.",
            "\u{41e}\u{431}\u{435}\u{440}\u{456}\u{442}\u{44c} \u{441}\u{442}\u{456}\u{43b} \u{456} \u{43f}\u{435}\u{440}\u{435}\u{43c}\u{456}\u{441}\u{442}\u{456}\u{442}\u{44c} \u{439}\u{43e}\u{433}\u{43e} \u{432}\u{438}\u{449}\u{435} \u{430}\u{431}\u{43e} \u{43d}\u{438}\u{436}\u{447}\u{435}.",
        ),
        0, 442, 519, tokens::BODY, theme.secondary_text,
    )?;
    Ok(())
}

fn workspace_transfer_title(uk: bool) -> &'static str {
    if uk {
        "\u{41f}\u{435}\u{440}\u{435}\u{43c}\u{456}\u{441}\u{442}\u{438}\u{442}\u{438} \u{432}\u{456}\u{43a}\u{43d}\u{43e}"
    } else {
        "Move Window"
    }
}

fn draw_workspace_transfer(
    ui: &mut Ui<'_, '_>,
    session: &mut Session,
    transfer: workspace_panel::Transfer,
) -> crate::Result {
    let theme = ui.theme();
    if session.current_workspace_transfer() != Some(transfer) {
        let hint = if session.uk {
            "\u{424}\u{43e}\u{43a}\u{443}\u{441} \u{437}\u{43c}\u{456}\u{43d}\u{438}\u{432}\u{441}\u{44f}. \u{412}\u{456}\u{434}\u{43a}\u{440}\u{438}\u{439}\u{442}\u{435} \u{43f}\u{430}\u{43d}\u{435}\u{43b}\u{44c} \u{437}\u{43d}\u{43e}\u{432}\u{443}."
        } else {
            "Focus changed. Open the panel again."
        };
        return ui.text(hint, 0, 42, 519, tokens::BODY, theme.secondary_text);
    }
    let root = session.scene.windows().focus_root(transfer.leaf).ok();
    if let Some(app) = root.and_then(|id| session.app_for(id)) {
        ui.text(
            app.title(session.uk),
            0,
            42,
            519,
            tokens::BODY,
            theme.secondary_text,
        )?;
    }
    for (index, destination) in session
        .workspaces
        .ids()
        .filter(|id| *id != transfer.source)
        .enumerate()
    {
        let action = Command::TransferWindow(transfer, destination);
        let label = workspace_panel::label(&session.workspaces, destination, session.uk);
        let bounds = ui.control(
            &label,
            0,
            79 + index as u32 * 43,
            519,
            false,
            session.overlay_focus == Some(action),
        )?;
        session.overlay_map.push(Target { bounds, action });
    }
    Ok(())
}

fn draw_workspace_name(ui: &mut Ui<'_, '_>, session: &mut Session, bounds: Rect) -> crate::Result {
    let Some(draft) = &session.workspace_name else {
        return Ok(());
    };
    let theme = ui.theme();
    let width = bounds.width - 40;
    let uk = session.uk;
    let local = |english, translation| if uk { translation } else { english };
    let label = workspace_panel::label(&session.workspaces, draft.workspace, uk);
    ui.text(&label, 0, 39, width, tokens::BODY, theme.secondary_text)?;

    let focused = session.overlay_focus == Some(Command::EditWorkspaceName);
    let field = ui.bounds(0, 79, width, 34);
    ui.painter.control(
        Control::TextField {
            invalid: draft.invalid,
        },
        field,
        theme,
        Interaction::Rest,
        focused,
    );
    let selection = draft.buffer.selection();
    let placeholder = if draft.buffer.text().is_empty() && !focused {
        local(
            "Workspace name",
            "\u{41d}\u{430}\u{437}\u{432}\u{430} \u{441}\u{442}\u{43e}\u{43b}\u{443}",
        )
    } else {
        draft.buffer.text()
    };
    ui.edit_text(
        EditText {
            text: placeholder,
            selection: if focused { selection.range() } else { 0..0 },
            caret: focused.then_some(selection.cursor),
        },
        (10, 86, width - 20),
        tokens::BODY,
        None,
    )?;
    session.overlay_map.push(Target {
        bounds: field,
        action: Command::EditWorkspaceName,
    });
    if draft.invalid {
        ui.text(
            local(
                "Use a single line of 1 to 64 UTF-8 bytes.",
                "\u{412}\u{432}\u{435}\u{434}\u{456}\u{442}\u{44c} \u{43e}\u{434}\u{438}\u{43d} \u{440}\u{44f}\u{434}\u{43e}\u{43a} \u{434}\u{43e} 64 \u{431}\u{430}\u{439}\u{442}\u{456}\u{432} UTF-8.",
            ),
            0, 123, width, tokens::BODY, theme.destructive,
        )?;
    }

    for (index, (caption, action)) in [
        (local("Save name", "\u{417}\u{431}\u{435}\u{440}\u{435}\u{433}\u{442}\u{438} \u{43d}\u{430}\u{437}\u{432}\u{443}"), Command::SaveWorkspaceName(draft.workspace)),
        (local("Restore default name", "\u{421}\u{43a}\u{438}\u{43d}\u{443}\u{442}\u{438} \u{43d}\u{430}\u{437}\u{432}\u{443}"), Command::ResetWorkspaceName(draft.workspace)),
    ].into_iter().enumerate() {
        let bounds = ui.control(caption, index as u32 * 203, 157, 192, index == 0, session.overlay_focus == Some(action))?;
        session.overlay_map.push(Target { bounds, action });
    }
    Ok(())
}

fn draw_overlay(
    ui: &mut Ui<'_, '_>,
    session: &mut Session,
    overlay: Overlay,
    layers: &[Layer<'_>],
) -> crate::Result {
    let theme = ui.theme();
    let bounds = overlay_rect(overlay);
    let uk = session.uk;
    let local = |english, ukrainian| if uk { ukrainian } else { english };
    if let Some(opened) = session
        .overlay_opened
        .filter(|_| !session.reduced && !matches!(overlay, Overlay::Welcome | Overlay::Lock))
    {
        let progress = opened.elapsed().as_millis().min(120) as u32;
        let lift = ((120 - progress) * 8 / 120) as i32;
        if lift != 0 {
            let shadow = Rect {
                y: bounds.y + lift,
                ..bounds
            };
            ui.painter
                .surface
                .fill_rounded(shadow, 18, rgb(theme.border), shadow);
        }
    }
    ui.painter
        .surface
        .fill_rounded(bounds, 17, rgb(theme.border), bounds);
    ui.painter.surface.fill_rounded(
        Rect {
            x: bounds.x + 1,
            y: bounds.y + 1,
            width: bounds.width - 2,
            height: bounds.height - 2,
        },
        16,
        rgb(theme.elevated),
        bounds,
    );
    ui.origin = (bounds.x as u32 + 20, bounds.y as u32 + 18);
    let heading = match overlay {
        Overlay::Launcher => local(
            "Applications",
            "\u{417}\u{430}\u{441}\u{442}\u{43e}\u{441}\u{443}\u{43d}\u{43a}\u{438}",
        ),
        Overlay::Controls => local(
            "Control Center",
            "\u{426}\u{435}\u{43d}\u{442}\u{440} \u{43a}\u{435}\u{440}\u{443}\u{432}\u{430}\u{43d}\u{43d}\u{44f}",
        ),
        Overlay::Overview => overview_title(uk),
        Overlay::WorkspaceManager => workspace_manager_title(uk),
        Overlay::WorkspaceOrder(_) => workspace_order_title(uk),
        Overlay::WorkspaceTransfer(_) => workspace_transfer_title(uk),
        Overlay::WorkspaceName => local(
            "Rename Desktop",
            "\u{41f}\u{435}\u{440}\u{435}\u{439}\u{43c}\u{435}\u{43d}\u{443}\u{432}\u{430}\u{442}\u{438} \u{441}\u{442}\u{456}\u{43b}",
        ),
        Overlay::Notifications => local(
            "Notification Center",
            "\u{426}\u{435}\u{43d}\u{442}\u{440} \u{441}\u{43f}\u{43e}\u{432}\u{456}\u{449}\u{435}\u{43d}\u{44c}",
        ),
        Overlay::Welcome => local(
            "Welcome to B-nix Desktop",
            "\u{412}\u{456}\u{442}\u{430}\u{454}\u{43c}\u{43e} \u{432} B-nix",
        ),
        Overlay::Lock => local(
            "Preview locked",
            "\u{41f}\u{435}\u{440}\u{435}\u{433}\u{43b}\u{44f}\u{434} \u{437}\u{430}\u{431}\u{43b}\u{43e}\u{43a}\u{43e}\u{432}\u{430}\u{43d}\u{43e}",
        ),
    };
    ui.text(
        heading,
        0,
        0,
        bounds.width - 40,
        tokens::HEADING,
        theme.text,
    )?;
    let keyboard_focus = session.overlay_focus;
    let button = |ui: &mut Ui<'_, '_>,
                  controls: &mut Vec<Target<Command>>,
                  caption: &str,
                  row: u32,
                  command,
                  active|
     -> crate::Result {
        let bounds = ui.control(
            caption,
            0,
            row,
            bounds.width - 40,
            active,
            keyboard_focus == Some(command),
        )?;
        controls.push(Target {
            bounds,
            action: command,
        });
        Ok(())
    };
    match overlay {
        Overlay::Launcher => {
            let catalogue = session.catalogue();
            let launcher = session.launcher(&catalogue);
            ui.field(
                if session.query.is_empty() {
                    local("Search applications", "\u{41f}\u{43e}\u{448}\u{443}\u{43a} \u{437}\u{430}\u{441}\u{442}\u{43e}\u{441}\u{443}\u{43d}\u{43a}\u{456}\u{432}")
                } else {
                    &session.query
                },
                0,
                42,
                368,
            )?;
            let apps: Vec<_> = launcher
                .results()
                .filter_map(|item| app_from_id(item.id))
                .collect();
            let selected = launcher.selected();
            for (index, app) in apps.into_iter().enumerate() {
                button(
                    ui,
                    &mut session.overlay_map,
                    app.title(session.uk),
                    90 + index as u32 * 42,
                    Command::Open(app),
                    selected == Some(app.launcher_id()),
                )?;
            }
            if launcher.results().len() == 0 {
                ui.text(
                    local("No matching applications", "\u{417}\u{430}\u{441}\u{442}\u{43e}\u{441}\u{443}\u{43d}\u{43a}\u{456}\u{432} \u{43d}\u{435} \u{437}\u{43d}\u{430}\u{439}\u{434}\u{435}\u{43d}\u{43e}"),
                    0,
                    103,
                    350,
                    tokens::BODY,
                    theme.secondary_text,
                )?;
            }
        }
        Overlay::Controls => {
            let items = [
                (
                    local(
                        "Light appearance",
                        "\u{421}\u{432}\u{456}\u{442}\u{43b}\u{430} \u{442}\u{435}\u{43c}\u{430}",
                    ),
                    Command::Theme(Mode::Light),
                    session.mode == Mode::Light,
                ),
                (
                    local(
                        "Dark appearance",
                        "\u{422}\u{435}\u{43c}\u{43d}\u{430} \u{442}\u{435}\u{43c}\u{430}",
                    ),
                    Command::Theme(Mode::Dark),
                    session.mode == Mode::Dark,
                ),
                (
                    local(
                        "High contrast",
                        "\u{412}\u{438}\u{441}\u{43e}\u{43a}\u{430} \u{43a}\u{43e}\u{43d}\u{442}\u{440}\u{430}\u{441}\u{442}\u{43d}\u{456}\u{441}\u{442}\u{44c}",
                    ),
                    Command::Theme(Mode::HighContrast),
                    session.mode == Mode::HighContrast,
                ),
                (
                    local(
                        "Alternate window controls",
                        "\u{417}\u{43c}\u{456}\u{43d}\u{438}\u{442}\u{438} \u{431}\u{456}\u{43a} \u{43a}\u{43d}\u{43e}\u{43f}\u{43e}\u{43a} \u{432}\u{456}\u{43a}\u{43d}\u{430}",
                    ),
                    Command::Side,
                    session.side == window_chrome::Side::Left,
                ),
                (
                    local(
                        "Reduced Motion",
                        "\u{41c}\u{435}\u{43d}\u{448}\u{435} \u{430}\u{43d}\u{456}\u{43c}\u{430}\u{446}\u{456}\u{439}",
                    ),
                    Command::Motion,
                    session.reduced,
                ),
                (
                    local(
                        "Welcome",
                        "\u{41f}\u{440}\u{438}\u{432}\u{456}\u{442}\u{430}\u{43d}\u{43d}\u{44f}",
                    ),
                    Command::Overlay(Overlay::Welcome),
                    false,
                ),
                (
                    local(
                        "Lock host preview",
                        "\u{417}\u{430}\u{431}\u{43b}\u{43e}\u{43a}\u{443}\u{432}\u{430}\u{442}\u{438} \u{43f}\u{435}\u{440}\u{435}\u{433}\u{43b}\u{44f}\u{434}",
                    ),
                    Command::Overlay(Overlay::Lock),
                    false,
                ),
            ];
            for (index, (label, command, selected)) in items.into_iter().enumerate() {
                button(
                    ui,
                    &mut session.overlay_map,
                    label,
                    45 + index as u32 * 42,
                    command,
                    selected,
                )?;
            }
            if let Some(app) = session.active() {
                use window_chrome::Mode as PlacementMode;
                let mode = session.windows[app.offset()]
                    .expect("active application")
                    .placement
                    .mode();
                for (index, (caption, placement)) in [
                    (
                        local(
                            "Snap left",
                            "\u{41b}\u{456}\u{432}\u{43e}\u{440}\u{443}\u{447}",
                        ),
                        PlacementMode::SnapLeft,
                    ),
                    (
                        local(
                            "Restore",
                            "\u{412}\u{456}\u{434}\u{43d}\u{43e}\u{432}\u{438}\u{442}\u{438}",
                        ),
                        PlacementMode::Floating,
                    ),
                    (
                        local(
                            "Snap right",
                            "\u{41f}\u{440}\u{430}\u{432}\u{43e}\u{440}\u{443}\u{447}",
                        ),
                        PlacementMode::SnapRight,
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    let command = Command::Place(placement);
                    let bounds = ui.control(
                        caption,
                        index as u32 * 122,
                        345,
                        118,
                        mode == placement,
                        keyboard_focus == Some(command),
                    )?;
                    session.overlay_map.push(Target {
                        bounds,
                        action: command,
                    });
                }
            }
            if session.workspaces.ids().count() > 1
                && let Some(transfer) = session.current_workspace_transfer()
            {
                button(
                    ui,
                    &mut session.overlay_map,
                    local(
                        "Move Window\u{2026}",
                        "\u{41f}\u{435}\u{440}\u{435}\u{43c}\u{456}\u{441}\u{442}\u{438}\u{442}\u{438} \u{432}\u{456}\u{43a}\u{43d}\u{43e}\u{2026}",
                    ),
                    387,
                    Command::OpenWorkspaceTransfer(transfer),
                    false,
                )?;
            }
            button(
                ui,
                &mut session.overlay_map,
                overview_title(uk),
                429,
                Command::Overlay(Overlay::Overview),
                false,
            )?;
        }
        Overlay::Overview => draw_overview(ui, session, bounds, layers)?,
        Overlay::WorkspaceName => draw_workspace_name(ui, session, bounds)?,
        Overlay::WorkspaceManager => draw_workspace_manager(ui, session)?,
        Overlay::WorkspaceOrder(selected) => draw_workspace_order(ui, session, selected)?,
        Overlay::WorkspaceTransfer(transfer) => draw_workspace_transfer(ui, session, transfer)?,
        Overlay::Notifications => {
            button(
                ui,
                &mut session.overlay_map,
                local(
                    "Do Not Disturb",
                    "\u{41d}\u{435} \u{442}\u{443}\u{440}\u{431}\u{443}\u{432}\u{430}\u{442}\u{438}",
                ),
                42,
                Command::ToggleDnd,
                session.notices.dnd(),
            )?;
            let mut rows = session.notices.rows().peekable();
            if rows.peek().is_none() {
                ui.text(
                    local("No preview session notifications", "\u{423} \u{446}\u{44c}\u{43e}\u{43c}\u{443} \u{441}\u{435}\u{430}\u{43d}\u{441}\u{456} \u{43d}\u{435}\u{43c}\u{430}\u{454} \u{441}\u{43f}\u{43e}\u{432}\u{456}\u{449}\u{435}\u{43d}\u{44c}"),
                    0,
                    94,
                    360,
                    tokens::BODY,
                    theme.secondary_text,
                )?;
            }
            for (index, notice) in rows.enumerate() {
                let row = 91 + index as u32 * 63;
                ui.text(notice.title, 0, row + 4, 258, tokens::BUTTON, theme.text)?;
                ui.text(
                    notice.body,
                    0,
                    row + 29,
                    360,
                    tokens::BODY,
                    theme.secondary_text,
                )?;
                let command = Command::DismissNotice(notice.id);
                let bounds = ui.control(
                    local(
                        "Dismiss",
                        "\u{417}\u{430}\u{43a}\u{440}\u{438}\u{442}\u{438}",
                    ),
                    264,
                    row,
                    98,
                    false,
                    keyboard_focus == Some(command),
                )?;
                session.overlay_map.push(Target {
                    bounds,
                    action: command,
                });
            }
            button(
                ui,
                &mut session.overlay_map,
                local(
                    "Clear session notifications",
                    "\u{41e}\u{447}\u{438}\u{441}\u{442}\u{438}\u{442}\u{438} \u{441}\u{43f}\u{43e}\u{432}\u{456}\u{449}\u{435}\u{43d}\u{43d}\u{44f} \u{441}\u{435}\u{430}\u{43d}\u{441}\u{443}",
                ),
                287,
                Command::ClearNotices,
                false,
            )?;
        }
        Overlay::Welcome | Overlay::Lock => {
            if overlay == Overlay::Welcome {
                ui.leaf(ui.bounds(168, 57, 112, 112), theme.text)?;
                ui.text(
                    local("Choose how to explore this host session.", "\u{41d}\u{430}\u{43b}\u{430}\u{448}\u{442}\u{443}\u{439}\u{442}\u{435} \u{446}\u{435}\u{439} \u{441}\u{435}\u{430}\u{43d}\u{441} \u{43f}\u{435}\u{440}\u{435}\u{433}\u{43b}\u{44f}\u{434}\u{443}."),
                    0,
                    182,
                    430,
                    tokens::BODY,
                    theme.secondary_text,
                )?;
                button(
                    ui,
                    &mut session.overlay_map,
                    local(
                        "Switch to Ukrainian",
                        "\u{417}\u{43c}\u{456}\u{43d}\u{438}\u{442}\u{438} \u{43c}\u{43e}\u{432}\u{443} \u{43d}\u{430} \u{430}\u{43d}\u{433}\u{43b}\u{456}\u{439}\u{441}\u{44c}\u{43a}\u{443}",
                    ),
                    232,
                    Command::Locale,
                    session.uk,
                )?;
                button(
                    ui,
                    &mut session.overlay_map,
                    if session.mode == Mode::Dark {
                        local(
                            "Light appearance",
                            "\u{421}\u{432}\u{456}\u{442}\u{43b}\u{430} \u{442}\u{435}\u{43c}\u{430}",
                        )
                    } else {
                        local(
                            "Dark appearance",
                            "\u{422}\u{435}\u{43c}\u{43d}\u{430} \u{442}\u{435}\u{43c}\u{430}",
                        )
                    },
                    274,
                    Command::Theme(if session.mode == Mode::Dark {
                        Mode::Light
                    } else {
                        Mode::Dark
                    }),
                    false,
                )?;
                button(
                    ui,
                    &mut session.overlay_map,
                    local(
                        "Reduced Motion",
                        "\u{41c}\u{435}\u{43d}\u{448}\u{435} \u{430}\u{43d}\u{456}\u{43c}\u{430}\u{446}\u{456}\u{439}",
                    ),
                    316,
                    Command::Motion,
                    session.reduced,
                )?;
                button(
                    ui,
                    &mut session.overlay_map,
                    local(
                        "Enter host preview",
                        "\u{41f}\u{43e}\u{447}\u{430}\u{442}\u{438} \u{43f}\u{435}\u{440}\u{435}\u{433}\u{43b}\u{44f}\u{434}",
                    ),
                    390,
                    Command::Dismiss,
                    true,
                )?;
            } else {
                ui.leaf(ui.bounds(185, 58, 78, 78), theme.text)?;
                let clock_style = tokens::TextStyle {
                    size: 58,
                    line_height: 69,
                    ..tokens::HEADING
                };
                ui.text(
                    &utc_clock(session.clock.is_some()),
                    139,
                    151,
                    230,
                    clock_style,
                    theme.text,
                )?;
                ui.text(
                    if session.clock.is_some() {
                        local("UTC · Host preview", "UTC \u{b7} \u{41f}\u{435}\u{440}\u{435}\u{433}\u{43b}\u{44f}\u{434} \u{43d}\u{430} \u{445}\u{43e}\u{441}\u{442}\u{456}")
                    } else {
                        local("UTC · Sample clock", "UTC \u{b7} \u{41f}\u{440}\u{438}\u{43a}\u{43b}\u{430}\u{434} \u{447}\u{430}\u{441}\u{443}")
                    },
                    166,
                    232,
                    220,
                    tokens::BODY,
                    theme.secondary_text,
                )?;
                ui.text(
                    local("The lock view hides all application content.", "\u{415}\u{43a}\u{440}\u{430}\u{43d} \u{431}\u{43b}\u{43e}\u{43a}\u{443}\u{432}\u{430}\u{43d}\u{43d}\u{44f} \u{43f}\u{440}\u{438}\u{445}\u{43e}\u{432}\u{443}\u{454} \u{432}\u{43c}\u{456}\u{441}\u{442} \u{437}\u{430}\u{441}\u{442}\u{43e}\u{441}\u{443}\u{43d}\u{43a}\u{456}\u{432}."),
                    0,
                    290,
                    440,
                    tokens::BODY,
                    theme.secondary_text,
                )?;
                ui.text(
                    local("Resume returns to the same host preview session.", "\u{41f}\u{456}\u{441}\u{43b}\u{44f} \u{440}\u{43e}\u{437}\u{431}\u{43b}\u{43e}\u{43a}\u{443}\u{432}\u{430}\u{43d}\u{43d}\u{44f} \u{446}\u{435}\u{439} \u{441}\u{435}\u{430}\u{43d}\u{441} \u{43f}\u{440}\u{43e}\u{434}\u{43e}\u{432}\u{436}\u{438}\u{442}\u{44c}\u{441}\u{44f}."),
                    0,
                    318,
                    440,
                    tokens::CAPTION,
                    theme.secondary_text,
                )?;
                button(
                    ui,
                    &mut session.overlay_map,
                    local(
                        "Resume host preview",
                        "\u{420}\u{43e}\u{437}\u{431}\u{43b}\u{43e}\u{43a}\u{443}\u{432}\u{430}\u{442}\u{438} \u{43f}\u{435}\u{440}\u{435}\u{433}\u{43b}\u{44f}\u{434}",
                    ),
                    372,
                    Command::Dismiss,
                    true,
                )?;
            }
        }
    }
    Ok(())
}

fn utc_clock(live: bool) -> String {
    if !live {
        return "09:41".into();
    }
    let minutes = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        / 60;
    format!("{:02}:{:02}", minutes / 60 % 24, minutes % 60)
}

fn rect(x: u32, y: u32, width: u32, height: u32) -> Rect {
    Rect {
        x: x as i32,
        y: y as i32,
        width,
        height,
    }
}

fn upsample(rgb: &[u8; WALL_BYTES]) -> Vec<u8> {
    let mut rgba = vec![255; WIDTH as usize * HEIGHT as usize * 4];
    for (y, row) in rgba.chunks_exact_mut(WIDTH as usize * 4).enumerate() {
        let (row_index, fraction_y) = (y / 2, (y % 2) as u32);
        let next_row = (row_index + 1).min(WALL_HEIGHT - 1);
        for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (column, fraction_x) = (x / 2, (x % 2) as u32);
            let next_column = (column + 1).min(WALL_WIDTH - 1);
            for (channel, value) in pixel[..3].iter_mut().enumerate() {
                let at = |r, c| u32::from(rgb[(r * WALL_WIDTH + c) * 3 + channel]);
                let north = at(row_index, column) * (2 - fraction_x)
                    + at(row_index, next_column) * fraction_x;
                let south = at(next_row, column) * (2 - fraction_x)
                    + at(next_row, next_column) * fraction_x;
                *value = ((north * (2 - fraction_y) + south * fraction_y) / 4) as u8;
            }
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overview_paints_current_frames_and_activates_exact_mouse_and_keyboard_targets()
    -> crate::Result {
        use super::super::Event;

        let mut renderer = Renderer::new()?;
        let mut session = Session::new(Mode::Dark, false)?;
        session.launch(App::Files)?;
        session.launch(App::Editor)?;
        let workspace = session.workspaces.active();
        let files = session.windows[App::Files.offset()].unwrap().id;
        let editor = session.windows[App::Editor.offset()].unwrap().id;
        let activate_files = Command::ActivateOverview(workspace, files);
        let activate_editor = Command::ActivateOverview(workspace, editor);

        session.event(Event::Controls)?;
        renderer.frame(&mut session)?;
        session.event(Event::UpKey)?;
        assert_eq!(
            session.overlay_focus,
            Some(Command::Overlay(Overlay::Overview))
        );
        session.event(Event::Enter)?;
        let frame = renderer.frame(&mut session)?;
        assert_eq!(session.overlay_map[0].action, activate_editor);
        assert_eq!(session.overlay_map[1].action, activate_files);
        for (index, color) in [
            session.mode.theme().secondary_background,
            session.mode.theme().elevated,
        ]
        .into_iter()
        .enumerate()
        {
            let bounds = session.overlay_map[index].bounds;
            let x = bounds.x as usize + bounds.width as usize / 2;
            let y = bounds.y as usize + 35;
            let offset = (y * WIDTH as usize + x) * 4;
            let [r, g, b] = rgb(color);
            assert_eq!(frame[offset..offset + 4], [r, g, b, 255]);
        }
        session.event(Event::DownKey)?;
        session.event(Event::DownKey)?;
        assert_eq!(session.overlay_focus, Some(activate_files));
        session.event(Event::Enter)?;
        assert_eq!(session.overlay, None);
        assert_eq!(session.scene.windows().focused(), Some(files));

        session.event(Event::Controls)?;
        renderer.frame(&mut session)?;
        let open = session
            .overlay_map
            .iter()
            .find(|target| target.action == Command::Overlay(Overlay::Overview))
            .unwrap()
            .bounds;
        session.event(Event::Down(open.x as u32 + 2, open.y as u32 + 2))?;
        renderer.frame(&mut session)?;
        let click = session
            .overlay_map
            .iter()
            .find(|target| target.action == activate_editor)
            .unwrap()
            .bounds;
        session.event(Event::Down(click.x as u32 + 2, click.y as u32 + 2))?;
        assert_eq!(session.scene.windows().focused(), Some(editor));
        assert!(session.overlay_map.is_empty());
        Ok(())
    }

    #[test]
    fn overview_discards_stale_cards_and_clears_pixels_when_covered() -> crate::Result {
        use super::super::Event;

        let mut renderer = Renderer::new()?;
        let mut session = Session::new(Mode::Dark, false)?;
        let first = session.workspaces.active();
        let second = session.workspaces.ids().nth(1).unwrap();
        session.select_workspace(second)?;
        session.launch(App::Monitor)?;
        session.select_workspace(first)?;
        session.launch(App::Files)?;
        session.launch(App::Editor)?;
        session.launch(App::Terminal)?;
        session.minimize(App::Terminal)?;
        let editor = session.windows[App::Editor.offset()].unwrap().id;
        let files = session.windows[App::Files.offset()].unwrap().id;
        let activate_editor = Command::ActivateOverview(first, editor);
        session.event(Event::Controls)?;
        session.command(Command::Overlay(Overlay::Overview))?;
        renderer.frame(&mut session)?;
        assert_eq!(session.overlay_map.len(), 4);
        let stale = session.overlay_map[0];
        assert_eq!(stale.action, activate_editor);

        session.event(Event::DownKey)?;
        session.minimize(App::Editor)?;
        session.event(Event::Enter)?;
        session.event(Event::Down(
            stale.bounds.x as u32 + 2,
            stale.bounds.y as u32 + 2,
        ))?;
        assert_eq!(session.overlay, Some(Overlay::Overview));
        assert_eq!(session.scene.windows().focused(), Some(files));
        assert!(session.windows[App::Editor.offset()].unwrap().minimized);

        renderer.frame(&mut session)?;
        assert_eq!(session.overlay_map.len(), 3);
        assert_eq!(
            session.overlay_map[0].action,
            Command::ActivateOverview(first, files)
        );
        // A stand-alone render of the same state proves the old card area
        // was repainted after the overlay was removed.
        session.event(Event::Escape)?;
        let mut fresh = Renderer::new()?;
        assert_eq!(renderer.frame(&mut session)?, fresh.frame(&mut session)?);

        session.scene.windows().close(editor).map_err(failure)?;
        session.windows[App::Editor.offset()] = None;
        session.workspaces.prune_closed(session.scene.windows());
        session.launch(App::Editor)?;
        let replacement = session.windows[App::Editor.offset()].unwrap().id;
        assert_ne!(replacement, editor);
        session.scene.windows().focus(files).map_err(failure)?;
        session.event(Event::Controls)?;
        session.command(Command::Overlay(Overlay::Overview))?;
        renderer.frame(&mut session)?;
        session.command(activate_editor)?;
        assert_eq!(session.overlay, Some(Overlay::Overview));
        assert_eq!(session.scene.windows().focused(), Some(files));
        assert!(
            session
                .overlay_map
                .iter()
                .any(|target| { target.action == Command::ActivateOverview(first, replacement) })
        );
        session.event(Event::Escape)?;

        for overlay in [Overlay::Lock, Overlay::Welcome] {
            session.event(Event::Controls)?;
            session.command(Command::Overlay(Overlay::Overview))?;
            renderer.frame(&mut session)?;
            session.command(Command::Overlay(overlay))?;
            session.command(Command::Overlay(Overlay::Overview))?;
            session.command(Command::ActivateOverview(first, files))?;
            assert_eq!(session.overlay, Some(overlay));
            assert!(session.overlay_map.is_empty());
            assert_eq!(renderer.frame(&mut session)?, fresh.frame(&mut session)?);
            assert!(session.overlay_map.iter().all(|target| !matches!(
                target.action,
                Command::ActivateOverview(..) | Command::Overlay(Overlay::Overview)
            )));
            session.command(Command::Dismiss)?;
        }
        Ok(())
    }

    #[test]
    fn dock_paint_and_click_share_pinned_identity_and_running_state() -> crate::Result {
        use super::super::Event;

        let mut renderer = Renderer::new()?;
        let mut session = Session::new(Mode::Dark, false)?;
        session
            .dock
            .move_pin(App::Settings.launcher_id(), 0)
            .map_err(failure)?;
        let layout = session.shell_layout()?;
        let slot = layout.dock_app(0).unwrap();
        let icon = Point {
            x: slot.x + 12,
            y: slot.y + 12,
        };
        let dot = ((slot.y + 40) * WIDTH + slot.x + 21) as usize * 4;
        let without_window = renderer.frame(&mut session)?[dot..dot + 4].to_vec();

        session.event(Event::Down(icon.x, icon.y))?;
        assert_eq!(session.active(), Some(App::Settings));
        assert!(session.windows[App::Files.offset()].is_none());
        let running = renderer.frame(&mut session)?[dot..dot + 4].to_vec();
        assert_ne!(running, without_window);

        session.minimize(App::Settings)?;
        renderer.frame(&mut session)?;
        let entry = session.dock.hit_test(&layout, icon).unwrap();
        assert_eq!(entry.app, App::Settings.launcher_id());
        assert_eq!(entry.running_windows, 1);
        session.event(Event::Down(icon.x, icon.y))?;
        assert_eq!(session.active(), Some(App::Settings));
        Ok(())
    }

    #[test]
    fn covered_frames_do_not_reveal_running_apps_or_workspace_selection() -> crate::Result {
        use super::super::Event;

        let mut renderer = Renderer::new()?;
        let mut empty = Session::new(Mode::Dark, false)?;
        let mut populated = Session::new(Mode::Dark, false)?;
        populated.command(Command::Open(App::Editor))?;
        let second = populated.workspaces.ids().nth(1).unwrap();
        populated.select_workspace(second)?;
        populated.command(Command::Open(App::Terminal))?;
        renderer.frame(&mut populated)?;

        for overlay in [Overlay::Lock, Overlay::Welcome] {
            empty.command(Command::Overlay(overlay))?;
            populated.command(Command::Overlay(overlay))?;
            let private = renderer.frame(&mut empty)?.to_vec();
            assert_eq!(private, renderer.frame(&mut populated)?, "{overlay:?}");
        }

        populated.command(Command::Overlay(Overlay::Lock))?;
        let dock_slot = populated.shell_layout()?.dock_app(0).unwrap();
        populated.event(Event::Down(dock_slot.x, dock_slot.y))?;
        assert!(populated.windows[App::Files.offset()].is_none());
        populated.command(Command::Dismiss)?;
        renderer.frame(&mut populated)?;
        assert_eq!(populated.active(), Some(App::Terminal));
        Ok(())
    }

    #[test]
    fn shell_locale_changes_visible_text_without_moving_controls() -> crate::Result {
        fn pixels(frame: &[u8], bounds: Rect) -> Vec<u8> {
            (bounds.y as usize..bounds.y as usize + bounds.height as usize)
                .flat_map(|y| {
                    let start = (y * WIDTH as usize + bounds.x as usize) * 4;
                    &frame[start..start + bounds.width as usize * 4]
                })
                .copied()
                .collect()
        }

        let mut renderer = Renderer::new()?;
        for mode in [Mode::Light, Mode::Dark] {
            let mut english = Session::new(mode, false)?;
            let mut ukrainian = Session::new(mode, false)?;
            ukrainian.uk = true;
            for overlay in [
                Overlay::Launcher,
                Overlay::Controls,
                Overlay::Overview,
                Overlay::Notifications,
                Overlay::Welcome,
                Overlay::Lock,
            ] {
                if overlay == Overlay::Overview {
                    for session in [&mut english, &mut ukrainian] {
                        session.launch(App::Files)?;
                        session.event(super::super::Event::Controls)?;
                    }
                }
                english.command(Command::Overlay(overlay))?;
                ukrainian.command(Command::Overlay(overlay))?;
                let bounds = overlay_rect(overlay);
                let heading = rect(bounds.x as u32 + 20, bounds.y as u32 + 18, 300, 28);
                let panel = rect(1046, 10, 220, 16);
                let expected = renderer.frame(&mut english)?;
                let title_pixels = pixels(expected, heading);
                let panel_pixels = pixels(expected, panel);
                let caption = rect(200, 129, 260, 24);
                let caption_pixels =
                    (overlay == Overlay::Overview).then(|| pixels(expected, caption));
                let actual = renderer.frame(&mut ukrainian)?;
                if let Some(caption_pixels) = caption_pixels {
                    assert_ne!(caption_pixels, pixels(actual, caption));
                }
                assert!(title_pixels != pixels(actual, heading), "{overlay:?}");
                assert!(panel_pixels != pixels(actual, panel), "{overlay:?}");
                assert!(
                    english
                        .overlay_map
                        .iter()
                        .map(|target| target.bounds)
                        .eq(ukrainian.overlay_map.iter().map(|target| target.bounds)),
                    "{overlay:?}"
                );
            }
        }
        Ok(())
    }
}
