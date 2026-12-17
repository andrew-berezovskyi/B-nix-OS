use super::*;
use core::num::NonZeroU64;

fn id(value: u64) -> WidgetId {
    WidgetId(NonZeroU64::new(value).unwrap())
}

fn modal(value: u64) -> ModalId {
    ModalId(NonZeroU64::new(value).unwrap())
}

fn target(value: u64, scope: Option<ModalId>, visible: bool, enabled: bool) -> Target {
    Target {
        id: id(value),
        modal: scope,
        visible,
        enabled,
    }
}

fn dialog(id: ModalId) -> Dialog {
    Dialog {
        id,
        initial: None,
        default: None,
        allow_cancel: false,
    }
}

#[test]
fn opens_with_eligible_focus_and_traps_both_directions() {
    let mut dialogs = Dialogs::<5, 2>::default();
    let scope = modal(1);
    dialogs
        .replace_targets(&[
            target(1, None, true, true),
            target(2, Some(scope), false, true),
            target(3, Some(scope), true, true),
            target(4, Some(scope), true, false),
            target(5, Some(scope), true, true),
        ])
        .unwrap();
    assert_eq!(dialogs.handle(Key::Tab), Effect::None);
    dialogs
        .open(Dialog {
            initial: Some(id(5)),
            ..dialog(scope)
        })
        .unwrap();
    assert_eq!(dialogs.focused(), Some(id(5)));
    assert_eq!(dialogs.handle(Key::Tab), Effect::FocusChanged(id(3)));
    assert_eq!(dialogs.handle(Key::BackTab), Effect::FocusChanged(id(5)));
    assert_eq!(dialogs.focus(id(1)), Err(FocusError::IneligibleTarget));
    dialogs.close(scope).unwrap();
    assert_eq!(dialogs.focused(), Some(id(1)));
    dialogs
        .open(Dialog {
            initial: Some(id(2)),
            ..dialog(scope)
        })
        .unwrap();
    assert_eq!(dialogs.focused(), Some(id(3)));
}

#[test]
fn default_activation_never_bypasses_disabled_or_wrong_scope_controls() {
    let mut dialogs = Dialogs::<4, 1>::default();
    let scope = modal(2);
    let outside = target(1, None, true, true);
    let first = target(2, Some(scope), true, true);
    let default = target(3, Some(scope), true, true);
    dialogs.replace_targets(&[outside, first, default]).unwrap();
    dialogs
        .open(Dialog {
            default: Some(id(3)),
            ..dialog(scope)
        })
        .unwrap();
    assert_eq!(dialogs.focused(), Some(id(2)));
    assert_eq!(
        dialogs.handle(Key::Enter),
        Effect::Activate {
            dialog: scope,
            control: id(3)
        }
    );
    dialogs
        .replace_targets(&[
            outside,
            first,
            Target {
                enabled: false,
                ..default
            },
        ])
        .unwrap();
    assert_eq!(dialogs.handle(Key::Enter), Effect::None);
    dialogs.close(scope).unwrap();

    dialogs
        .open(Dialog {
            default: Some(id(1)),
            ..dialog(scope)
        })
        .unwrap();
    assert_eq!(dialogs.handle(Key::Enter), Effect::None);
    dialogs.close(scope).unwrap();
    dialogs.open(dialog(scope)).unwrap();
    assert_eq!(
        dialogs.handle(Key::Enter),
        Effect::Activate {
            dialog: scope,
            control: id(2)
        }
    );
}

#[test]
fn escape_is_guarded_and_owner_close_restores_nested_focus_or_falls_back() {
    let mut dialogs = Dialogs::<6, 2>::default();
    let outer = modal(1);
    let inner = modal(2);
    let root = target(1, None, true, true);
    let replacement = target(2, None, true, true);
    let outer_first = target(3, Some(outer), true, true);
    let outer_last = target(4, Some(outer), true, true);
    let inner_control = target(5, Some(inner), true, true);
    dialogs
        .replace_targets(&[root, replacement, outer_first, outer_last, inner_control])
        .unwrap();
    dialogs.open(dialog(outer)).unwrap();
    dialogs.focus(id(4)).unwrap();
    assert_eq!(dialogs.handle(Key::Escape), Effect::None);
    dialogs
        .open(Dialog {
            allow_cancel: true,
            ..dialog(inner)
        })
        .unwrap();
    assert_eq!(dialogs.handle(Key::Escape), Effect::CancelRequested(inner));
    assert_eq!(dialogs.active(), Some(inner));
    assert_eq!(dialogs.close(outer), Err(FocusError::UnexpectedModal));
    dialogs.close(inner).unwrap();
    assert_eq!(dialogs.focused(), Some(id(4)));
    dialogs
        .replace_targets(&[replacement, outer_first, outer_last])
        .unwrap();
    dialogs.close(outer).unwrap();
    assert_eq!(dialogs.focused(), Some(id(2)));
}

#[test]
fn rejects_empty_open_and_traps_a_scope_that_loses_its_controls() {
    let mut dialogs = Dialogs::<3, 1>::default();
    let scope = modal(3);
    let outside = target(1, None, true, true);
    let control = target(2, Some(scope), true, false);
    dialogs.replace_targets(&[outside, control]).unwrap();
    assert_eq!(
        dialogs.open(dialog(scope)),
        Err(OpenError::NoEligibleControl)
    );
    assert_eq!(dialogs.focused(), Some(id(1)));
    dialogs
        .replace_targets(&[
            outside,
            Target {
                enabled: true,
                ..control
            },
        ])
        .unwrap();
    dialogs
        .open(Dialog {
            allow_cancel: true,
            ..dialog(scope)
        })
        .unwrap();
    dialogs.replace_targets(&[outside]).unwrap();
    assert_eq!(dialogs.handle(Key::BackTab), Effect::None);
    assert_eq!(dialogs.handle(Key::Enter), Effect::None);
    assert_eq!(dialogs.handle(Key::Escape), Effect::CancelRequested(scope));
    assert_eq!(dialogs.focused(), None);
    dialogs.close(scope).unwrap();
    assert_eq!(dialogs.focused(), Some(id(1)));
}
