use std::num::NonZeroU64;

use bnix_text_buffer::document::Document;
use bnix_ui_focus::{
    ModalId, Target, WidgetId,
    confirmation::{Button, Confirmation, Controls, Effect},
    dialog::{Dialogs, Key},
    semantics::Name,
};
use bnix_ui_theme::tokens;

use super::{CAPACITY, Ui, t};

pub(super) const CANCEL_RESTORE: u8 = 12;
pub(super) const CONFIRM_RESTORE: u8 = 13;

pub(super) struct RestorePrompt {
    dialogs: Dialogs<3, 1>,
    confirmation: Confirmation<'static, ModalId>,
    modal: ModalId,
    opener: WidgetId,
    cancel: WidgetId,
    confirm: WidgetId,
    current_bytes: Box<[u8]>,
    saved_bytes: Box<[u8]>,
}

impl RestorePrompt {
    pub(super) fn new(ids: &mut u64, doc: &Document<CAPACITY>, uk: bool) -> Option<Self> {
        let saved_bytes = doc.saved_bytes()?.into();
        let current_bytes = doc.buffer().text().as_bytes().into();
        let start = *ids;
        *ids = ids.checked_add(4)?;
        let id = |offset| NonZeroU64::new(start + offset).expect("positive Editor dialog ID");
        let modal = ModalId(id(0));
        let opener = WidgetId(id(1));
        let cancel = WidgetId(id(2));
        let confirm = WidgetId(id(3));
        let mut dialogs = Dialogs::default();
        dialogs
            .replace_targets(&[
                Target {
                    id: opener,
                    modal: None,
                    visible: true,
                    enabled: true,
                },
                Target {
                    id: cancel,
                    modal: Some(modal),
                    visible: true,
                    enabled: true,
                },
                Target {
                    id: confirm,
                    modal: Some(modal),
                    visible: true,
                    enabled: true,
                },
            ])
            .expect("fixed Editor restore targets");
        let label =
            |en, uk_text| Name::new(t(uk, en, uk_text)).expect("bounded Editor restore label");
        let confirmation = Confirmation::open(
            &mut dialogs,
            Controls {
                modal,
                cancel: Button { id: cancel, label: label("Cancel", "\u{421}\u{43a}\u{430}\u{441}\u{443}\u{432}\u{430}\u{442}\u{438}") },
                confirm: Button { id: confirm, label: label("Restore snapshot", "\u{412}\u{456}\u{434}\u{43d}\u{43e}\u{432}\u{438}\u{442}\u{438} \u{43a}\u{43e}\u{43f}\u{456}\u{44e}") },
            },
            modal,
        ).expect("eligible Editor restore controls");
        Some(Self {
            dialogs,
            confirmation,
            modal,
            opener,
            cancel,
            confirm,
            current_bytes,
            saved_bytes,
        })
    }

    fn current_target(&self, doc: &Document<CAPACITY>) -> Option<ModalId> {
        (doc.buffer().text().as_bytes() == &*self.current_bytes
            && doc.saved_bytes() == Some(&*self.saved_bytes))
        .then_some(self.modal)
    }

    pub(super) fn key(&mut self, key: Key, doc: &Document<CAPACITY>) -> Effect<ModalId> {
        let target = self.current_target(doc);
        let effect = self
            .confirmation
            .key(&mut self.dialogs, key, target.as_ref());
        self.check_restored_focus(&effect);
        effect
    }

    pub(super) fn activate(&mut self, action: u8, doc: &Document<CAPACITY>) -> Effect<ModalId> {
        let widget = match action {
            CANCEL_RESTORE => self.cancel,
            CONFIRM_RESTORE => self.confirm,
            _ => return Effect::None,
        };
        let target = self.current_target(doc);
        let effect =
            self.confirmation
                .activate(&mut self.dialogs, self.modal, widget, target.as_ref());
        self.check_restored_focus(&effect);
        effect
    }

    fn check_restored_focus(&self, effect: &Effect<ModalId>) {
        if matches!(
            effect,
            Effect::Cancelled | Effect::Confirmed(_) | Effect::TargetChanged
        ) {
            debug_assert_eq!(self.dialogs.focused(), Some(self.opener));
        }
    }

    pub(super) fn draw(&self, ui: &mut Ui<'_, '_>) -> crate::Result {
        let uk = ui.locale_uk();
        let theme = ui.theme();
        ui.text(
            t(uk, "Restore this session snapshot?", "\u{412}\u{456}\u{434}\u{43d}\u{43e}\u{432}\u{438}\u{442}\u{438} \u{43a}\u{43e}\u{43f}\u{456}\u{44e} \u{446}\u{456}\u{454}\u{457} \u{441}\u{435}\u{441}\u{456}\u{457}?"),
            20, 64, 544, tokens::HEADING, theme.text,
        )?;
        ui.text(
            t(uk, "Unsaved edits will be discarded.", "\u{41d}\u{435}\u{437}\u{431}\u{435}\u{440}\u{435}\u{436}\u{435}\u{43d}\u{456} \u{437}\u{43c}\u{456}\u{43d}\u{438} \u{431}\u{443}\u{434}\u{435} \u{432}\u{442}\u{440}\u{430}\u{447}\u{435}\u{43d}\u{43e}."),
            20, 105, 544, tokens::BODY, theme.secondary_text,
        )?;
        ui.text(
            t(uk, "The snapshot is stored in this preview session.", "\u{41a}\u{43e}\u{43f}\u{456}\u{44f} \u{437}\u{431}\u{435}\u{440}\u{456}\u{433}\u{430}\u{454}\u{442}\u{44c}\u{441}\u{44f} \u{43b}\u{438}\u{448}\u{435} \u{432} \u{446}\u{456}\u{439} \u{441}\u{435}\u{441}\u{456}\u{457}."),
            20, 133, 544, tokens::BODY, theme.secondary_text,
        )?;
        for (index, descriptor) in self.confirmation.descriptors().iter().enumerate() {
            let action = if descriptor.id == self.cancel {
                CANCEL_RESTORE
            } else {
                CONFIRM_RESTORE
            };
            ui.button(
                descriptor.name.as_str(),
                20 + index as u32 * 184,
                178,
                172,
                action,
                self.dialogs.focused() == Some(descriptor.id),
            )?;
        }
        Ok(())
    }
}
