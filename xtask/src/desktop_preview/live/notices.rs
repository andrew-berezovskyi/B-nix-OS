//! Shell-only notification history and toast scheduling for the host session.

use core::num::NonZeroU64;

use bnix_render::{
    Rect,
    notifications::{
        Inbox, NoticeId, NoticeView, Row, Screen, SourceId,
        admission::{Admission, Policy},
    },
};

const SHELL_SOURCE: SourceId = SourceId::new(NonZeroU64::MIN);
const TOAST_MILLIS: u64 = 3_000;
pub(super) const TOAST_BOUNDS: Rect = Rect {
    x: 862,
    y: 49,
    width: 402,
    height: 65,
};

#[derive(Clone, Copy)]
pub(super) enum SystemNotice {
    Appearance,
    Locale,
    Motion,
    Controls,
    Layout,
}

impl SystemNotice {
    pub(super) const fn body(self, uk: bool) -> &'static str {
        match (self, uk) {
            (Self::Appearance, false) => "Appearance updated for this session.",
            (Self::Appearance, true) => {
                "\u{41e}\u{444}\u{43e}\u{440}\u{43c}\u{43b}\u{435}\u{43d}\u{43d}\u{44f} \u{441}\u{435}\u{430}\u{43d}\u{441}\u{443} \u{43e}\u{43d}\u{43e}\u{432}\u{43b}\u{435}\u{43d}\u{43e}."
            }
            (Self::Locale, false) => "Desktop language updated.",
            (Self::Locale, true) => {
                "\u{41c}\u{43e}\u{432}\u{443} \u{440}\u{43e}\u{431}\u{43e}\u{447}\u{43e}\u{433}\u{43e} \u{441}\u{442}\u{43e}\u{43b}\u{443} \u{437}\u{43c}\u{456}\u{43d}\u{435}\u{43d}\u{43e}."
            }
            (Self::Motion, false) => "Motion preference updated.",
            (Self::Motion, true) => {
                "\u{41d}\u{430}\u{43b}\u{430}\u{448}\u{442}\u{443}\u{432}\u{430}\u{43d}\u{43d}\u{44f} \u{430}\u{43d}\u{456}\u{43c}\u{430}\u{446}\u{456}\u{457} \u{43e}\u{43d}\u{43e}\u{432}\u{43b}\u{435}\u{43d}\u{43e}."
            }
            (Self::Controls, false) => "Window controls moved.",
            (Self::Controls, true) => {
                "\u{41a}\u{43d}\u{43e}\u{43f}\u{43a}\u{438} \u{432}\u{456}\u{43a}\u{43e}\u{43d} \u{43f}\u{435}\u{440}\u{435}\u{43c}\u{456}\u{449}\u{435}\u{43d}\u{43e}."
            }
            (Self::Layout, false) => "The window layout does not fit the workspace.",
            (Self::Layout, true) => {
                "\u{421}\u{445}\u{435}\u{43c}\u{430} \u{432}\u{456}\u{43a}\u{43e}\u{43d} \u{43d}\u{435} \u{432}\u{43c}\u{456}\u{449}\u{443}\u{454}\u{442}\u{44c}\u{441}\u{44f}."
            }
        }
    }
}

pub(super) struct Center {
    inbox: Inbox,
    admission: Admission,
    pending: Option<(NoticeId, u64)>,
    dnd: bool,
}

impl Center {
    pub(super) fn new() -> Self {
        let mut inbox = Inbox::new();
        inbox.set_screen(Screen::Unlocked);
        let policy = Policy::new(NonZeroU64::new(10_000).unwrap(), 3).unwrap();
        Self {
            inbox,
            admission: Admission::new(policy),
            pending: None,
            dnd: false,
        }
    }

    pub(super) fn post(&mut self, tick: u64, message: &str) {
        if let Ok(id) = self.admission.post(
            &mut self.inbox,
            tick,
            SHELL_SOURCE,
            "B-nix Desktop",
            message,
        ) && self.inbox.toast(id).is_some()
        {
            self.pending = Some((id, tick));
        }
    }

    pub(super) fn set_locked(&mut self, locked: bool) {
        self.inbox.set_screen(if locked {
            Screen::LockedHidden
        } else {
            Screen::Unlocked
        });
        if locked {
            self.pending = None;
        }
    }

    pub(super) fn abandon_toast(&mut self) {
        self.pending = None;
    }

    pub(super) fn toast(&self, tick: u64) -> Option<NoticeView<'_>> {
        let (id, displayed) = self.pending?;
        (tick.saturating_sub(displayed) < TOAST_MILLIS)
            .then(|| self.inbox.toast(id))
            .flatten()
    }

    pub(super) fn rows(&self) -> impl Iterator<Item = NoticeView<'_>> {
        self.inbox.rows().filter_map(|row| match row {
            Row::Notice(notice) => Some(notice),
            Row::Redacted => None,
        })
    }

    pub(super) const fn dnd(&self) -> bool {
        self.dnd
    }

    pub(super) fn toggle_dnd(&mut self) {
        self.dnd = !self.dnd;
        self.inbox.set_do_not_disturb(self.dnd);
        self.pending = None;
    }

    pub(super) fn dismiss(&mut self, id: NoticeId) {
        self.inbox.dismiss(id);
    }

    pub(super) fn clear(&mut self) {
        self.inbox.dismiss_all();
        self.pending = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_post_notices_in_the_active_language() -> crate::Result {
        use super::super::{Command, Session};
        use bnix_ui_theme::Mode;

        let mut session = Session::new(Mode::Dark, true)?;
        session.command(Command::Motion)?;
        assert_eq!(
            session.notice_toast().unwrap().body,
            "Motion preference updated."
        );

        session.command(Command::Locale)?;
        assert!(session.uk);
        assert_eq!(
            session.notice_toast().unwrap().body,
            "\u{41c}\u{43e}\u{432}\u{443} \u{440}\u{43e}\u{431}\u{43e}\u{447}\u{43e}\u{433}\u{43e} \u{441}\u{442}\u{43e}\u{43b}\u{443} \u{437}\u{43c}\u{456}\u{43d}\u{435}\u{43d}\u{43e}."
        );
        assert!(
            session
                .notices
                .rows()
                .any(|notice| notice.body == "Motion preference updated.")
        );

        session.command(Command::Locale)?;
        assert!(!session.uk);
        assert_eq!(
            session.notice_toast().unwrap().body,
            "Desktop language updated."
        );
        Ok(())
    }

    #[test]
    fn toast_duration_lock_and_dnd_never_backfill() {
        let mut center = Center::new();
        center.post(0, "Initial");
        assert_eq!(center.toast(2_999).unwrap().body, "Initial");
        assert!(center.toast(3_000).is_none());
        center.toggle_dnd();
        center.post(3_001, "Quiet");
        assert!(center.toast(3_001).is_none());
        assert_eq!(center.rows().count(), 2);
        center.toggle_dnd();
        assert!(center.toast(3_001).is_none());
        center.set_locked(true);
        center.post(3_002, "While locked");
        assert!(center.rows().next().is_none());
        center.set_locked(false);
        assert_eq!(center.rows().count(), 3);
        assert!(center.toast(3_002).is_none());
        center.clear();
        center.post(3_003, "Still rate limited");
        assert_eq!(center.rows().count(), 0);
    }

    #[test]
    fn painted_notification_controls_dismiss_toggle_and_keep_locked_history_private()
    -> crate::Result {
        use super::super::{Command, Event, Overlay, Session, paint};
        use bnix_ui_theme::Mode;

        let mut session = Session::new(Mode::Dark, true)?;
        let mut renderer = paint::Renderer::new()?;
        session.command(Command::Motion)?;
        assert!(session.notice_toast().is_some());
        renderer.frame(&mut session)?;
        session.event(Event::Down(900, 70))?;
        assert_eq!(session.overlay, Some(Overlay::Notifications));
        renderer.frame(&mut session)?;
        session.event(Event::Down(1190, 168))?;
        assert_eq!(session.notices.rows().count(), 0);
        session.event(Event::Down(1000, 120))?;
        assert!(session.notices.dnd());

        session.command(Command::Dismiss)?;
        session.command(Command::Side)?;
        assert_eq!(session.notices.rows().count(), 1);
        assert!(session.notice_toast().is_none());
        session.command(Command::Overlay(Overlay::Lock))?;
        renderer.frame(&mut session)?;
        assert_eq!(session.notices.rows().count(), 0);
        session.event(Event::Down(1090, 18))?;
        assert_eq!(session.overlay, Some(Overlay::Lock));
        session.command(Command::Dismiss)?;
        assert_eq!(session.notices.rows().count(), 1);
        assert!(session.notice_toast().is_none());

        session.event(Event::Down(1090, 18))?;
        renderer.frame(&mut session)?;
        session.event(Event::Down(1000, 363))?;
        assert_eq!(session.notices.rows().count(), 0);
        Ok(())
    }

    #[test]
    fn lock_transition_invalidates_controls_before_next_paint_and_allows_rendered_resume()
    -> crate::Result {
        use super::super::{Command, Event, Overlay, Session, paint};
        use bnix_ui_theme::Mode;

        let mut session = Session::new(Mode::Dark, false)?;
        let mut renderer = paint::Renderer::new()?;
        session.command(Command::Overlay(Overlay::Controls))?;
        renderer.frame(&mut session)?;
        assert!(!session.overlay_map.is_empty());
        session.command(Command::Overlay(Overlay::Lock))?;
        assert!(session.overlay_map.is_empty());
        session.event(Event::Down(950, 120))?;
        assert_eq!(session.mode, Mode::Dark);
        assert_eq!(session.overlay, Some(Overlay::Lock));
        session.event(Event::Down(600, 510))?;
        assert_eq!(session.overlay, Some(Overlay::Lock));

        renderer.frame(&mut session)?;
        session.event(Event::Down(600, 510))?;
        assert_eq!(session.overlay, None);
        assert!(session.overlay_map.is_empty());
        Ok(())
    }
}
