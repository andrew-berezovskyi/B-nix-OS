//! Session-local workspace naming over the stable compositor workspace model.

use std::borrow::Cow;

use bnix_render::{
    window_stack::WindowId,
    workspace::{Error, MAX_WORKSPACE_NAME_BYTES, WorkspaceId, Workspaces},
};
use bnix_text_buffer::{Direction, Selection, TextBuffer};

use super::{Command, Event, Overlay, Session, WorkspaceDirection, failure};

pub(super) struct Draft {
    pub(super) workspace: WorkspaceId,
    pub(super) buffer: TextBuffer<MAX_WORKSPACE_NAME_BYTES>,
    pub(super) invalid: bool,
}

pub(super) fn label(model: &Workspaces, workspace: WorkspaceId, uk: bool) -> Cow<'_, str> {
    if let Some(name) = model.custom_name(workspace).expect("live workspace ID") {
        return Cow::Borrowed(name);
    }
    let position = model
        .ids()
        .position(|id| id == workspace)
        .expect("live workspace in order");
    let desktop = if uk {
        "\u{421}\u{442}\u{456}\u{43b}"
    } else {
        "Desktop"
    };
    Cow::Owned(format!("{desktop} {}", position + 1))
}

impl Session {
    pub(super) fn open_workspace_name(&mut self, workspace: WorkspaceId) -> crate::Result {
        if self.overlay != Some(Overlay::Overview) || self.workspaces.active() != workspace {
            return Ok(());
        }
        let name = self
            .workspaces
            .custom_name(workspace)
            .map_err(failure)?
            .unwrap_or("");
        let mut buffer = TextBuffer::from_utf8(name.as_bytes()).map_err(failure)?;
        buffer
            .set_selection(Selection {
                anchor: 0,
                cursor: name.len(),
            })
            .map_err(failure)?;
        self.workspace_name = Some(Draft {
            workspace,
            buffer,
            invalid: false,
        });
        self.overlay = Some(Overlay::WorkspaceName);
        self.drag = None;
        Ok(())
    }

    pub(super) fn commit_workspace_name(
        &mut self,
        workspace: WorkspaceId,
        reset: bool,
    ) -> crate::Result {
        let Some(draft) = &mut self.workspace_name else {
            return Ok(());
        };
        if self.overlay != Some(Overlay::WorkspaceName)
            || self.workspaces.active() != workspace
            || draft.workspace != workspace
        {
            return Ok(());
        }
        if draft.invalid && !reset {
            self.overlay_focus = Some(Command::EditWorkspaceName);
            return Ok(());
        }
        let name = (!reset).then(|| draft.buffer.text());
        match self.workspaces.rename(workspace, name) {
            Ok(()) => self.overlay = Some(Overlay::Overview),
            Err(Error::InvalidName) => {
                draft.invalid = true;
                self.overlay_focus = Some(Command::EditWorkspaceName);
            }
            Err(error) => return Err(failure(error).into()),
        }
        Ok(())
    }

    pub(super) fn workspace_name_key(&mut self, event: Event<'_>) -> crate::Result {
        if self.overlay_focus != Some(Command::EditWorkspaceName) {
            return self.panel_key(event);
        }
        let Some(draft) = &mut self.workspace_name else {
            return Ok(());
        };
        match event {
            Event::Text(text) => {
                draft.invalid = text
                    .chars()
                    .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}'))
                    || draft.buffer.paste_graphemes(text.as_bytes()).is_err();
            }
            Event::Backspace => {
                draft.buffer.delete_grapheme(Direction::Earlier);
                draft.invalid = false;
            }
            Event::Enter => {
                let workspace = draft.workspace;
                return self.command(Command::SaveWorkspaceName(workspace));
            }
            _ => return self.panel_key(event),
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Transfer {
    pub(super) source: WorkspaceId,
    pub(super) leaf: WindowId,
}

impl Session {
    pub(super) fn current_workspace_transfer(&mut self) -> Option<Transfer> {
        let source = self.workspaces.active();
        let stack = self.scene.windows();
        let leaf = stack.focused()?;
        self.workspaces
            .overview(stack, source)
            .ok()?
            .any(|window| window.visible && window.id == leaf)
            .then_some(Transfer { source, leaf })
    }

    pub(super) fn open_workspace_transfer(&mut self, transfer: Transfer) {
        if self.overlay == Some(Overlay::Controls)
            && self.workspaces.ids().count() > 1
            && self.current_workspace_transfer() == Some(transfer)
        {
            self.overlay = Some(Overlay::WorkspaceTransfer(transfer));
            self.drag = None;
        }
    }

    pub(super) fn transfer_window(
        &mut self,
        transfer: Transfer,
        destination: WorkspaceId,
    ) -> crate::Result {
        if self.overlay != Some(Overlay::WorkspaceTransfer(transfer))
            || transfer.source == destination
            || self.current_workspace_transfer() != Some(transfer)
        {
            return Ok(());
        }
        match self
            .workspaces
            .move_focused_family(self.scene.windows(), transfer.leaf, destination)
        {
            Ok(()) => {
                self.overlay = None;
                self.drag = None;
            }
            Err(Error::UnknownWorkspace | Error::UnavailableFocus) => {}
            Err(error) => return Err(failure(error).into()),
        }
        Ok(())
    }
}

pub(super) fn tabs(model: &Workspaces) -> [Option<WorkspaceId>; 2] {
    let mut ids = model.ids();
    let first = ids.next();
    let second = ids.next();
    let active = model.active();
    // Preserve the first two slots when they include the active desktop.
    // Beyond those slots the second one displays the active desktop.
    let second = if first == Some(active) || second == Some(active) {
        second
    } else {
        Some(active)
    };
    [first, second]
}

pub(super) fn order_neighbor(
    index: usize,
    count: usize,
    direction: WorkspaceDirection,
) -> Option<usize> {
    match direction {
        WorkspaceDirection::Previous => index.checked_sub(1),
        WorkspaceDirection::Next => (index + 1 < count).then_some(index + 1),
    }
}

impl Session {
    pub(super) fn open_workspace_order(&mut self) {
        if self.overlay == Some(Overlay::WorkspaceManager) {
            self.overlay = Some(Overlay::WorkspaceOrder(self.workspaces.active()));
        }
    }

    pub(super) fn select_ordered_workspace(&mut self, id: WorkspaceId) {
        if matches!(self.overlay, Some(Overlay::WorkspaceOrder(_)))
            && self.workspaces.ids().any(|candidate| candidate == id)
        {
            self.overlay = Some(Overlay::WorkspaceOrder(id));
        }
    }

    pub(super) fn move_ordered_workspace(
        &mut self,
        id: WorkspaceId,
        direction: WorkspaceDirection,
    ) -> crate::Result {
        if self.overlay != Some(Overlay::WorkspaceOrder(id)) {
            return Ok(());
        }
        let mut order: Vec<_> = self.workspaces.ids().collect();
        let Some(index) = order.iter().position(|&candidate| candidate == id) else {
            return Ok(());
        };
        let Some(neighbor) = order_neighbor(index, order.len(), direction) else {
            return Ok(());
        };
        order.swap(index, neighbor);
        self.workspaces.reorder(&order).map_err(failure)?;
        self.overlay_map.clear();
        self.overlay_focus = Some(Command::SelectOrderedWorkspace(id));
        Ok(())
    }

    pub(super) fn create_managed_workspace(&mut self) -> crate::Result {
        if self.overlay != Some(Overlay::WorkspaceManager) {
            return Ok(());
        }
        match self.workspaces.create() {
            Ok(_) => {
                self.overlay_map.clear();
                self.overlay_focus = None;
            }
            Err(Error::Capacity) => {}
            Err(error) => return Err(failure(error).into()),
        }
        Ok(())
    }

    pub(super) fn select_managed_workspace(&mut self, id: WorkspaceId) -> crate::Result {
        if self.overlay == Some(Overlay::WorkspaceManager)
            && self.workspaces.ids().any(|candidate| candidate == id)
        {
            self.select_workspace(id)?;
            self.overlay = None;
        }
        Ok(())
    }

    pub(super) fn remove_managed_workspace(&mut self, id: WorkspaceId) -> crate::Result {
        if self.overlay != Some(Overlay::WorkspaceManager) || self.workspaces.active() == id {
            return Ok(());
        }
        match self.workspaces.remove(id) {
            Ok(()) => {
                self.overlay_map.clear();
                self.overlay_focus = None;
            }
            Err(Error::UnknownWorkspace | Error::OccupiedWorkspace | Error::LastWorkspace) => {}
            Err(error) => return Err(failure(error).into()),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{HEIGHT, WIDTH, arrangement::workspace_tab, paint::Renderer};
    use super::*;
    use bnix_ui_theme::Mode;

    fn open_overview(session: &mut Session, painter: &mut Renderer) -> crate::Result {
        session.event(Event::Controls)?;
        session.command(Command::Overlay(Overlay::Overview))?;
        painter.frame(session)?;
        Ok(())
    }

    fn click(session: &mut Session, command: Command) -> crate::Result {
        let target = session
            .overlay_map
            .iter()
            .find(|target| target.action == command)
            .unwrap();
        session.event(Event::Down(
            target.bounds.x as u32 + 1,
            target.bounds.y as u32 + 1,
        ))
    }

    fn tab_pixels(frame: &[u8]) -> Vec<u8> {
        let bounds = workspace_tab(0);
        (bounds.y as usize..bounds.y as usize + bounds.height as usize)
            .flat_map(|y| {
                let start = (y * WIDTH as usize + bounds.x as usize) * 4;
                &frame[start..start + bounds.width as usize * 4]
            })
            .copied()
            .collect()
    }

    #[test]
    fn painted_workspace_name_uses_real_keyboard_input_and_pointer_reset() -> crate::Result {
        for (mode, uk) in [(Mode::Light, false), (Mode::Dark, true)] {
            let mut session = Session::new(mode, false)?;
            session.uk = uk;
            let mut painter = Renderer::new()?;
            let workspace = session.workspaces.active();
            let caption = if uk {
                "\u{421}\u{442}\u{456}\u{43b} 1"
            } else {
                "Desktop 1"
            };
            let baseline = tab_pixels(painter.frame(&mut session)?);
            assert_eq!(label(&session.workspaces, workspace, uk), caption);
            open_overview(&mut session, &mut painter)?;
            session.event(Event::DownKey)?;
            assert_eq!(
                session.overlay_focus,
                Some(Command::OpenWorkspaceName(workspace))
            );
            session.event(Event::Enter)?;
            painter.frame(&mut session)?;
            assert_eq!(session.overlay_focus, Some(Command::EditWorkspaceName));
            session.event(Event::Text("Work e\u{301}"))?;
            session.event(Event::Backspace)?;
            session.event(Event::Text("\u{e9}"))?;
            session.event(Event::Enter)?;
            assert_eq!(label(&session.workspaces, workspace, uk), "Work \u{e9}");
            assert!(session.workspace_name.is_none());
            session.event(Event::Escape)?;
            assert_ne!(tab_pixels(painter.frame(&mut session)?), baseline);

            open_overview(&mut session, &mut painter)?;
            click(&mut session, Command::OpenWorkspaceName(workspace))?;
            painter.frame(&mut session)?;
            assert_eq!(
                session.workspace_name.as_ref().unwrap().buffer.text(),
                "Work \u{e9}"
            );
            session.event(Event::DownKey)?;
            assert_eq!(
                session.overlay_focus,
                Some(Command::SaveWorkspaceName(workspace))
            );
            session.event(Event::DownKey)?;
            assert_eq!(
                session.overlay_focus,
                Some(Command::ResetWorkspaceName(workspace))
            );
            click(&mut session, Command::ResetWorkspaceName(workspace))?;
            assert_eq!(session.workspaces.custom_name(workspace), Ok(None));
            session.event(Event::Escape)?;
            assert_eq!(tab_pixels(painter.frame(&mut session)?), baseline);
        }
        Ok(())
    }

    #[test]
    fn workspace_name_discards_invalid_or_stale_edits_and_drops_covered_drafts() -> crate::Result {
        let mut session = Session::new(Mode::Dark, false)?;
        let mut painter = Renderer::new()?;
        let first = session.workspaces.active();
        let second = session.workspaces.ids().nth(1).unwrap();

        open_overview(&mut session, &mut painter)?;
        click(&mut session, Command::OpenWorkspaceName(first))?;
        painter.frame(&mut session)?;
        session.event(Event::Text(&"a".repeat(MAX_WORKSPACE_NAME_BYTES + 1)))?;
        session.event(Event::Enter)?;
        assert_eq!(session.overlay, Some(Overlay::WorkspaceName));
        assert!(session.workspace_name.as_ref().unwrap().invalid);
        assert_eq!(session.workspaces.custom_name(first), Ok(None));
        session.event(Event::Text("Fresh"))?;
        session.command(Command::SaveWorkspaceName(second))?;
        assert_eq!(session.workspaces.custom_name(second), Ok(None));
        session.event(Event::Escape)?;
        assert!(session.workspace_name.is_none());

        for cover in [Overlay::Lock, Overlay::Welcome] {
            open_overview(&mut session, &mut painter)?;
            click(&mut session, Command::OpenWorkspaceName(first))?;
            painter.frame(&mut session)?;
            session.event(Event::Text("Pending"))?;
            session.command(Command::Overlay(cover))?;
            session.event(Event::Enter)?;
            session.command(Command::SaveWorkspaceName(first))?;
            assert!(session.workspace_name.is_none());
            assert!(session.overlay_map.is_empty());
            assert_eq!(
                painter.frame(&mut session)?.len(),
                (WIDTH * HEIGHT * 4) as usize
            );
            session.command(Command::Dismiss)?;
        }

        open_overview(&mut session, &mut painter)?;
        click(&mut session, Command::OpenWorkspaceName(first))?;
        painter.frame(&mut session)?;
        session.event(Event::Text("Stale"))?;
        session.select_workspace(second)?;
        assert!(session.workspace_name.is_none());
        session.command(Command::SaveWorkspaceName(first))?;
        assert_eq!(session.workspaces.custom_name(first), Ok(None));
        assert_eq!(session.workspaces.custom_name(second), Ok(None));
        Ok(())
    }

    fn open_manager(session: &mut Session, painter: &mut Renderer) -> crate::Result {
        open_overview(session, painter)?;
        click(session, Command::Overlay(Overlay::WorkspaceManager))?;
        painter.frame(session)?;
        Ok(())
    }

    #[test]
    fn workspace_manager_reaches_capacity_and_switches_with_keyboard_and_fixed_tabs()
    -> crate::Result {
        use super::super::App;
        use bnix_render::workspace::MAX_WORKSPACES;

        let mut session = Session::new(Mode::Dark, false)?;
        let mut painter = Renderer::new()?;
        session.launch(App::Files)?;
        let first = session.workspaces.active();
        let second = session.workspaces.ids().nth(1).unwrap();
        open_manager(&mut session, &mut painter)?;
        for count in 2..MAX_WORKSPACES {
            let create = session
                .overlay_map
                .iter()
                .find(|hit| hit.action == Command::CreateWorkspace)
                .unwrap()
                .bounds;
            let point = (create.x as u32 + 1, create.y as u32 + 1);
            session.event(Event::Down(point.0, point.1))?;
            session.event(Event::Down(point.0, point.1))?;
            assert_eq!(session.workspaces.ids().count(), count + 1);
            assert_eq!(session.workspaces.active(), first);
            painter.frame(&mut session)?;
        }
        assert_eq!(session.active(), Some(App::Files));
        assert!(
            session
                .overlay_map
                .iter()
                .all(|hit| hit.action != Command::CreateWorkspace)
        );
        assert_eq!(
            session
                .overlay_map
                .iter()
                .filter_map(|hit| match hit.action {
                    Command::SelectManagedWorkspace(id) => Some(id),
                    _ => None,
                })
                .count(),
            MAX_WORKSPACES,
        );
        session.command(Command::CreateWorkspace)?;
        assert_eq!(session.workspaces.ids().count(), MAX_WORKSPACES);
        let last = session.workspaces.ids().last().unwrap();
        for _ in 0..session.overlay_map.len() {
            session.event(Event::DownKey)?;
            if session.overlay_focus == Some(Command::SelectManagedWorkspace(last)) {
                break;
            }
        }
        assert_eq!(
            session.overlay_focus,
            Some(Command::SelectManagedWorkspace(last))
        );
        session.event(Event::Enter)?;
        assert_eq!(session.workspaces.active(), last);
        assert_eq!(session.active(), None);
        session.launch(App::Editor)?;
        assert_eq!(tabs(&session.workspaces), [Some(first), Some(last)]);
        painter.frame(&mut session)?;
        let left = workspace_tab(0);
        session.event(Event::Down(left.x as u32 + 1, left.y as u32 + 1))?;
        assert_eq!(session.workspaces.active(), first);
        assert_eq!(session.active(), Some(App::Files));
        assert_eq!(tabs(&session.workspaces), [Some(first), Some(second)]);
        painter.frame(&mut session)?;
        let right = workspace_tab(1);
        session.event(Event::Down(right.x as u32 + 1, right.y as u32 + 1))?;
        assert_eq!(session.workspaces.active(), second);
        session.event(Event::WorkspacePrevious)?;
        session.event(Event::WorkspacePrevious)?;
        assert_eq!(session.workspaces.active(), last);
        assert_eq!(session.active(), Some(App::Editor));
        Ok(())
    }

    #[test]
    fn workspace_manager_rejects_stale_hidden_and_active_removal() -> crate::Result {
        use super::super::App;

        let mut session = Session::new(Mode::Light, false)?;
        let mut painter = Renderer::new()?;
        let first = session.workspaces.active();
        let second = session.workspaces.ids().nth(1).unwrap();
        open_manager(&mut session, &mut painter)?;
        let stale_remove = Command::RemoveWorkspace(second);
        assert!(
            session
                .overlay_map
                .iter()
                .any(|target| target.action == stale_remove)
        );
        click(&mut session, Command::SelectManagedWorkspace(second))?;
        session.launch(App::Terminal)?;
        session.minimize(App::Terminal)?;
        session.select_workspace(first)?;
        open_manager(&mut session, &mut painter)?;
        assert!(
            session
                .overlay_map
                .iter()
                .all(|target| target.action != stale_remove)
        );
        session.command(stale_remove)?;
        session.command(Command::RemoveWorkspace(first))?;
        assert!(session.workspaces.ids().eq([first, second]));

        click(&mut session, Command::CreateWorkspace)?;
        painter.frame(&mut session)?;
        let third = session.workspaces.ids().last().unwrap();
        let remove = Command::RemoveWorkspace(third);
        let row = session
            .overlay_map
            .iter()
            .find(|target| target.action == remove)
            .unwrap()
            .bounds;
        session.event(Event::Down(row.x as u32 + 1, row.y as u32 + 1))?;
        assert!(session.overlay_map.is_empty());
        session.event(Event::Down(row.x as u32 + 1, row.y as u32 + 1))?;
        session.command(remove)?;
        assert!(session.workspaces.ids().eq([first, second]));
        assert!(session.windows[App::Terminal.offset()].unwrap().minimized);

        session.command(Command::Overlay(Overlay::Lock))?;
        session.command(Command::CreateWorkspace)?;
        session.command(Command::SelectManagedWorkspace(second))?;
        assert_eq!(session.overlay, Some(Overlay::Lock));
        assert_eq!(session.workspaces.active(), first);
        assert!(session.workspaces.ids().eq([first, second]));
        Ok(())
    }

    #[test]
    fn workspace_tabs_follow_the_painted_identity_until_a_new_frame() -> crate::Result {
        let mut session = Session::new(Mode::Dark, false)?;
        let mut painter = Renderer::new()?;
        let first = session.workspaces.active();
        let second = session.workspaces.ids().nth(1).unwrap();
        let third = session.workspaces.create().unwrap();
        let right = workspace_tab(1);
        let press_right = |session: &mut Session| {
            session.event(Event::Down(right.x as u32 + 1, right.y as u32 + 1))
        };

        painter.frame(&mut session)?;
        session.event(Event::WorkspacePrevious)?;
        assert_eq!(session.workspaces.active(), third);
        assert_eq!(tabs(&session.workspaces), [Some(first), Some(third)]);
        press_right(&mut session)?;
        assert_eq!(session.workspaces.active(), second);

        session.event(Event::WorkspacePrevious)?;
        painter.frame(&mut session)?;
        session.event(Event::Controls)?;
        session.command(Command::Overlay(Overlay::Overview))?;
        session.command(Command::Overlay(Overlay::WorkspaceManager))?;
        session.command(Command::RemoveWorkspace(second))?;
        session.command(Command::RemoveWorkspace(third))?;
        session.command(Command::CreateWorkspace)?;
        let replacement = session.workspaces.ids().nth(1).unwrap();
        assert_ne!(replacement, second);
        session.event(Event::Escape)?;
        press_right(&mut session)?;
        assert_eq!(session.workspaces.active(), first);
        painter.frame(&mut session)?;
        press_right(&mut session)?;
        assert_eq!(session.workspaces.active(), replacement);

        session.event(Event::WorkspacePrevious)?;
        for overlay in [Overlay::Lock, Overlay::Welcome] {
            painter.frame(&mut session)?;
            session.command(Command::Overlay(overlay))?;
            painter.frame(&mut session)?;
            session.command(Command::Dismiss)?;
            press_right(&mut session)?;
            assert_eq!(session.workspaces.active(), first);
        }
        Ok(())
    }

    #[test]
    fn ordering_uses_stable_ids_and_preserves_the_active_window_at_capacity() -> crate::Result {
        use super::super::{App, HEIGHT, WIDTH, paint::overlay_rect};
        use bnix_render::workspace::MAX_WORKSPACES;

        let mut session = Session::new(Mode::Dark, false)?;
        let mut painter = Renderer::new()?;
        let first = session.workspaces.active();
        let second = session.workspaces.ids().nth(1).unwrap();
        let third = session.workspaces.create().unwrap();
        for _ in 3..MAX_WORKSPACES {
            session.workspaces.create().unwrap();
        }
        session.select_workspace(second)?;
        session.launch(App::Editor)?;
        let editor = session.windows[App::Editor.offset()].unwrap().id;
        session.select_workspace(first)?;
        session.launch(App::Files)?;
        let focused = session.scene.windows().focused();
        open_manager(&mut session, &mut painter)?;
        session.event(Event::UpKey)?;
        assert_eq!(session.overlay_focus, Some(Command::OpenWorkspaceOrder));
        session.event(Event::Enter)?;
        painter.frame(&mut session)?;
        assert_eq!(session.overlay, Some(Overlay::WorkspaceOrder(first)));
        let bounds = overlay_rect(Overlay::WorkspaceOrder(first));
        assert!(bounds.x >= 0 && bounds.y >= 0);
        assert!(
            bounds.x as u32 + bounds.width <= WIDTH && bounds.y as u32 + bounds.height <= HEIGHT
        );
        assert_eq!(
            session
                .overlay_map
                .iter()
                .filter(|hit| matches!(hit.action, Command::SelectOrderedWorkspace(_)))
                .count(),
            MAX_WORKSPACES
        );
        assert!(session.overlay_map.iter().all(|hit| {
            hit.bounds.x >= bounds.x
                && hit.bounds.y >= bounds.y
                && hit.bounds.x + hit.bounds.width as i32 <= bounds.x + bounds.width as i32
                && hit.bounds.y + hit.bounds.height as i32 <= bounds.y + bounds.height as i32
        }));
        assert!(session.overlay_map.iter().all(|hit| {
            hit.action != Command::MoveOrderedWorkspace(first, WorkspaceDirection::Previous)
        }));
        let stale = Command::MoveOrderedWorkspace(first, WorkspaceDirection::Next);
        let stale_rect = session
            .overlay_map
            .iter()
            .find(|hit| hit.action == stale)
            .unwrap()
            .bounds;
        click(&mut session, Command::SelectOrderedWorkspace(second))?;
        session.event(Event::Down(
            stale_rect.x as u32 + 1,
            stale_rect.y as u32 + 1,
        ))?;
        session.command(stale)?;
        assert!(session.workspaces.ids().take(3).eq([first, second, third]));
        painter.frame(&mut session)?;
        session.event(Event::UpKey)?;
        assert_eq!(
            session.overlay_focus,
            Some(Command::MoveOrderedWorkspace(
                second,
                WorkspaceDirection::Next
            ))
        );
        session.event(Event::Enter)?;
        assert_eq!(
            session.overlay_focus,
            Some(Command::SelectOrderedWorkspace(second))
        );
        assert!(session.workspaces.ids().take(3).eq([first, third, second]));
        assert_eq!(session.workspaces.active(), first);
        assert_eq!(session.scene.windows().focused(), focused);
        assert!(
            session
                .workspaces
                .overview(session.scene.windows(), second)
                .unwrap()
                .any(|window| window.id == editor && !window.visible)
        );

        painter.frame(&mut session)?;
        click(
            &mut session,
            Command::MoveOrderedWorkspace(second, WorkspaceDirection::Previous),
        )?;
        assert!(session.workspaces.ids().take(3).eq([first, second, third]));
        session.command(Command::Overlay(Overlay::Lock))?;
        session.event(Event::Enter)?;
        session.command(Command::MoveOrderedWorkspace(
            second,
            WorkspaceDirection::Next,
        ))?;
        assert!(session.workspaces.ids().take(3).eq([first, second, third]));
        Ok(())
    }

    #[test]
    fn reordering_keeps_top_bar_clicks_tied_to_the_last_painted_id() -> crate::Result {
        let mut session = Session::new(Mode::Light, false)?;
        let mut painter = Renderer::new()?;
        let first = session.workspaces.active();
        let second = session.workspaces.ids().nth(1).unwrap();
        let third = session.workspaces.create().unwrap();
        open_manager(&mut session, &mut painter)?;
        click(&mut session, Command::OpenWorkspaceOrder)?;
        painter.frame(&mut session)?;
        click(&mut session, Command::SelectOrderedWorkspace(third))?;
        painter.frame(&mut session)?;
        click(
            &mut session,
            Command::MoveOrderedWorkspace(third, WorkspaceDirection::Previous),
        )?;
        session.event(Event::Escape)?;
        let slot = workspace_tab(1);
        let click_slot = |session: &mut Session| {
            session.event(Event::Down(slot.x as u32 + 1, slot.y as u32 + 1))
        };
        click_slot(&mut session)?;
        assert_eq!(session.workspaces.active(), second);
        session.select_workspace(first)?;
        painter.frame(&mut session)?;
        click_slot(&mut session)?;
        assert_eq!(session.workspaces.active(), third);
        Ok(())
    }

    #[test]
    fn workspace_transfer_selects_an_explicit_destination_and_keeps_source_focus() -> crate::Result
    {
        use super::super::{App, paint::overlay_rect};
        use bnix_render::workspace::MAX_WORKSPACES;

        let mut session = Session::new(Mode::Dark, false)?;
        let mut painter = Renderer::new()?;
        let source = session.workspaces.active();
        for _ in 2..MAX_WORKSPACES {
            session.workspaces.create().unwrap();
        }
        let destination = session.workspaces.ids().last().unwrap();
        session
            .workspaces
            .rename(destination, Some("Projects"))
            .unwrap();
        session.launch(App::Files)?;
        session.launch(App::Editor)?;
        let transfer = session.current_workspace_transfer().unwrap();
        let opener = Command::OpenWorkspaceTransfer(transfer);
        session.event(Event::Controls)?;
        painter.frame(&mut session)?;
        session.event(Event::UpKey)?;
        session.event(Event::UpKey)?;
        assert_eq!(session.overlay_focus, Some(opener));
        session.event(Event::Enter)?;
        painter.frame(&mut session)?;
        let overlay = Overlay::WorkspaceTransfer(transfer);
        assert_eq!(session.overlay, Some(overlay));
        assert_eq!(session.overlay_focus, None);
        session.event(Event::Enter)?;
        assert_eq!(session.overlay, Some(overlay));
        assert_eq!(session.active(), Some(App::Editor));
        let bounds = overlay_rect(overlay);
        assert!(bounds.x >= 0 && bounds.y >= 0);
        assert!(
            bounds.x as u32 + bounds.width <= WIDTH && bounds.y as u32 + bounds.height <= HEIGHT
        );
        assert_eq!(session.overlay_map.len(), MAX_WORKSPACES - 1);
        assert!(session.overlay_map.iter().all(|target| {
            target.bounds.x >= bounds.x
                && target.bounds.y >= bounds.y
                && target.bounds.x + target.bounds.width as i32 <= bounds.x + bounds.width as i32
                && target.bounds.y + target.bounds.height as i32 <= bounds.y + bounds.height as i32
        }));

        session.event(Event::UpKey)?;
        assert_eq!(
            session.overlay_focus,
            Some(Command::TransferWindow(transfer, destination))
        );
        session.event(Event::Enter)?;
        assert_eq!(session.overlay, None);
        assert_eq!(session.workspaces.active(), source);
        assert_eq!(session.active(), Some(App::Files));
        assert_eq!(session.workspace_for(transfer.leaf)?, destination);
        assert_eq!(
            session.scene.windows().clipped_bounds(transfer.leaf),
            Ok(None)
        );
        session.select_workspace(destination)?;
        assert_eq!(session.active(), Some(App::Editor));
        assert!(
            session
                .scene
                .windows()
                .clipped_bounds(transfer.leaf)
                .unwrap()
                .is_some()
        );

        let back = session.current_workspace_transfer().unwrap();
        session.event(Event::Controls)?;
        painter.frame(&mut session)?;
        click(&mut session, Command::OpenWorkspaceTransfer(back))?;
        painter.frame(&mut session)?;
        click(&mut session, Command::TransferWindow(back, source))?;
        assert_eq!(session.workspaces.active(), destination);
        assert_eq!(session.active(), None);
        assert_eq!(session.workspace_for(transfer.leaf)?, source);
        Ok(())
    }

    #[test]
    fn workspace_transfer_rejects_stale_opener_leaf_destination_and_covered_actions()
    -> crate::Result {
        use super::super::App;

        let mut session = Session::new(Mode::Light, false)?;
        let mut painter = Renderer::new()?;
        session.launch(App::Files)?;
        let files = session.current_workspace_transfer().unwrap();
        session.launch(App::Editor)?;
        let editor = session.current_workspace_transfer().unwrap();
        let destination = session.workspaces.ids().nth(1).unwrap();
        let editor_opener = Command::OpenWorkspaceTransfer(editor);
        let files_opener = Command::OpenWorkspaceTransfer(files);
        session.event(Event::Controls)?;
        painter.frame(&mut session)?;
        session.scene.windows().focus(files.leaf).unwrap();
        click(&mut session, editor_opener)?;
        assert_eq!(session.overlay, Some(Overlay::Controls));

        painter.frame(&mut session)?;
        click(&mut session, files_opener)?;
        painter.frame(&mut session)?;
        let old_target = Command::TransferWindow(files, destination);
        session.scene.windows().focus(editor.leaf).unwrap();
        click(&mut session, old_target)?;
        assert_eq!(session.workspace_for(files.leaf)?, files.source);
        assert_eq!(session.active(), Some(App::Editor));

        session.scene.windows().focus(files.leaf).unwrap();
        session.workspaces.remove(destination).unwrap();
        let replacement = session.workspaces.create().unwrap();
        click(&mut session, old_target)?;
        assert_eq!(session.workspace_for(files.leaf)?, files.source);
        assert_ne!(destination, replacement);
        for cover in [Overlay::Lock, Overlay::Welcome] {
            session.command(Command::Overlay(cover))?;
            session.command(files_opener)?;
            session.command(Command::TransferWindow(files, replacement))?;
            assert_eq!(session.overlay, Some(cover));
            assert!(session.overlay_map.is_empty());
            painter.frame(&mut session)?;
            session.command(Command::Dismiss)?;
        }
        assert_eq!(session.workspaces.active(), files.source);
        assert_eq!(session.workspace_for(editor.leaf)?, editor.source);
        assert_eq!(session.workspace_for(files.leaf)?, files.source);
        Ok(())
    }

    #[test]
    fn one_workspace_has_no_transfer_target_and_follow_shortcut_keeps_focus() -> crate::Result {
        use super::super::App;

        let mut session = Session::new(Mode::Dark, false)?;
        let mut painter = Renderer::new()?;
        let source = session.workspaces.active();
        let other = session.workspaces.ids().nth(1).unwrap();
        session.workspaces.remove(other).unwrap();
        session.launch(App::Editor)?;
        let transfer = session.current_workspace_transfer().unwrap();
        session.event(Event::WorkspaceMoveNext)?;
        assert_eq!(session.workspaces.active(), source);
        assert_eq!(session.scene.windows().focused(), Some(transfer.leaf));
        session.event(Event::Controls)?;
        painter.frame(&mut session)?;
        assert!(
            session
                .overlay_map
                .iter()
                .all(|target| { !matches!(target.action, Command::OpenWorkspaceTransfer(_)) })
        );
        session.command(Command::OpenWorkspaceTransfer(transfer))?;
        assert_eq!(session.overlay, Some(Overlay::Controls));
        Ok(())
    }
}
