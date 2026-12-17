//! Session-local workspace naming over the stable compositor workspace model.

use std::borrow::Cow;

use bnix_render::workspace::{Error, MAX_WORKSPACE_NAME_BYTES, WorkspaceId, Workspaces};
use bnix_text_buffer::{Direction, Selection, TextBuffer};

use super::{Command, Event, Overlay, Session, failure};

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
}
