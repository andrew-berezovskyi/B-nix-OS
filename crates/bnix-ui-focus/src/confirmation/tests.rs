use super::*;
use core::num::NonZeroU64;

use crate::Target;

type FocusOwner = Dialogs<4, 2>;

fn widget(value: u64) -> WidgetId {
    WidgetId(NonZeroU64::new(value).unwrap())
}

fn modal(value: u64) -> ModalId {
    ModalId(NonZeroU64::new(value).unwrap())
}

fn controls() -> Controls<'static> {
    Controls {
        modal: modal(1),
        cancel: Button {
            id: widget(2),
            label: Name::new("Cancel").unwrap(),
        },
        confirm: Button {
            id: widget(3),
            label: Name::new("Discard").unwrap(),
        },
    }
}

fn declarations(enabled: bool) -> [Target; 4] {
    [
        Target {
            id: widget(1),
            modal: None,
            visible: true,
            enabled: true,
        },
        Target {
            id: widget(2),
            modal: Some(modal(1)),
            visible: true,
            enabled: true,
        },
        Target {
            id: widget(3),
            modal: Some(modal(1)),
            visible: true,
            enabled,
        },
        Target {
            id: widget(4),
            modal: Some(modal(2)),
            visible: true,
            enabled: true,
        },
    ]
}

#[test]
fn enter_defaults_to_cancel_and_escape_restores_enclosing_focus() {
    for key in [Key::Enter, Key::Escape] {
        let mut dialogs = FocusOwner::default();
        dialogs.replace_targets(&declarations(true)).unwrap();
        let controls = controls();
        let mut confirmation = Confirmation::open(&mut dialogs, controls, 19).unwrap();
        assert_eq!(dialogs.focused(), Some(controls.cancel.id));
        let descriptors = confirmation.descriptors();
        let semantic = Projection::new(dialogs.focus_owner(), &descriptors).unwrap();
        assert_eq!(
            semantic.controls().next().unwrap().descriptor.name.as_str(),
            "Cancel"
        );
        assert_eq!(
            confirmation.key(&mut dialogs, key, Some(&19)),
            Effect::Cancelled
        );
        assert_eq!(dialogs.focused(), Some(widget(1)));
        assert_eq!(dialogs.active(), None);
        assert_eq!(
            confirmation.activate(&mut dialogs, controls.modal, controls.confirm.id, Some(&19)),
            Effect::None
        );
    }
}

#[test]
fn keyboard_confirmation_requires_deliberate_focus_and_matching_target() {
    for current in [Some(19), Some(20), None] {
        let mut dialogs = FocusOwner::default();
        dialogs.replace_targets(&declarations(true)).unwrap();
        let controls = controls();
        let mut confirmation = Confirmation::open(&mut dialogs, controls, 19).unwrap();
        assert_eq!(
            confirmation.key(&mut dialogs, Key::BackTab, current.as_ref()),
            Effect::FocusChanged(controls.confirm.id)
        );
        assert_eq!(
            confirmation.key(&mut dialogs, Key::Enter, current.as_ref()),
            if current == Some(19) {
                Effect::Confirmed(19)
            } else {
                Effect::TargetChanged
            }
        );
        assert_eq!(dialogs.focused(), Some(widget(1)));
        assert_eq!(
            confirmation.key(&mut dialogs, Key::Enter, current.as_ref()),
            Effect::None
        );
    }
}

#[test]
fn pointer_and_keyboard_reject_disabled_unrelated_and_covered_controls() {
    let mut dialogs = FocusOwner::default();
    dialogs.replace_targets(&declarations(false)).unwrap();
    let controls = controls();
    let mut confirmation = Confirmation::open(&mut dialogs, controls, 19).unwrap();
    assert_eq!(
        confirmation.key(&mut dialogs, Key::Tab, Some(&19)),
        Effect::None
    );
    for (modal, id) in [
        (modal(2), controls.confirm.id),
        (controls.modal, widget(1)),
        (controls.modal, controls.confirm.id),
    ] {
        assert_eq!(
            confirmation.activate(&mut dialogs, modal, id, Some(&19)),
            Effect::None
        );
    }
    dialogs.replace_targets(&declarations(true)).unwrap();
    let covering = Dialog {
        id: modal(2),
        initial: None,
        default: None,
        allow_cancel: true,
    };
    dialogs.open(covering).unwrap();
    assert_eq!(
        confirmation.key(&mut dialogs, Key::Escape, Some(&19)),
        Effect::None
    );
    assert_eq!(
        confirmation.activate(&mut dialogs, controls.modal, controls.confirm.id, Some(&19)),
        Effect::None
    );
    dialogs.close(covering.id).unwrap();
    assert_eq!(dialogs.focused(), Some(controls.cancel.id));
    assert_eq!(
        confirmation.activate(&mut dialogs, controls.modal, controls.confirm.id, Some(&19)),
        Effect::Confirmed(19)
    );
    assert_eq!(dialogs.focused(), Some(widget(1)));
}

#[test]
fn missing_visible_controls_make_open_fail_without_disturbing_focus() {
    let mut dialogs = FocusOwner::default();
    let mut targets = declarations(true);
    let controls = controls();
    targets[1].enabled = false;
    dialogs.replace_targets(&targets).unwrap();
    assert!(matches!(
        Confirmation::open(&mut dialogs, controls, 19),
        Err(OpenError::CancelUnavailable)
    ));
    targets[1].enabled = true;
    targets[2].visible = false;
    dialogs.replace_targets(&targets).unwrap();
    assert!(matches!(
        Confirmation::open(&mut dialogs, controls, 19),
        Err(OpenError::ConfirmUnavailable)
    ));
    assert_eq!(dialogs.focused(), Some(widget(1)));
    assert_eq!(dialogs.active(), None);
}

#[test]
fn automatic_focus_recovery_after_cancel_is_disabled_does_not_allow_enter() {
    let controls = controls();
    let mut dialogs = FocusOwner::default();
    let mut targets = declarations(true);
    dialogs.replace_targets(&targets).unwrap();
    let mut confirmation = Confirmation::open(&mut dialogs, controls, 19).unwrap();
    assert_eq!(dialogs.focused(), Some(controls.cancel.id));
    targets[1].enabled = false;
    dialogs.replace_targets(&targets).unwrap();
    assert_eq!(dialogs.focused(), Some(controls.confirm.id));
    assert_eq!(
        confirmation.key(&mut dialogs, Key::Enter, Some(&19)),
        Effect::None
    );

    // An actual navigation request selects the only remaining eligible button.
    assert_eq!(
        confirmation.key(&mut dialogs, Key::Tab, Some(&19)),
        Effect::None
    );
    assert_eq!(
        confirmation.key(&mut dialogs, Key::Enter, Some(&19)),
        Effect::Confirmed(19)
    );
    assert_eq!(dialogs.focused(), Some(widget(1)));
}

#[test]
fn hidden_disabled_and_removed_controls_lose_explicit_focus_on_reappearance() {
    let controls = controls();
    let mut dialogs = FocusOwner::default();
    let targets = declarations(true);
    dialogs.replace_targets(&targets).unwrap();
    let mut confirmation = Confirmation::open(&mut dialogs, controls, 19).unwrap();

    let hidden = Target {
        visible: false,
        ..targets[2]
    };
    let disabled = Target {
        enabled: false,
        ..targets[2]
    };
    for change in [Some(hidden), Some(disabled), None] {
        dialogs.focus(controls.confirm.id).unwrap();
        let mut refreshed = [targets[0], targets[3], targets[2]];
        let count = if let Some(change) = change {
            refreshed[2] = change;
            3
        } else {
            2
        };
        dialogs.replace_targets(&refreshed[..count]).unwrap();
        assert_eq!(dialogs.focused(), None);
        dialogs
            .replace_targets(&[targets[0], targets[2], targets[3]])
            .unwrap();
        assert_eq!(dialogs.focused(), Some(controls.confirm.id));
        assert_eq!(
            confirmation.key(&mut dialogs, Key::Enter, Some(&19)),
            Effect::None
        );
    }
    assert_eq!(
        confirmation.activate(&mut dialogs, controls.modal, controls.confirm.id, Some(&19)),
        Effect::Confirmed(19)
    );
    assert_eq!(dialogs.focused(), Some(widget(1)));
}

#[test]
fn recreating_confirm_with_new_identity_never_revives_stale_binding() {
    let controls = controls();
    let mut dialogs = FocusOwner::default();
    let targets = declarations(true);
    dialogs.replace_targets(&targets).unwrap();
    let mut confirmation = Confirmation::open(&mut dialogs, controls, 19).unwrap();
    dialogs.focus(controls.confirm.id).unwrap();

    let replacement = Target {
        id: widget(5),
        ..targets[2]
    };
    dialogs.replace_targets(&[targets[0], replacement]).unwrap();
    assert_eq!(dialogs.focused(), Some(replacement.id));
    assert_eq!(
        confirmation.key(&mut dialogs, Key::Enter, Some(&19)),
        Effect::None
    );
    for id in [controls.confirm.id, replacement.id] {
        assert_eq!(
            confirmation.activate(&mut dialogs, controls.modal, id, Some(&19)),
            Effect::None
        );
    }
    assert_eq!(
        confirmation.key(&mut dialogs, Key::Escape, Some(&19)),
        Effect::Cancelled
    );
    assert_eq!(dialogs.focused(), Some(widget(1)));
}
