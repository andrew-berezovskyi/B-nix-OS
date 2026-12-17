//! Interactive host session composed and painted by the B-nix renderer.

mod apps;
mod arrangement;
pub(crate) mod installer;
mod notices;
mod overlay_focus;
mod paint;
mod server;
mod workspace_panel;

use std::{fs, path::Path, time::Instant};

use bnix_render::{
    Layout, PixelFormat, Rect,
    dock::Dock,
    launcher::{self, AppId, Direction, Launcher},
    notifications::{NoticeId, NoticeView},
    scale::{Extent, Point},
    scene::Scene,
    shell_layout::{Items, ShellLayout},
    window_chrome::{self, Side, TITLEBAR_HEIGHT, Titlebar},
    window_stack::WindowId,
    workspace::{Direction as WorkspaceDirection, WorkspaceId, Workspaces},
};
use bnix_ui_theme::Mode;

use super::{png, rgb};
use apps::Apps;
use notices::SystemNotice;
use paint::Ui;

pub(crate) use server::serve;

const WIDTH: u32 = 1280;
const HEIGHT: u32 = 720;
const APP_WIDTH: u32 = 800;
const APP_HEIGHT: u32 = 532;
const APP_COUNT: usize = App::ALL.len();

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum App {
    Files,
    Terminal,
    Settings,
    Store,
    Calculator,
    Editor,
    Monitor,
}

impl App {
    const ALL: [Self; 7] = [
        Self::Files,
        Self::Terminal,
        Self::Settings,
        Self::Store,
        Self::Calculator,
        Self::Editor,
        Self::Monitor,
    ];

    const fn title(self, uk: bool) -> &'static str {
        match (self, uk) {
            (Self::Files, false) => "Files",
            (Self::Terminal, false) => "Terminal",
            (Self::Settings, false) => "Settings",
            (Self::Store, _) => "B-nix Store",
            (Self::Calculator, false) => "Calculator",
            (Self::Editor, false) => "Text Editor",
            (Self::Monitor, false) => "Task Monitor",
            (Self::Calculator, true) => {
                "\u{41a}\u{430}\u{43b}\u{44c}\u{43a}\u{443}\u{43b}\u{44f}\u{442}\u{43e}\u{440}"
            }
            (Self::Editor, true) => {
                "\u{422}\u{435}\u{43a}\u{441}\u{442}\u{43e}\u{432}\u{438}\u{439} \u{440}\u{435}\u{434}\u{430}\u{43a}\u{442}\u{43e}\u{440}"
            }
            (Self::Monitor, true) => {
                "\u{41c}\u{43e}\u{43d}\u{456}\u{442}\u{43e}\u{440} \u{437}\u{430}\u{432}\u{434}\u{430}\u{43d}\u{44c}"
            }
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
    Overview,
    WorkspaceName,
    WorkspaceManager,
    WorkspaceOrder(WorkspaceId),
    WorkspaceTransfer(workspace_panel::Transfer),
    Notifications,
    Welcome,
    Lock,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Command {
    Open(App),
    Overlay(Overlay),
    Dismiss,
    Theme(Mode),
    Locale,
    Motion,
    Side,
    ClearNotices,
    DismissNotice(NoticeId),
    ToggleDnd,
    Place(window_chrome::Mode),
    OpenWorkspaceTransfer(workspace_panel::Transfer),
    TransferWindow(workspace_panel::Transfer, WorkspaceId),
    ActivateOverview(WorkspaceId, WindowId),
    OpenWorkspaceName(WorkspaceId),
    EditWorkspaceName,
    SaveWorkspaceName(WorkspaceId),
    ResetWorkspaceName(WorkspaceId),
    CreateWorkspace,
    SelectManagedWorkspace(WorkspaceId),
    RemoveWorkspace(WorkspaceId),
    OpenWorkspaceOrder,
    SelectOrderedWorkspace(WorkspaceId),
    MoveOrderedWorkspace(WorkspaceId, WorkspaceDirection),
}

#[derive(Clone, Copy)]
struct Target<T> {
    bounds: Rect,
    action: T,
}

#[derive(Clone, Copy)]
struct AppWindow {
    id: WindowId,
    placement: window_chrome::Placement,
    minimized: bool,
}

#[derive(Clone, Copy)]
enum Drag {
    Move {
        id: WindowId,
        offset: (i32, i32),
    },
    Resize {
        id: WindowId,
        origin: (i32, i32),
    },
    SelectEditor {
        id: WindowId,
        bounds: Rect,
        anchor: usize,
    },
}

enum KeyboardOwner {
    Unclaimed,
    FindTab,
    DocumentMotion,
    TerminalPaging,
    FilesPaneTab,
}

enum EditorMotion {
    GraphemeLeft,
    GraphemeRight,
    LineStart,
    LineEnd,
    LineUp,
    LineDown,
    WordLeft,
    WordRight,
}

enum Event<'a> {
    Down(u32, u32),
    Move(u32, u32),
    Up,
    Text(&'a str),
    Enter,
    Backspace,
    FocusTab { backward: bool },
    EditorMotion { motion: EditorMotion, extend: bool },
    EditorHistory { redo: bool },
    Escape,
    UpKey,
    DownKey,
    TerminalPage { earlier: bool },
    Launcher,
    Controls,
    SnapLeft,
    SnapRight,
    RestoreWindow,
    WorkspacePrevious,
    WorkspaceNext,
    WorkspaceMoveNext,
}

struct Session {
    scene: Scene,
    layout: Layout,
    mode: Mode,
    uk: bool,
    side: Side,
    reduced: bool,
    apps: Apps,
    windows: [Option<AppWindow>; APP_COUNT],
    dock: Dock,
    workspaces: Workspaces,
    action_maps: [Vec<Target<u8>>; APP_COUNT],
    editor_hits: Vec<paint::EditorHit>,
    overlay: Option<Overlay>,
    overlay_map: Vec<Target<Command>>,
    overlay_focus: Option<Command>,
    workspace_name: Option<workspace_panel::Draft>,
    painted_workspace_tabs: [Option<WorkspaceId>; 2],
    notices: notices::Center,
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
        apps.sync_appearance(mode, false, false, bnix_preferences::WindowControls::Right);
        let mut workspaces = Workspaces::new();
        workspaces.create().map_err(failure)?;
        let mut dock = Dock::new();
        dock.reconcile(&App::ALL.map(App::launcher_id), &[])
            .map_err(failure)?;
        Ok(Self {
            scene: Scene::new(layout, rgb(mode.theme().background)).map_err(failure)?,
            layout,
            mode,
            uk: false,
            side: Side::Right,
            reduced: false,
            apps,
            windows: [None; APP_COUNT],
            dock,
            workspaces,
            action_maps: std::array::from_fn(|_| Vec::new()),
            editor_hits: Vec::new(),
            overlay: None,
            overlay_map: Vec::new(),
            overlay_focus: None,
            workspace_name: None,
            painted_workspace_tabs: [None; 2],
            notices: notices::Center::new(),
            query: String::new(),
            launcher_selected: None,
            drag: None,
            clock: live.then(Instant::now),
            overlay_opened: None,
        })
    }

    fn shell_layout(&self) -> crate::Result<ShellLayout> {
        Ok(ShellLayout::new(
            Extent {
                width: WIDTH,
                height: HEIGHT,
            },
            Items {
                apps: self.dock.len(),
                active_label_width: 330,
                ..Items::default()
            },
        )
        .map_err(failure)?)
    }

    fn refresh_dock(&mut self) -> crate::Result {
        let pins: Vec<_> = self.dock.pinned_ids().collect();
        let running: Vec<_> = App::ALL
            .into_iter()
            .filter(|app| self.windows[app.offset()].is_some())
            .map(App::launcher_id)
            .collect();
        self.dock.reconcile(&pins, &running).map_err(failure)?;
        Ok(())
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
        self.workspace_name = None;
        self.drag = None;
        let index = app.offset();
        let id = if let Some(window) = self.windows[index] {
            let owner = self.workspace_for(window.id)?;
            self.select_workspace(owner)?;
            self.scene
                .windows()
                .set_family_visible(window.id, true)
                .map_err(failure)?;
            self.windows[index].as_mut().expect("open app").minimized = false;
            window.id
        } else {
            let area = self.shell_layout()?.workspace();
            let x = 88 + index as u32 * 95;
            let y = 70 + index as u32 * 15;
            let floating = window_chrome::Placement::new(Rect {
                x: x.min(area.x + area.width - APP_WIDTH) as i32,
                y: y.min(area.y + area.height - APP_HEIGHT) as i32,
                width: APP_WIDTH,
                height: APP_HEIGHT,
            })
            .map_err(failure)?;
            let stack = self.scene.windows();
            let id = stack.insert(floating.bounds()).map_err(failure)?;
            self.workspaces
                .track(stack, id, self.workspaces.active())
                .map_err(failure)?;
            self.windows[index] = Some(AppWindow {
                id,
                placement: floating,
                minimized: false,
            });
            id
        };
        self.scene.windows().focus(id).map_err(failure)?;
        Ok(())
    }

    fn notify(&mut self, notice: SystemNotice) {
        let tick = self.notice_tick().unwrap_or(0);
        self.notices.post(tick, notice.body(self.uk));
    }

    fn notice_tick(&self) -> Option<u64> {
        self.clock
            .map(|clock| clock.elapsed().as_millis().min(u128::from(u64::MAX)) as u64)
    }

    fn notice_toast(&self) -> Option<NoticeView<'_>> {
        if self.overlay.is_some() {
            return None;
        }
        self.notices.toast(self.notice_tick()?)
    }

    fn show_only(&mut self, active: App) -> crate::Result {
        for app in App::ALL.into_iter().filter(|&app| app != active) {
            if self.windows[app.offset()].is_some() {
                self.minimize(app)?;
            }
        }
        self.launch(active)
    }

    fn command(&mut self, action: Command) -> crate::Result {
        let previous_overlay = self.overlay;
        match action {
            Command::Open(app) => self.launch(app)?,
            Command::Overlay(Overlay::Overview) if previous_overlay != Some(Overlay::Controls) => {}
            Command::Overlay(
                Overlay::WorkspaceName | Overlay::WorkspaceOrder(_) | Overlay::WorkspaceTransfer(_),
            ) => {}
            Command::Overlay(Overlay::WorkspaceManager)
                if previous_overlay != Some(Overlay::Overview) => {}
            Command::Overlay(overlay) => {
                self.overlay = (self.overlay != Some(overlay)).then_some(overlay);
                self.overlay_opened = self.clock.map(|_| Instant::now());
                self.drag = None;
                if overlay == Overlay::Notifications {
                    self.notices.abandon_toast();
                }
                if overlay == Overlay::Launcher {
                    self.query.clear();
                    self.launcher_selected = None;
                }
            }
            Command::Dismiss => self.overlay = None,
            Command::Theme(mode) => {
                if self.mode != mode {
                    self.mode = mode;
                    self.notify(SystemNotice::Appearance);
                }
            }
            Command::Locale => {
                self.uk = !self.uk;
                self.notify(SystemNotice::Locale);
            }
            Command::Motion => {
                self.reduced = !self.reduced;
                self.notify(SystemNotice::Motion);
            }
            Command::Side => {
                self.side = if self.side == Side::Right {
                    Side::Left
                } else {
                    Side::Right
                };
                self.notify(SystemNotice::Controls);
            }
            Command::ClearNotices => self.notices.clear(),
            Command::DismissNotice(id) => self.notices.dismiss(id),
            Command::ToggleDnd => self.notices.toggle_dnd(),
            Command::Place(mode) => {
                self.overlay = None;
                self.place_active(mode)?;
            }
            Command::OpenWorkspaceTransfer(transfer) => self.open_workspace_transfer(transfer),
            Command::TransferWindow(transfer, destination) => {
                self.transfer_window(transfer, destination)?;
            }
            Command::OpenWorkspaceName(workspace) => self.open_workspace_name(workspace)?,
            Command::EditWorkspaceName => {
                if self.overlay == Some(Overlay::WorkspaceName) && self.workspace_name.is_some() {
                    self.overlay_focus = Some(Command::EditWorkspaceName);
                }
            }
            Command::SaveWorkspaceName(workspace) => {
                self.commit_workspace_name(workspace, false)?
            }
            Command::ResetWorkspaceName(workspace) => {
                self.commit_workspace_name(workspace, true)?
            }
            Command::CreateWorkspace => self.create_managed_workspace()?,
            Command::SelectManagedWorkspace(workspace) => {
                self.select_managed_workspace(workspace)?
            }
            Command::RemoveWorkspace(workspace) => self.remove_managed_workspace(workspace)?,
            Command::OpenWorkspaceOrder => self.open_workspace_order(),
            Command::SelectOrderedWorkspace(workspace) => self.select_ordered_workspace(workspace),
            Command::MoveOrderedWorkspace(workspace, direction) => {
                self.move_ordered_workspace(workspace, direction)?;
            }
            Command::ActivateOverview(workspace, window) => {
                if previous_overlay == Some(Overlay::Overview)
                    && self.workspaces.active() == workspace
                    && self.app_for(window).is_some()
                {
                    let stack = self.scene.windows();
                    let available = self
                        .workspaces
                        .overview(stack, workspace)
                        .map_err(failure)?
                        .any(|member| member.id == window && member.visible);
                    if available {
                        stack.focus(window).map_err(failure)?;
                        self.overlay = None;
                    }
                }
            }
        }
        if self.overlay != previous_overlay {
            self.overlay_map.clear();
            self.action_maps[App::Monitor.offset()].clear();
            self.overlay_focus = (self.overlay == Some(Overlay::WorkspaceName))
                .then_some(Command::EditWorkspaceName);
            if self.overlay != Some(Overlay::WorkspaceName) {
                self.workspace_name = None;
            }
            self.notices.set_locked(self.overlay == Some(Overlay::Lock));
            if self.overlay == Some(Overlay::Lock) && self.apps.dismiss_editor_restore() {
                self.action_maps[App::Editor.offset()].clear();
                self.editor_hits.clear();
            }
        }
        if matches!(
            action,
            Command::Theme(_) | Command::Locale | Command::Motion | Command::Side
        ) {
            let controls = match self.side {
                Side::Right => bnix_preferences::WindowControls::Right,
                Side::Left => bnix_preferences::WindowControls::Left,
            };
            self.apps
                .sync_appearance(self.mode, self.uk, self.reduced, controls);
        }
        Ok(())
    }

    fn apply_app(&mut self, app: App, action: u8) {
        if app == App::Files {
            // A second event can arrive before the next frame publishes the new tab or directory.
            self.action_maps[app.offset()].clear();
            self.apps.activate(app, action);
            return;
        }
        let previous = self.apps.applied_preferences();
        self.apps.activate(app, action);
        let applied = self.apps.applied_preferences();
        if applied != previous {
            self.uk = applied.locale == bnix_preferences::Locale::Ukrainian;
            self.reduced = applied.reduced_motion;
            self.side = match applied.window_controls {
                bnix_preferences::WindowControls::Right => Side::Right,
                bnix_preferences::WindowControls::Left => Side::Left,
            };
            if let Some(mode) = self.apps.mode() {
                let _ = self.command(Command::Theme(mode));
            }
        }
    }

    fn pointer_down(&mut self, x: u32, y: u32) -> crate::Result {
        self.drag = None;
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
                return self.command(Command::Dismiss);
            }
            return Ok(());
        }
        if self.notice_toast().is_some() && contains(notices::TOAST_BOUNDS, x, y) {
            return self.command(Command::Overlay(Overlay::Notifications));
        }
        if y < TITLEBAR_HEIGHT {
            let workspace = self
                .painted_workspace_tabs
                .into_iter()
                .enumerate()
                .find(|(index, _)| contains(arrangement::workspace_tab(*index), x, y))
                .and_then(|(_, workspace)| workspace)
                .filter(|workspace| self.workspaces.ids().any(|id| id == *workspace));
            if let Some(workspace) = workspace {
                return self.select_workspace(workspace);
            }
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
        let dock_app = self
            .dock
            .hit_test(&self.shell_layout()?, Point { x, y })
            .and_then(|entry| app_from_id(entry.app));
        if let Some(app) = dock_app {
            return self.launch(app);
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
                window.placement.mode() != window_chrome::Mode::Floating,
            )
            .map_err(failure)?;
            match title.hit_test(Point {
                x: local_x as u32,
                y: local_y as u32,
            }) {
                Some(window_chrome::Control::Close) => {
                    self.scene.windows().close(id).map_err(failure)?;
                    self.windows[app.offset()] = None;
                    if matches!(app, App::Files | App::Monitor) {
                        self.action_maps[app.offset()].clear();
                    }
                    if app == App::Editor {
                        self.apps.dismiss_editor_restore();
                        self.action_maps[App::Editor.offset()].clear();
                        self.editor_hits.clear();
                    }
                    self.workspaces.prune_closed(self.scene.windows());
                }
                Some(window_chrome::Control::Minimize) => self.minimize(app)?,
                Some(window_chrome::Control::Maximize) => {
                    self.place_active(window_chrome::Mode::Maximized)?;
                }
                Some(window_chrome::Control::Restore) => {
                    self.place_active(window_chrome::Mode::Floating)?;
                }
                None if window.placement.mode() == window_chrome::Mode::Floating => {
                    self.drag = Some(Drag::Move {
                        id,
                        offset: (local_x, local_y),
                    })
                }
                None => {}
            }
        } else if self.windows[app.offset()]
            .is_some_and(|window| window.placement.mode() == window_chrome::Mode::Floating)
            && local_x >= bounds.width as i32 - 16
            && local_y >= bounds.height as i32 - 16
        {
            self.drag = Some(Drag::Resize {
                id,
                origin: (bounds.x, bounds.y),
            });
        } else if let Some((body_x, body_y)) =
            arrangement::app_input(bounds.width, local_x as u32, local_y as u32)
        {
            if let Some(target) = self.action_maps[app.offset()]
                .iter()
                .find(|hit| contains(hit.bounds, body_x, body_y))
            {
                let was_restore = app == App::Editor && self.apps.editor_restore_open();
                self.apply_app(app, target.action);
                if app == App::Editor {
                    self.editor_hits.clear();
                    if was_restore != self.apps.editor_restore_open() {
                        self.action_maps[App::Editor.offset()].clear();
                    }
                }
            } else if app == App::Editor
                && let Some(byte) = self
                    .editor_hits
                    .iter()
                    .find_map(|hit| hit.source_at(body_x, body_y))
            {
                if self.apps.select_editor(byte, byte) {
                    self.editor_hits.clear();
                }
                self.drag = Some(Drag::SelectEditor {
                    id,
                    bounds,
                    anchor: byte,
                });
            }
        }
        Ok(())
    }

    fn extend_editor_drag(&mut self, id: WindowId, bounds: Rect, anchor: usize, x: u32, y: u32) {
        let stack = self.scene.windows();
        if self.overlay.is_some()
            || stack.focused() != Some(id)
            || !stack
                .windows()
                .iter()
                .any(|window| window.id == id && window.bounds == bounds)
        {
            self.drag = None;
            return;
        }

        let body_end = if bounds.width < APP_WIDTH {
            arrangement::compact_body_end(bounds.width)
        } else {
            bounds.height
        };
        let local_x = (x as i32 - bounds.x).clamp(1, bounds.width as i32 - 2) as u32;
        let local_y =
            (y as i32 - bounds.y).clamp(TITLEBAR_HEIGHT as i32, body_end as i32 - 1) as u32;
        let cursor =
            arrangement::app_input(bounds.width, local_x, local_y).and_then(|(body_x, body_y)| {
                self.editor_hits
                    .iter()
                    .min_by_key(|hit| hit.vertical_distance(body_y))
                    .and_then(|hit| hit.nearest_source_at(body_x, body_y))
            });
        let Some(cursor) = cursor else {
            // Geometry invalidation requires a new rendered map before a
            // captured move can safely resolve a document offset.
            self.drag = None;
            return;
        };
        if self.apps.select_editor(anchor, cursor) {
            self.editor_hits.clear();
        }
    }

    fn launcher<'a>(&self, catalogue: &'a [launcher::App<'static>; APP_COUNT]) -> Launcher<'a> {
        let mut launcher = Launcher::new(catalogue).expect("fixed app catalogue");
        launcher
            .set_query(&self.query)
            .expect("bounded preview query");
        if let Some(app) = self.launcher_selected {
            let _ = launcher.select(app.launcher_id());
        }
        launcher
    }

    fn catalogue(&self) -> [launcher::App<'static>; APP_COUNT] {
        App::ALL.map(|app| launcher::App {
            id: app.launcher_id(),
            name: app.title(self.uk),
            category: None,
        })
    }

    fn keyboard_owner(&mut self) -> KeyboardOwner {
        if self.overlay.is_some() {
            return KeyboardOwner::Unclaimed;
        }
        match self.active() {
            Some(App::Editor) if self.apps.editor_claims_tab() => KeyboardOwner::FindTab,
            Some(App::Editor) => KeyboardOwner::DocumentMotion,
            Some(App::Terminal) => KeyboardOwner::TerminalPaging,
            Some(App::Files) if self.apps.files_claims_tab() => KeyboardOwner::FilesPaneTab,
            _ => KeyboardOwner::Unclaimed,
        }
    }

    #[cfg(test)]
    fn editor_owns_tab(&mut self) -> bool {
        matches!(self.keyboard_owner(), KeyboardOwner::FindTab)
    }

    fn dispatch_editor_key(&mut self, event: Event<'_>) -> bool {
        let was_restore = self.apps.editor_restore_open();
        if !self.apps.editor_key(event) {
            return false;
        }
        if was_restore != self.apps.editor_restore_open() {
            self.action_maps[App::Editor.offset()].clear();
        }
        self.editor_hits.clear();
        if matches!(self.drag, Some(Drag::SelectEditor { .. })) {
            self.drag = None;
        }
        true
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
                    let area = self.shell_layout()?.workspace();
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
                    let area = self.shell_layout()?.workspace();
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
                Some(Drag::SelectEditor { id, bounds, anchor }) => {
                    self.extend_editor_drag(id, bounds, anchor, x, y);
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
            Event::Escape => {
                if self.overlay.is_none()
                    && self.active() == Some(App::Files)
                    && self.apps.dismiss_files_location()
                {
                    self.action_maps[App::Files.offset()].clear();
                    return Ok(());
                }
                if self.overlay.is_none()
                    && self.active() == Some(App::Editor)
                    && self.dispatch_editor_key(Event::Escape)
                {
                    return Ok(());
                }
                return self.command(Command::Dismiss);
            }
            Event::Launcher => return self.command(Command::Overlay(Overlay::Launcher)),
            Event::Controls => return self.command(Command::Overlay(Overlay::Controls)),
            _ => {}
        }
        if self.overlay == Some(Overlay::WorkspaceName) {
            return self.workspace_name_key(event);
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
        } else if matches!(
            self.overlay,
            Some(
                Overlay::Controls
                    | Overlay::Notifications
                    | Overlay::Overview
                    | Overlay::WorkspaceManager
                    | Overlay::WorkspaceOrder(_)
                    | Overlay::WorkspaceTransfer(_)
            )
        ) {
            return self.panel_key(event);
        } else if self.overlay.is_none() {
            use window_chrome::Mode as PlacementMode;
            match event {
                Event::SnapLeft => return self.place_active(PlacementMode::SnapLeft),
                Event::SnapRight => return self.place_active(PlacementMode::SnapRight),
                Event::RestoreWindow => return self.place_active(PlacementMode::Floating),
                Event::WorkspacePrevious => {
                    return self.cycle_workspace(WorkspaceDirection::Previous);
                }
                Event::WorkspaceNext => return self.cycle_workspace(WorkspaceDirection::Next),
                Event::WorkspaceMoveNext => return self.move_active_window(),
                _ => {}
            }
            let active = self.active();
            if active == Some(App::Files) {
                if matches!(
                    event,
                    Event::Text(_)
                        | Event::Backspace
                        | Event::UpKey
                        | Event::DownKey
                        | Event::Enter
                ) || (matches!(event, Event::FocusTab { .. }) && self.apps.files_claims_tab())
                {
                    self.action_maps[App::Files.offset()].clear();
                }
                return self.apps.files_key(event);
            }
            if active == Some(App::Editor) {
                self.dispatch_editor_key(event);
                return Ok(());
            }
            if active == Some(App::Terminal) {
                if self.apps.terminal_key(event) {
                    self.action_maps[App::Terminal.offset()].clear();
                }
                return Ok(());
            }
            if active == Some(App::Monitor) && matches!(event, Event::UpKey | Event::DownKey) {
                self.apps.monitor_step(matches!(event, Event::UpKey));
                return Ok(());
            }
            let text = match event {
                Event::Text(text) => Some(text),
                Event::Backspace => Some("\u{8}"),
                Event::Enter => Some("\n"),
                _ => None,
            };
            if let (Some(app), Some(text)) = (active, text) {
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
        session.place_active(window_chrome::Mode::Maximized)?;
        snapshot(&mut session, "terminal")?;
        session.place_active(window_chrome::Mode::Floating)?;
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
        session.show_only(App::Calculator)?;
        session.event(Event::Text("(12+30)*2"))?;
        session.event(Event::Enter)?;
        snapshot(&mut session, "calculator")?;
        session.show_only(App::Editor)?;
        snapshot(&mut session, "editor")?;
        let (sample, query) = if uk {
            (
                "\u{411}\u{435}\u{440}\u{435}\u{437}\u{430}\n\u{421}\u{440}\u{456}\u{431}\u{43d}\u{430} \u{431}\u{435}\u{440}\u{435}\u{437}\u{430}",
                "\u{431}\u{435}\u{440}\u{435}\u{437}\u{430}",
            )
        } else {
            ("Silver Birch\nB-nix OS Silver Birch", "Birch")
        };
        session.event(Event::Text(sample))?;
        session.apps.begin_editor_find();
        session.event(Event::Text(query))?;
        session.event(Event::Enter)?;
        snapshot(&mut session, "editor-find")?;
        session.show_only(App::Monitor)?;
        snapshot(&mut session, "task-monitor")?;
        session.show_only(App::Files)?;
        session.place_active(window_chrome::Mode::SnapLeft)?;
        session.launch(App::Calculator)?;
        session.place_active(window_chrome::Mode::SnapRight)?;
        snapshot(&mut session, "snap")?;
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
    println!("Rendered 30 B-nix Desktop host session captures.");
    Ok(())
}

#[cfg(test)]
mod editor_pointer_tests {
    use super::*;
    use bnix_text_buffer::Selection;

    fn editor_point(session: &mut Session, expected: usize) -> (u32, u32) {
        let window_id = session.windows[App::Editor.offset()].unwrap().id;
        let bounds = session
            .scene
            .windows()
            .windows()
            .iter()
            .find(|window| window.id == window_id)
            .unwrap()
            .bounds;
        for hit in &session.editor_hits {
            let row_start = hit.bounds.y as u32;
            let row_end = row_start + hit.bounds.height;
            let Some(local_y) = (TITLEBAR_HEIGHT..bounds.height)
                .filter_map(|y| {
                    arrangement::app_input(bounds.width, bounds.width / 2, y)
                        .map(|(_, mapped)| (y, mapped))
                })
                .filter(|&(_, mapped)| (row_start..row_end).contains(&mapped))
                .min_by_key(|&(_, mapped)| mapped.abs_diff(row_start + 7))
                .map(|(y, _)| y)
            else {
                continue;
            };
            if let Some(local_x) = (0..bounds.width).find(|&x| {
                arrangement::app_input(bounds.width, x, local_y)
                    .and_then(|(x, y)| hit.source_at(x, y))
                    == Some(expected)
            }) {
                return (bounds.x as u32 + local_x, bounds.y as u32 + local_y);
            }
        }
        panic!("rendered caret stop {expected} is clickable");
    }

    fn click_document_byte(session: &mut Session, expected: usize) -> crate::Result {
        let (x, y) = editor_point(session, expected);
        session.event(Event::Down(x, y))
    }

    #[test]
    fn editor_drag_selects_forward_and_backward_across_utf8_rows() -> crate::Result {
        let mut session = Session::new(Mode::Light, false)?;
        let mut renderer = paint::Renderer::new()?;
        session.launch(App::Editor)?;
        let text = "A\u{1f680}\u{457}\nquick\t\u{42f}Z";
        session.event(Event::Text(text))?;
        renderer.frame(&mut session)?;
        click_document_byte(&mut session, 1)?;
        renderer.frame(&mut session)?;
        let (x, y) = editor_point(&mut session, 16);
        session.event(Event::Move(x, y))?;
        assert_eq!(
            session.apps.editor_contents(),
            (
                text,
                Selection {
                    anchor: 1,
                    cursor: 16
                }
            )
        );
        session.event(Event::Up)?;
        session.event(Event::Move(x.saturating_sub(5), y))?;
        assert_eq!(
            session.apps.editor_contents().1,
            Selection {
                anchor: 1,
                cursor: 16
            }
        );

        session.place_active(window_chrome::Mode::SnapLeft)?;
        renderer.frame(&mut session)?;
        click_document_byte(&mut session, 16)?;
        renderer.frame(&mut session)?;
        let (x, y) = editor_point(&mut session, 5);
        session.event(Event::Move(x, y))?;
        assert_eq!(
            session.apps.editor_contents(),
            (
                text,
                Selection {
                    anchor: 16,
                    cursor: 5
                }
            )
        );
        session.event(Event::Up)?;
        Ok(())
    }

    #[test]
    fn editor_drag_cancels_on_stale_maps_lock_and_unrelated_window_drags() -> crate::Result {
        let mut session = Session::new(Mode::Light, false)?;
        let mut renderer = paint::Renderer::new()?;
        session.launch(App::Editor)?;
        session.event(Event::Text("one two"))?;
        renderer.frame(&mut session)?;
        let (target_x, target_y) = editor_point(&mut session, 5);
        click_document_byte(&mut session, 0)?;
        assert!(matches!(session.drag, Some(Drag::SelectEditor { .. })));
        assert!(session.editor_hits.is_empty());
        session.event(Event::Move(target_x, target_y))?;
        assert!(session.drag.is_none());
        assert_eq!(session.apps.editor_contents().1.range(), 0..0);

        renderer.frame(&mut session)?;
        click_document_byte(&mut session, 0)?;
        session.command(Command::Overlay(Overlay::Lock))?;
        session.event(Event::Move(target_x, target_y))?;
        assert!(session.drag.is_none());
        assert_eq!(session.apps.editor_contents().1.range(), 0..0);
        session.command(Command::Dismiss)?;

        renderer.frame(&mut session)?;
        click_document_byte(&mut session, 0)?;
        session.launch(App::Files)?;
        session.event(Event::Move(target_x, target_y))?;
        assert!(session.drag.is_none());
        assert_eq!(session.apps.editor_contents().1.range(), 0..0);
        session.launch(App::Editor)?;
        renderer.frame(&mut session)?;
        let id = session.windows[App::Editor.offset()].unwrap().id;
        let bounds = session
            .scene
            .windows()
            .windows()
            .iter()
            .find(|window| window.id == id)
            .unwrap()
            .bounds;
        let title_x = bounds.x as u32 + 100;
        let title_y = bounds.y as u32 + 10;
        session.event(Event::Down(title_x, title_y))?;
        assert!(matches!(session.drag, Some(Drag::Move { .. })));
        session.event(Event::Move(title_x - 10, title_y))?;
        session.event(Event::Up)?;
        assert_eq!(session.apps.editor_contents().1.range(), 0..0);

        let bounds = session
            .scene
            .windows()
            .windows()
            .iter()
            .find(|window| window.id == id)
            .unwrap()
            .bounds;
        let x = bounds.x as u32 + bounds.width - 5;
        let y = bounds.y as u32 + bounds.height - 5;
        session.event(Event::Down(x, y))?;
        assert!(matches!(session.drag, Some(Drag::Resize { .. })));
        session.event(Event::Move(x + 2, y))?;
        assert_eq!(session.apps.editor_contents().1.range(), 0..0);
        Ok(())
    }

    #[test]
    fn editor_shortcuts_extend_across_multibyte_words_and_newlines() -> crate::Result {
        let mut session = Session::new(Mode::Light, false)?;
        session.launch(App::Editor)?;
        let original = "a \u{457}\u{441}\n\u{43a}\u{456}\u{442} z";
        session.event(Event::Text(original))?;
        assert!(matches!(
            session.keyboard_owner(),
            KeyboardOwner::DocumentMotion
        ));
        for (motion, extend, anchor, cursor) in [
            (EditorMotion::WordLeft, false, 14, 14),
            (EditorMotion::WordLeft, false, 7, 7),
            (EditorMotion::LineEnd, true, 7, 15),
            (EditorMotion::WordLeft, true, 7, 14),
            (EditorMotion::WordLeft, true, 7, 7),
            (EditorMotion::WordLeft, true, 7, 2),
            (EditorMotion::LineStart, true, 7, 0),
            (EditorMotion::WordRight, true, 7, 2),
            (EditorMotion::LineEnd, false, 6, 6),
        ] {
            session.event(Event::EditorMotion { motion, extend })?;
            assert_eq!(
                session.apps.editor_contents(),
                (original, Selection { anchor, cursor })
            );
        }

        session.apps.begin_editor_find();
        assert!(matches!(session.keyboard_owner(), KeyboardOwner::FindTab));
        let motion = || Event::EditorMotion {
            motion: EditorMotion::LineStart,
            extend: true,
        };
        session.event(motion())?;
        assert_eq!(session.apps.editor_contents().1.range(), 6..6);
        session.event(Event::Escape)?;
        session.event(Event::Text("!"))?;
        assert_eq!(
            session.apps.editor_contents().0,
            "a \u{457}\u{441}!\n\u{43a}\u{456}\u{442} z"
        );

        session.command(Command::Overlay(Overlay::Lock))?;
        assert!(matches!(session.keyboard_owner(), KeyboardOwner::Unclaimed));
        session.event(motion())?;
        assert_eq!(session.apps.editor_contents().1.range(), 7..7);
        Ok(())
    }

    #[test]
    fn find_tab_activates_buttons_and_query_click_restores_text_focus() -> crate::Result {
        let mut session = Session::new(Mode::Light, false)?;
        let mut renderer = paint::Renderer::new()?;
        session.launch(App::Editor)?;
        session.event(Event::Text("cat dog cat"))?;
        assert!(!session.editor_owns_tab());
        session.event(Event::FocusTab { backward: false })?;
        assert_eq!(session.apps.editor_contents().0, "cat dog cat");

        session.apps.begin_editor_find();
        assert!(session.editor_owns_tab());
        session.event(Event::FocusTab { backward: false })?;
        session.event(Event::Enter)?;
        assert!(
            !session.editor_owns_tab(),
            "empty query skips directly to Close"
        );

        session.apps.begin_editor_find();
        session.event(Event::Text("cat"))?;
        session.event(Event::FocusTab { backward: false })?;
        session.event(Event::Enter)?;
        assert_eq!(session.apps.editor_contents().1.range(), 8..11);
        session.event(Event::FocusTab { backward: true })?;
        session.event(Event::Enter)?;
        assert_eq!(session.apps.editor_contents().1.range(), 0..3);

        session.event(Event::FocusTab { backward: true })?;
        renderer.frame(&mut session)?;
        let window_id = session.windows[App::Editor.offset()].unwrap().id;
        let bounds = session
            .scene
            .windows()
            .windows()
            .iter()
            .find(|window| window.id == window_id)
            .unwrap()
            .bounds;
        let field = session.action_maps[App::Editor.offset()]
            .iter()
            .find(|target| target.action == 6)
            .unwrap()
            .bounds;
        session.event(Event::Down(
            (bounds.x + field.x + 8) as u32,
            (bounds.y + field.y + 8) as u32,
        ))?;
        session.event(Event::Text("s"))?;
        session.event(Event::Enter)?;
        assert!(
            session.editor_owns_tab(),
            "query field click displaced Close focus"
        );
        assert_eq!(session.apps.editor_contents().0, "cat dog cat");

        session.event(Event::Escape)?;
        assert!(!session.editor_owns_tab());
        session.event(Event::Text("fox"))?;
        assert_eq!(session.apps.editor_contents().0, "fox dog cat");
        Ok(())
    }

    #[test]
    fn pointer_places_utf8_caret_in_floating_and_snapped_editor() -> crate::Result {
        let mut session = Session::new(Mode::Light, false)?;
        let mut renderer = paint::Renderer::new()?;
        session.launch(App::Editor)?;
        session.event(Event::Text("A\u{1f680}\u{457}\tZ"))?;
        renderer.frame(&mut session)?;
        click_document_byte(&mut session, 5)?;
        assert_eq!(
            session.apps.editor_contents().1,
            Selection {
                anchor: 5,
                cursor: 5
            }
        );
        assert!(session.editor_hits.is_empty());

        session.event(Event::Text("#"))?;
        session.place_active(window_chrome::Mode::SnapLeft)?;
        session.apps.begin_editor_find();
        session.event(Event::Text("Z"))?;
        session.event(Event::Enter)?;
        assert!(!session.apps.editor_contents().1.range().is_empty());
        renderer.frame(&mut session)?;
        click_document_byte(&mut session, 8)?;
        assert_eq!(
            session.apps.editor_contents().1,
            Selection {
                anchor: 8,
                cursor: 8
            }
        );

        session.event(Event::Text("!"))?;
        assert_eq!(session.apps.editor_contents().0, "A\u{1f680}#\u{457}!\tZ");
        assert!(session.editor_hits.is_empty());
        Ok(())
    }
}
