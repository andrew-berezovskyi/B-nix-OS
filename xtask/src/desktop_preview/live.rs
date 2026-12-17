//! Interactive host session composed and painted by the B-nix renderer.

mod apps;
pub(crate) mod installer;
mod paint;
mod server;

use std::{fs, path::Path, time::Instant};

use bnix_render::{
    Layout, PixelFormat, Rect,
    launcher::{self, AppId, Direction, Launcher},
    scale::{Extent, Point},
    scene::Scene,
    shell_layout::{Hit, Items, ShellLayout},
    window_chrome::{self, Side, TITLEBAR_HEIGHT, Titlebar},
    window_stack::WindowId,
};
use bnix_ui_theme::Mode;

use super::{png, rgb};
use apps::Apps;
use paint::Ui;

pub(crate) use server::serve;

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;
const APP_WIDTH: u32 = 800;
const APP_HEIGHT: u32 = 532;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum App {
    Files,
    Terminal,
    Settings,
    Store,
}

impl App {
    const ALL: [Self; 4] = [Self::Files, Self::Terminal, Self::Settings, Self::Store];

    const fn title(self, uk: bool) -> &'static str {
        match (self, uk) {
            (Self::Files, false) => "Files",
            (Self::Terminal, false) => "Terminal",
            (Self::Settings, false) => "Settings",
            (Self::Store, _) => "B-nix Store",
            (Self::Files, true) => "\u{424}\u{430}\u{439}\u{43b}\u{438}",
            (Self::Terminal, true) => "\u{422}\u{435}\u{440}\u{43c}\u{456}\u{43d}\u{430}\u{43b}",
            (Self::Settings, true) => {
                "\u{41d}\u{430}\u{43b}\u{430}\u{448}\u{442}\u{443}\u{432}\u{430}\u{43d}\u{43d}\u{44f}"
            }
        }
    }

    fn offset(self) -> usize {
        self as usize
    }

    fn launcher_id(self) -> AppId {
        AppId::new(self as u64 + 1).expect("nonzero app ID")
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Overlay {
    Launcher,
    Controls,
    Notifications,
    Welcome,
    Lock,
}

#[derive(Clone, Copy)]
enum Command {
    Open(App),
    Overlay(Overlay),
    Dismiss,
    Theme(Mode),
    Locale,
    Motion,
    Side,
    ClearNotices,
}

#[derive(Clone, Copy)]
struct Target<T> {
    bounds: Rect,
    action: T,
}

#[derive(Clone, Copy)]
struct AppWindow {
    id: WindowId,
    floating: Option<Rect>,
}

#[derive(Clone, Copy)]
enum Drag {
    Move { id: WindowId, offset: (i32, i32) },
    Resize { id: WindowId, origin: (i32, i32) },
}

enum Event<'a> {
    Down(u32, u32),
    Move(u32, u32),
    Up,
    Text(&'a str),
    Enter,
    Backspace,
    Escape,
    UpKey,
    DownKey,
    Launcher,
    Controls,
}

struct Session {
    scene: Scene,
    layout: Layout,
    mode: Mode,
    uk: bool,
    side: Side,
    reduced: bool,
    apps: Apps,
    windows: [Option<AppWindow>; 4],
    action_maps: [Vec<Target<u8>>; 4],
    overlay: Option<Overlay>,
    overlay_map: Vec<Target<Command>>,
    notices: Vec<&'static str>,
    query: String,
    launcher_selected: Option<App>,
    drag: Option<Drag>,
    clock: Option<Instant>,
    overlay_opened: Option<Instant>,
}

impl Session {
    fn new(mode: Mode, live: bool) -> crate::Result<Self> {
        let layout = Layout::new(WIDTH, HEIGHT, WIDTH as usize * 4, PixelFormat::Rgba8888)
            .map_err(failure)?;
        let mut apps = Apps::new()?;
        apps.sync_appearance(mode, false, false);
        Ok(Self {
            scene: Scene::new(layout, rgb(mode.theme().background)).map_err(failure)?,
            layout,
            mode,
            uk: false,
            side: Side::Right,
            reduced: false,
            apps,
            windows: [None; 4],
            action_maps: std::array::from_fn(|_| Vec::new()),
            overlay: None,
            overlay_map: Vec::new(),
            notices: Vec::new(),
            query: String::new(),
            launcher_selected: None,
            drag: None,
            clock: live.then(Instant::now),
            overlay_opened: None,
        })
    }

    fn shell_layout() -> crate::Result<ShellLayout> {
        Ok(ShellLayout::new(
            Extent {
                width: WIDTH,
                height: HEIGHT,
            },
            Items {
                apps: 4,
                active_label_width: 330,
                ..Items::default()
            },
        )
        .map_err(failure)?)
    }

    fn active(&mut self) -> Option<App> {
        self.scene
            .windows()
            .focused()
            .and_then(|id| self.app_for(id))
    }

    fn app_for(&self, id: WindowId) -> Option<App> {
        App::ALL
            .into_iter()
            .find(|app| self.windows[app.offset()].is_some_and(|window| window.id == id))
    }

    fn launch(&mut self, app: App) -> crate::Result {
        self.overlay = None;
        self.drag = None;
        let index = app.offset();
        let stack = self.scene.windows();
        let id = if let Some(window) = self.windows[index] {
            stack.set_visible(window.id, true).map_err(failure)?;
            window.id
        } else {
            let id = stack
                .insert(Rect {
                    x: 88 + index as i32 * 95,
                    y: 70 + index as i32 * 15,
                    width: APP_WIDTH,
                    height: APP_HEIGHT,
                })
                .map_err(failure)?;
            self.windows[index] = Some(AppWindow { id, floating: None });
            id
        };
        stack.focus(id).map_err(failure)?;
        Ok(())
    }

    fn notify(&mut self, text: &'static str) {
        if self.notices.len() == 6 {
            self.notices.remove(0);
        }
        self.notices.push(text);
    }

    fn show_only(&mut self, active: App) -> crate::Result {
        for (index, window) in self.windows.iter().enumerate() {
            if let Some(window) = window.filter(|_| index != active.offset()) {
                self.scene
                    .windows()
                    .set_visible(window.id, false)
                    .map_err(failure)?;
            }
        }
        self.launch(active)
    }

    fn command(&mut self, action: Command) -> crate::Result {
        match action {
            Command::Open(app) => self.launch(app)?,
            Command::Overlay(overlay) => {
                self.overlay = (self.overlay != Some(overlay)).then_some(overlay);
                self.overlay_opened = self.clock.map(|_| Instant::now());
                self.drag = None;
                if overlay == Overlay::Launcher {
                    self.query.clear();
                    self.launcher_selected = None;
                }
            }
            Command::Dismiss => self.overlay = None,
            Command::Theme(mode) => {
                if self.mode != mode {
                    self.mode = mode;
                    self.notify("Appearance updated for this preview session.");
                }
            }
            Command::Locale => {
                self.uk = !self.uk;
                self.notify("Launcher language updated.");
            }
            Command::Motion => {
                self.reduced = !self.reduced;
                self.notify("Motion preference updated.");
            }
            Command::Side => {
                self.side = if self.side == Side::Right {
                    Side::Left
                } else {
                    Side::Right
                };
                self.notify("Window controls moved.");
            }
            Command::ClearNotices => self.notices.clear(),
        }
        if matches!(
            action,
            Command::Theme(_) | Command::Locale | Command::Motion
        ) {
            self.apps.sync_appearance(self.mode, self.uk, self.reduced);
        }
        Ok(())
    }

    fn apply_app(&mut self, app: App, action: u8) {
        let previous = self.apps.applied_preferences();
        self.apps.activate(app, action);
        let applied = self.apps.applied_preferences();
        if applied != previous {
            self.uk = applied.locale == bnix_preferences::Locale::Ukrainian;
            self.reduced = applied.reduced_motion;
            if let Some(mode) = self.apps.mode() {
                let _ = self.command(Command::Theme(mode));
            }
        }
    }

    fn pointer_down(&mut self, x: u32, y: u32) -> crate::Result {
        if self.overlay.is_some() {
            if let Some(target) = self
                .overlay_map
                .iter()
                .find(|hit| contains(hit.bounds, x, y))
            {
                return self.command(target.action);
            }
            if self.overlay == Some(Overlay::Lock) {
                return Ok(());
            }
            if self
                .overlay
                .is_some_and(|overlay| !contains(paint::overlay_rect(overlay), x, y))
            {
                self.overlay = None;
            }
            return Ok(());
        }
        if y < TITLEBAR_HEIGHT {
            let action = match x {
                0..=188 => Some(Overlay::Launcher),
                1038..=1151 => Some(Overlay::Notifications),
                1152..WIDTH => Some(Overlay::Controls),
                _ => None,
            };
            if let Some(action) = action {
                self.command(Command::Overlay(action))?;
            }
            return Ok(());
        }
        if let Some(Hit::DockApp(index)) = Self::shell_layout()?.hit_test(Point { x, y }) {
            return self.launch(App::ALL[index as usize]);
        }
        let Some(id) = self.scene.windows().hit_test(x, y) else {
            return Ok(());
        };
        let Some(app) = self.app_for(id) else {
            return Ok(());
        };
        let bounds = self
            .scene
            .windows()
            .windows()
            .iter()
            .find(|window| window.id == id)
            .expect("hit window")
            .bounds;
        let (local_x, local_y) = (x as i32 - bounds.x, y as i32 - bounds.y);
        self.scene.windows().focus(id).map_err(failure)?;
        if local_y < TITLEBAR_HEIGHT as i32 {
            let window = self.windows[app.offset()].expect("hit app");
            let title = Titlebar::new(
                bounds.width,
                TITLEBAR_HEIGHT,
                self.side,
                window.floating.is_some(),
            )
            .map_err(failure)?;
            match title.hit_test(Point {
                x: local_x as u32,
                y: local_y as u32,
            }) {
                Some(window_chrome::Control::Close) => {
                    self.scene.windows().close(id).map_err(failure)?;
                    self.windows[app.offset()] = None;
                }
                Some(window_chrome::Control::Minimize) => self
                    .scene
                    .windows()
                    .set_visible(id, false)
                    .map_err(failure)?,
                Some(window_chrome::Control::Maximize | window_chrome::Control::Restore) => {
                    self.maximize(app, bounds)?;
                }
                None if window.floating.is_none() => {
                    self.drag = Some(Drag::Move {
                        id,
                        offset: (local_x, local_y),
                    })
                }
                None => {}
            }
        } else if self.windows[app.offset()].is_some_and(|window| window.floating.is_none())
            && local_x >= bounds.width as i32 - 16
            && local_y >= bounds.height as i32 - 16
        {
            self.drag = Some(Drag::Resize {
                id,
                origin: (bounds.x, bounds.y),
            });
        } else if let Some(target) = self.action_maps[app.offset()]
            .iter()
            .find(|hit| contains(hit.bounds, local_x as u32, local_y as u32))
        {
            self.apply_app(app, target.action);
        }
        Ok(())
    }

    fn maximize(&mut self, app: App, current: Rect) -> crate::Result {
        let window = self.windows[app.offset()]
            .as_mut()
            .expect("open application");
        let (bounds, floating) = if let Some(restore) = window.floating {
            (restore, None)
        } else {
            let workspace = Self::shell_layout()?.workspace();
            let placement = window_chrome::Placement::new(current)
                .and_then(|placement| {
                    placement.propose(
                        window_chrome::Mode::Maximized,
                        workspace,
                        (APP_WIDTH, APP_HEIGHT),
                    )
                })
                .map_err(failure)?;
            (placement.bounds(), Some(current))
        };
        let stack = self.scene.windows();
        stack
            .move_to(window.id, bounds.x, bounds.y)
            .map_err(failure)?;
        stack
            .resize(window.id, bounds.width, bounds.height)
            .map_err(failure)?;
        window.floating = floating;
        Ok(())
    }

    fn launcher<'a>(&self, catalogue: &'a [launcher::App<'static>; 4]) -> Launcher<'a> {
        let mut launcher = Launcher::new(catalogue).expect("fixed app catalogue");
        launcher
            .set_query(&self.query)
            .expect("bounded preview query");
        if let Some(app) = self.launcher_selected {
            let _ = launcher.select(app.launcher_id());
        }
        launcher
    }

    fn catalogue(&self) -> [launcher::App<'static>; 4] {
        App::ALL.map(|app| launcher::App {
            id: app.launcher_id(),
            name: app.title(self.uk),
            category: None,
        })
    }

    fn event(&mut self, event: Event<'_>) -> crate::Result {
        if let Event::Up = event {
            self.drag = None;
            return Ok(());
        }
        if let Event::Move(x, y) = event {
            match self.drag {
                Some(Drag::Move { id, offset }) => {
                    let bounds = self
                        .scene
                        .windows()
                        .windows()
                        .iter()
                        .find(|window| window.id == id)
                        .map(|window| window.bounds)
                        .ok_or("dragged window closed")?;
                    let area = Self::shell_layout()?.workspace();
                    let left = (x as i32 - offset.0).clamp(0, (WIDTH - bounds.width) as i32);
                    let top = (y as i32 - offset.1).clamp(
                        TITLEBAR_HEIGHT as i32,
                        (area.y + area.height - bounds.height) as i32,
                    );
                    self.scene
                        .windows()
                        .move_to(id, left, top)
                        .map_err(failure)?;
                }
                Some(Drag::Resize { id, origin }) => {
                    let area = Self::shell_layout()?.workspace();
                    let (left, top) = (origin.0 as u32, origin.1 as u32);
                    let width = x.saturating_sub(left).clamp(APP_WIDTH, WIDTH - left);
                    let height = y
                        .saturating_sub(top)
                        .clamp(APP_HEIGHT, area.y + area.height - top);
                    self.scene
                        .windows()
                        .resize(id, width, height)
                        .map_err(failure)?;
                }
                None => {}
            }
            return Ok(());
        }
        if let Event::Down(x, y) = event {
            return self.pointer_down(x, y);
        }
        if self.overlay == Some(Overlay::Lock) {
            return Ok(());
        }
        match event {
            Event::Escape => return self.command(Command::Dismiss),
            Event::Launcher => return self.command(Command::Overlay(Overlay::Launcher)),
            Event::Controls => return self.command(Command::Overlay(Overlay::Controls)),
            _ => {}
        }
        if self.overlay == Some(Overlay::Launcher) {
            let catalogue = self.catalogue();
            match event {
                Event::Text(text) if text.len() + self.query.len() <= launcher::MAX_QUERY_BYTES => {
                    self.query.push_str(text);
                }
                Event::Backspace => {
                    self.query.pop();
                }
                Event::UpKey | Event::DownKey => {
                    let mut launcher = self.launcher(&catalogue);
                    let direction = if matches!(event, Event::UpKey) {
                        Direction::Previous
                    } else {
                        Direction::Next
                    };
                    self.launcher_selected = launcher.step(direction).and_then(app_from_id);
                }
                Event::Enter => {
                    if let Some(app) = self.launcher(&catalogue).selected().and_then(app_from_id) {
                        self.launch(app)?;
                    }
                }
                _ => {}
            }
        } else if self.overlay.is_none() {
            let text = match event {
                Event::Text(text) => Some(text),
                Event::Backspace => Some("\u{8}"),
                Event::Enter => Some("\n"),
                _ => None,
            };
            if let (Some(app), Some(text)) = (self.active(), text) {
                self.apps.text(app, text);
            }
        }
        Ok(())
    }
}

fn app_from_id(id: AppId) -> Option<App> {
    App::ALL.into_iter().find(|app| app.launcher_id() == id)
}

fn contains(bounds: Rect, x: u32, y: u32) -> bool {
    let (x, y) = (
        i64::from(x) - i64::from(bounds.x),
        i64::from(y) - i64::from(bounds.y),
    );
    (0..i64::from(bounds.width)).contains(&x) && (0..i64::from(bounds.height)).contains(&y)
}

fn failure(value: impl std::fmt::Debug) -> String {
    format!("desktop session: {value:?}")
}

pub(crate) fn capture(output: &Path, uk: bool) -> crate::Result {
    fs::create_dir_all(output)?;
    let mut painter = paint::Renderer::new()?;
    for (name, mode) in [("light", Mode::Light), ("dark", Mode::Dark)] {
        let mut session = Session::new(mode, false)?;
        if uk {
            session.command(Command::Locale)?;
        }
        let mut snapshot = |session: &mut Session, suffix: &str| {
            let pixels = painter.frame(session)?;
            png::write(
                &output.join(format!("{name}-{suffix}.png")),
                WIDTH,
                HEIGHT,
                pixels,
            )
        };
        session.launch(App::Files)?;
        session.launch(App::Terminal)?;
        for event in [
            Event::Text("help"),
            Event::Enter,
            Event::Text("echo Silver Birch"),
            Event::Enter,
        ] {
            session.event(event)?;
        }
        snapshot(&mut session, "desktop")?;
        let bounds = session
            .scene
            .windows()
            .windows()
            .iter()
            .find(|window| {
                Some(window.id) == session.windows[App::Terminal.offset()].map(|record| record.id)
            })
            .expect("Terminal opened")
            .bounds;
        session.maximize(App::Terminal, bounds)?;
        snapshot(&mut session, "terminal")?;
        session.maximize(App::Terminal, bounds)?;
        for (app, suffix) in [
            (App::Files, "files"),
            (App::Settings, "settings"),
            (App::Store, "store"),
        ] {
            session.show_only(app)?;
            snapshot(&mut session, suffix)?;
        }
        let store_id = session.windows[App::Store.offset()]
            .expect("Store opened")
            .id;
        let store = session
            .scene
            .windows()
            .windows()
            .iter()
            .find(|window| window.id == store_id)
            .expect("visible Store window");
        let (x, y) = (store.bounds.x as u32 + 670, store.bounds.y as u32 + 210);
        session.event(Event::Down(x, y))?;
        snapshot(&mut session, "store-detail")?;
        session.command(Command::Motion)?;
        session.command(Command::Side)?;
        for (overlay, suffix) in [
            (Overlay::Controls, "controls"),
            (Overlay::Notifications, "notifications"),
            (Overlay::Welcome, "welcome"),
            (Overlay::Lock, "lock"),
        ] {
            session.command(Command::Overlay(overlay))?;
            snapshot(&mut session, suffix)?;
        }
    }
    println!("Rendered 20 B-nix Desktop host session captures.");
    Ok(())
}
