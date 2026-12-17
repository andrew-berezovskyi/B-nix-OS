//! Session-only workspace membership, window placement and compact app hit mapping.

use bnix_render::{
    scale::WidthFit,
    window_chrome::{Error as PlacementError, Mode, Placement},
    window_stack::ResizeLimits,
};

use super::*;

pub(super) const fn workspace_tab(index: usize) -> Rect {
    Rect {
        x: 323 + 118 * index as i32,
        y: 4,
        width: 112,
        height: TITLEBAR_HEIGHT - 8,
    }
}

/// Inclusive start and exclusive end for the scaled body. The frame stays
/// unscaled and never forwards input into the body.
pub(super) fn compact_body_end(width: u32) -> u32 {
    TITLEBAR_HEIGHT + compact_fit(width).map_or(0, |fit| fit.destination().height)
}

pub(super) fn compact_fit(width: u32) -> Option<WidthFit> {
    WidthFit::new(
        Extent {
            width: APP_WIDTH - 2,
            height: APP_HEIGHT - TITLEBAR_HEIGHT,
        },
        width.checked_sub(2)?,
    )
}

pub(super) fn app_input(width: u32, x: u32, y: u32) -> Option<(u32, u32)> {
    if width >= APP_WIDTH {
        return Some((x, y));
    }
    let source = compact_fit(width)?.sample(Point {
        x: x.checked_sub(1)?,
        y: y.checked_sub(TITLEBAR_HEIGHT)?,
    })?;
    Some((source.x + 1, source.y + TITLEBAR_HEIGHT))
}

impl Session {
    pub(super) fn workspace_for(&mut self, id: WindowId) -> crate::Result<WorkspaceId> {
        let stack = self.scene.windows();
        for workspace in self.workspaces.ids() {
            if self
                .workspaces
                .overview(stack, workspace)
                .map_err(failure)?
                .any(|window| window.id == id)
            {
                return Ok(workspace);
            }
        }
        Err("host window missing workspace membership".into())
    }

    pub(super) fn minimize(&mut self, app: App) -> crate::Result {
        let record = self.windows[app.offset()]
            .as_mut()
            .expect("open application");
        self.scene
            .windows()
            .set_family_visible(record.id, false)
            .map_err(failure)?;
        record.minimized = true;
        Ok(())
    }

    pub(super) fn select_workspace(&mut self, target: WorkspaceId) -> crate::Result {
        if self.workspaces.active() == target {
            return Ok(());
        }
        let stack = self.scene.windows();
        let minimized: Vec<_> = self
            .workspaces
            .overview(stack, target)
            .map_err(failure)?
            .filter(|window| {
                self.windows
                    .iter()
                    .flatten()
                    .any(|record| record.id == window.id && record.minimized)
            })
            .map(|window| window.id)
            .collect();
        self.workspaces
            .activate_workspace(stack, target, &minimized)
            .map_err(failure)?;
        self.overlay = None;
        self.overlay_map.clear();
        self.overlay_focus = None;
        self.workspace_name = None;
        self.drag = None;
        Ok(())
    }

    pub(super) fn cycle_workspace(&mut self, direction: WorkspaceDirection) -> crate::Result {
        self.select_workspace(self.workspaces.adjacent(direction))
    }

    pub(super) fn move_active_window(&mut self) -> crate::Result {
        let stack = self.scene.windows();
        let Some(id) = stack.focused_root() else {
            return Ok(());
        };
        let previous = self.workspaces.active();
        let target = self
            .workspaces
            .ids()
            .find(|id| *id != previous)
            .expect("two workspaces");
        // Hide this window before changing workspace so the switch can
        // remember the best surviving focus in the source workspace.
        stack.set_family_visible(id, false).map_err(failure)?;
        self.workspaces
            .move_window(stack, id, target)
            .map_err(failure)?;
        self.select_workspace(target)?;
        self.scene.windows().focus(id).map_err(failure)?;
        Ok(())
    }

    pub(super) fn place_active(&mut self, mode: Mode) -> crate::Result {
        let Some(app) = self.active() else {
            return Ok(());
        };
        let record = self.windows[app.offset()]
            .as_mut()
            .expect("focused application");
        let stack = self.scene.windows();
        let placement = if record.placement.mode() == Mode::Floating {
            let bounds = stack
                .windows()
                .iter()
                .find(|window| window.id == record.id)
                .expect("open window")
                .bounds;
            Placement::new(bounds).map_err(failure)?
        } else {
            record.placement
        };
        let minimum_width = match mode {
            Mode::SnapLeft | Mode::SnapRight => 600,
            Mode::Floating | Mode::Maximized => APP_WIDTH,
        };
        let extent = stack.output_extent();
        let Ok(limits) = ResizeLimits::new((minimum_width, APP_HEIGHT), extent) else {
            self.notify(SystemNotice::Layout);
            return Ok(());
        };
        let area = ShellLayout::new(
            Extent {
                width: extent.0,
                height: extent.1,
            },
            Items {
                apps: APP_COUNT as u8,
                ..Items::default()
            },
        )
        .map_err(failure)?
        .workspace();
        let proposal = match placement.propose_with_limits(mode, area, limits) {
            Ok(proposal) => proposal,
            Err(PlacementError::MinimumSize | PlacementError::MaximumSize) => {
                self.notify(SystemNotice::Layout);
                return Ok(());
            }
            Err(error) => return Err(failure(error).into()),
        };
        let bounds = proposal.bounds();
        stack
            .move_to(record.id, bounds.x, bounds.y)
            .map_err(failure)?;
        stack
            .resize(record.id, bounds.width, bounds.height)
            .map_err(failure)?;
        record.placement = proposal;
        self.drag = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bnix_ui_theme::Mode as ThemeMode;

    fn bounds(session: &mut Session, app: App) -> Rect {
        let id = session.windows[app.offset()].expect("app opened").id;
        session
            .scene
            .windows()
            .windows()
            .iter()
            .find(|window| window.id == id)
            .unwrap()
            .bounds
    }

    #[test]
    fn snap_halves_share_no_pixels_and_restore_moved_floating_bounds() -> crate::Result {
        let mut session = Session::new(ThemeMode::Dark, false)?;
        session.launch(App::Files)?;
        let id = session.windows[App::Files.offset()].unwrap().id;
        session
            .scene
            .windows()
            .move_to(id, 113, 85)
            .map_err(failure)?;
        let floating = bounds(&mut session, App::Files);
        session.event(Event::SnapLeft)?;
        let left = bounds(&mut session, App::Files);
        session.event(Event::SnapRight)?;
        let right = bounds(&mut session, App::Files);
        let workspace = session.shell_layout()?.workspace();
        assert_eq!(left.x, workspace.x as i32);
        assert_eq!(right.x, left.x + left.width as i32);
        assert_eq!(left.width + right.width, workspace.width);
        assert_eq!(
            (left.y, left.height),
            (workspace.y as i32, workspace.height)
        );
        session.event(Event::RestoreWindow)?;
        assert_eq!(bounds(&mut session, App::Files), floating);
        assert_eq!(app_input(640, 320, 100), Some((400, 116)));
        assert_eq!(app_input(640, 0, 100), None);
        assert_eq!(app_input(640, 639, 100), None);
        assert_eq!(app_input(640, 1, compact_body_end(640)), None);
        Ok(())
    }

    #[test]
    fn current_output_limits_reject_a_narrow_snap_without_losing_floating_restore() -> crate::Result
    {
        let mut session = Session::new(ThemeMode::Dark, false)?;
        session.launch(App::Files)?;
        let floating = bounds(&mut session, App::Files);
        session.event(Event::SnapRight)?;
        let snapped = bounds(&mut session, App::Files);
        let output = Layout::new(1_000, HEIGHT, 4_000, PixelFormat::Rgba8888).map_err(failure)?;
        session
            .scene
            .reconfigure_output(output, None, None)
            .map_err(failure)?;
        session.scene.windows().clear_damage();
        session.event(Event::SnapLeft)?;
        assert!(session.scene.windows().damage().is_empty());
        assert_eq!(bounds(&mut session, App::Files), snapped);
        assert_eq!(
            session.windows[App::Files.offset()]
                .unwrap()
                .placement
                .mode(),
            Mode::SnapRight
        );

        session.event(Event::RestoreWindow)?;
        assert_eq!(bounds(&mut session, App::Files), floating);
        session
            .scene
            .reconfigure_output(session.layout, None, None)
            .map_err(failure)?;
        session.event(Event::SnapLeft)?;
        assert_eq!(bounds(&mut session, App::Files).width, WIDTH / 2);
        session.event(Event::RestoreWindow)?;
        assert_eq!(bounds(&mut session, App::Files), floating);
        Ok(())
    }

    #[test]
    fn rendered_controls_snap_and_route_clicks_into_the_scaled_body() -> crate::Result {
        let mut session = Session::new(ThemeMode::Light, false)?;
        let mut painter = paint::Renderer::new()?;
        session.launch(App::Files)?;
        session.event(Event::Text("no-such-preview-entry"))?;
        session.pointer_down(1200, 18)?;
        painter.frame(&mut session)?;
        session.pointer_down(930, 428)?;
        assert_eq!(bounds(&mut session, App::Files).width, WIDTH / 2);
        painter.frame(&mut session)?;
        let actions = &session.action_maps[App::Files.offset()];
        let documents = apps::FILE_OPEN + 2;
        assert!(actions.iter().all(|target| target.action != documents));
        let clear = actions
            .iter()
            .find(|target| target.action == apps::FILE_CLEAR)
            .expect("filtered Files clear button")
            .bounds;
        let window = bounds(&mut session, App::Files);
        let x = (1..window.width - 1)
            .find(|&x| {
                app_input(window.width, x, 112).is_some_and(|(x, _)| x == clear.x as u32 + 10)
            })
            .expect("scaled clear button x");
        let y = (TITLEBAR_HEIGHT..compact_body_end(window.width))
            .find(|&y| app_input(window.width, x, y).is_some_and(|(_, y)| y == clear.y as u32 + 10))
            .expect("scaled clear button y");
        session.pointer_down(window.x as u32 + x, window.y as u32 + y)?;
        painter.frame(&mut session)?;
        assert!(
            session.action_maps[App::Files.offset()]
                .iter()
                .any(|target| target.action == documents)
        );

        session.pointer_down(490, 18)?;
        assert_eq!(session.active(), None);
        session.pointer_down(375, 18)?;
        assert_eq!(session.active(), Some(App::Files));
        Ok(())
    }

    #[test]
    fn workspace_navigation_preserves_focus_minimize_and_placement() -> crate::Result {
        let mut session = Session::new(ThemeMode::Dark, false)?;
        session.launch(App::Files)?;
        session.launch(App::Terminal)?;
        session.minimize(App::Terminal)?;
        session.event(Event::SnapLeft)?;
        let files = bounds(&mut session, App::Files);
        session.event(Event::WorkspaceNext)?;
        assert_eq!(session.active(), None);
        assert_eq!(session.scene.windows().hit_test(20, 100), None);
        session.launch(App::Settings)?;
        assert_eq!(session.active(), Some(App::Settings));
        session.event(Event::WorkspacePrevious)?;
        assert_eq!(session.active(), Some(App::Files));
        assert_eq!(bounds(&mut session, App::Files), files);
        let terminal = session.windows[App::Terminal.offset()].unwrap();
        assert!(terminal.minimized);
        assert!(
            session
                .scene
                .windows()
                .windows()
                .iter()
                .any(|window| { window.id == terminal.id && !window.visible })
        );
        session.launch(App::Terminal)?;
        assert_eq!(session.active(), Some(App::Terminal));
        session.event(Event::WorkspaceMoveNext)?;
        assert_eq!(session.active(), Some(App::Terminal));
        session.event(Event::WorkspacePrevious)?;
        assert_eq!(session.active(), Some(App::Files));
        session.launch(App::Terminal)?;
        assert_eq!(session.active(), Some(App::Terminal));
        let terminal_workspace = session.workspaces.active();
        assert_eq!(
            session.workspace_for(session.windows[App::Terminal.offset()].unwrap().id)?,
            terminal_workspace
        );
        Ok(())
    }

    #[test]
    fn settings_apply_moves_the_active_titlebar_close_target() -> crate::Result {
        use bnix_preferences::{WindowControls, panel::Row};

        let mut session = Session::new(ThemeMode::Dark, false)?;
        let mut painter = paint::Renderer::new()?;
        session.launch(App::Settings)?;
        painter.frame(&mut session)?;
        let window = bounds(&mut session, App::Settings);
        let click_row = |session: &mut Session, row: Row| {
            let hit = session.action_maps[App::Settings.offset()]
                .iter()
                .find(|target| target.action == row as u8)
                .expect("visible Settings control")
                .bounds;
            session.pointer_down((window.x + hit.x + 8) as u32, (window.y + hit.y + 8) as u32)
        };
        click_row(&mut session, Row::WindowControls)?;
        assert_eq!(session.side, Side::Right);
        click_row(&mut session, Row::Discard)?;
        assert_eq!(session.side, Side::Right);
        click_row(&mut session, Row::WindowControls)?;
        click_row(&mut session, Row::Apply)?;
        assert_eq!(session.side, Side::Left);
        assert_eq!(
            session.apps.applied_preferences().window_controls,
            WindowControls::Left
        );

        painter.frame(&mut session)?;
        session.pointer_down(window.x as u32 + 8, window.y as u32 + 8)?;
        assert!(session.windows[App::Settings.offset()].is_none());
        Ok(())
    }
}
