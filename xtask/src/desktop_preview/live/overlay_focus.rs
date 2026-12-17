//! Keyboard focus for command panels, scoped to rendered controls.

use std::num::NonZeroU64;

use bnix_ui_focus::{Direction, Edge, Focus, Target, WidgetId};

use super::{Event, Session};

const MAX_PANEL_CONTROLS: usize = 16;

impl Session {
    pub(super) fn panel_key(&mut self, event: Event<'_>) -> crate::Result {
        let current = self.overlay_focus.and_then(|action| {
            self.overlay_map
                .iter()
                .position(|target| target.action == action)
        });
        let direction = match event {
            Event::UpKey => Direction::Backward,
            Event::DownKey => Direction::Forward,
            Event::Enter => {
                if let Some(index) = current {
                    self.command(self.overlay_map[index].action)?;
                }
                return Ok(());
            }
            _ => return Ok(()),
        };
        if self.overlay_map.len() > MAX_PANEL_CONTROLS {
            return Err("command panel exceeds its keyboard focus capacity".into());
        }
        let mut focus = Focus::<MAX_PANEL_CONTROLS, 0>::default();
        let mut targets = [Target {
            id: WidgetId(NonZeroU64::MIN),
            modal: None,
            visible: true,
            enabled: true,
        }; MAX_PANEL_CONTROLS];
        let targets = &mut targets[..self.overlay_map.len()];
        for (index, target) in targets.iter_mut().enumerate() {
            target.id = panel_id(index);
        }
        focus.replace_targets(targets).map_err(super::failure)?;
        let next = if let Some(index) = current {
            focus.focus(panel_id(index)).map_err(super::failure)?;
            focus.step(direction)
        } else {
            focus.focus_edge(match direction {
                Direction::Forward => Edge::First,
                Direction::Backward => Edge::Last,
            })
        };
        self.overlay_focus = next.map(|id| self.overlay_map[id.0.get() as usize - 1].action);
        Ok(())
    }
}

fn panel_id(index: usize) -> WidgetId {
    WidgetId(NonZeroU64::new(index as u64 + 1).expect("bounded panel index"))
}

#[cfg(test)]
mod tests {
    use bnix_ui_theme::Mode;

    use super::*;
    use crate::desktop_preview::live::{Command, Overlay, WIDTH, paint::Renderer, rgb};

    #[test]
    fn panel_focus_follows_actual_rows_and_cannot_survive_lock() -> crate::Result {
        let mut session = Session::new(Mode::Light, false)?;
        let mut renderer = Renderer::new()?;
        session.event(Event::Controls)?;
        session.event(Event::DownKey)?;
        assert_eq!(session.overlay_focus, None);
        renderer.frame(&mut session)?;
        session.event(Event::DownKey)?;
        assert_eq!(session.overlay_focus, Some(Command::Theme(Mode::Light)));
        session.event(Event::DownKey)?;
        assert_eq!(session.overlay_focus, Some(Command::Theme(Mode::Dark)));
        let dark = session
            .overlay_map
            .iter()
            .find(|target| target.action == Command::Theme(Mode::Dark))
            .expect("rendered Dark appearance control")
            .bounds;
        let frame = renderer.frame(&mut session)?;
        let offset = ((dark.y as usize + 1) * WIDTH as usize + dark.x as usize + 16) * 4;
        assert_eq!(
            &frame[offset..offset + 3],
            &rgb(Mode::Light.theme().focus.on_surface)
        );
        session.event(Event::Enter)?;
        assert_eq!(session.mode, Mode::Dark);

        session.command(Command::Overlay(Overlay::Lock))?;
        renderer.frame(&mut session)?;
        session.event(Event::UpKey)?;
        session.event(Event::Enter)?;
        assert_eq!(session.overlay, Some(Overlay::Lock));
        assert_eq!(session.overlay_focus, None);
        assert_eq!(session.mode, Mode::Dark);
        Ok(())
    }

    #[test]
    fn notification_focus_does_not_activate_a_replacement_row() -> crate::Result {
        let mut session = Session::new(Mode::Dark, false)?;
        let mut renderer = Renderer::new()?;
        session.notices.post(0, "First local notice");
        session.notices.post(0, "Second local notice");
        session.command(Command::Overlay(Overlay::Notifications))?;
        renderer.frame(&mut session)?;
        session.event(Event::DownKey)?;
        session.event(Event::DownKey)?;
        assert!(matches!(
            session.overlay_focus,
            Some(Command::DismissNotice(_))
        ));
        session.event(Event::Enter)?;
        renderer.frame(&mut session)?;
        assert_eq!(session.notices.rows().count(), 1);
        session.event(Event::Enter)?;
        assert_eq!(session.notices.rows().count(), 1);
        session.event(Event::UpKey)?;
        assert_eq!(session.overlay_focus, Some(Command::ClearNotices));
        Ok(())
    }
}
