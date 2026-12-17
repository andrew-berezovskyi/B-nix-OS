use super::*;
use core::num::NonZeroU64;

use crate::{Direction, ModalId, Target};

fn id(value: u64) -> WidgetId {
    WidgetId(NonZeroU64::new(value).unwrap())
}

fn target(value: u64, modal: Option<ModalId>, visible: bool, enabled: bool) -> Target {
    Target {
        id: id(value),
        modal,
        visible,
        enabled,
    }
}

fn descriptor(value: u64, label: &'static str, role: Role) -> Descriptor<'static> {
    Descriptor {
        id: id(value),
        name: Name::new(label).unwrap(),
        role,
    }
}

#[test]
fn names_are_bounded_labels_and_descriptors_cannot_bind_the_same_identity_twice() {
    for invalid in ["", " \u{2003} ", "label\nnext", "leading\0label"] {
        assert_eq!(Name::new(invalid), Err(NameError));
    }
    let maximum = [b'a'; MAX_NAME_BYTES];
    let label = core::str::from_utf8(&maximum).unwrap();
    assert_eq!(Name::new(label).unwrap().as_str(), label);
    let oversized = [b'a'; MAX_NAME_BYTES + 1];
    assert_eq!(
        Name::new(core::str::from_utf8(&oversized).unwrap()),
        Err(NameError)
    );
    assert_eq!(
        Name::new("\u{424}\u{430}\u{439}\u{43b}\u{438}")
            .unwrap()
            .as_str(),
        "\u{424}\u{430}\u{439}\u{43b}\u{438}"
    );

    let focus = Focus::<2, 0>::default();
    let first = descriptor(1, "Apply", Role::Button);
    let same_id = descriptor(1, "Other", Role::TextField);
    assert!(matches!(
        Projection::new(&focus, &[first, same_id]),
        Err(Error::DuplicateWidget)
    ));
    let second = descriptor(2, "Clear", Role::Button);
    let third = descriptor(3, "Restore", Role::Button);
    assert!(matches!(
        Projection::new(&focus, &[first, second, third]),
        Err(Error::Capacity)
    ));
}

#[test]
fn projection_uses_focus_order_and_reports_only_visible_active_scope() {
    let dialog = ModalId(NonZeroU64::new(1).unwrap());
    let mut focus = Focus::<6, 1>::default();
    focus
        .replace_targets(&[
            target(1, None, true, true),
            target(2, None, false, true),
            target(3, None, true, false),
            target(4, Some(dialog), true, true),
            target(5, Some(dialog), false, true),
            target(6, Some(dialog), true, false),
        ])
        .unwrap();
    let descriptors = [
        descriptor(6, "Disabled", Role::Button),
        descriptor(5, "Hidden", Role::Button),
        descriptor(4, "Confirm", Role::Button),
        descriptor(3, "Paused", Role::Toggle { checked: true }),
        descriptor(2, "Hidden sibling", Role::Button),
        descriptor(1, "Search", Role::TextField),
    ];
    let view = Projection::new(&focus, &descriptors).unwrap();
    assert!(
        view.controls()
            .map(|control| control.descriptor.id)
            .eq([id(1), id(3)])
    );
    assert!(
        view.controls()
            .map(|control| (control.enabled, control.focused))
            .eq([(true, true), (false, false),])
    );
    assert!(view.allows(id(1), Action::Focus));
    assert!(!view.allows(id(1), Action::Activate));
    for id in [id(2), id(3), id(4), id(5), id(6)] {
        assert!(!view.allows(id, Action::Focus));
        assert!(!view.allows(id, Action::Activate));
    }

    focus.open_modal(dialog).unwrap();
    let view = Projection::new(&focus, &descriptors).unwrap();
    assert!(
        view.controls()
            .map(|control| control.descriptor.id)
            .eq([id(4), id(6)])
    );
    assert!(!view.allows(id(1), Action::Focus));
    assert!(view.allows(id(4), Action::Activate));
    assert!(!view.allows(id(6), Action::Activate));
    assert_eq!(focus.current(), Some(id(4)));

    focus.close_modal(dialog).unwrap();
    let view = Projection::new(&focus, &descriptors).unwrap();
    assert!(view.controls().next().unwrap().focused);
    assert!(!view.allows(id(4), Action::Activate));
}

#[test]
fn action_capabilities_are_scoped_to_the_current_widget_and_do_not_move_focus() {
    let mut focus = Focus::<3, 0>::default();
    focus
        .replace_targets(&[
            target(1, None, true, true),
            target(2, None, true, true),
            target(3, None, true, true),
        ])
        .unwrap();
    let descriptors = [
        descriptor(1, "Recently opened", Role::Tab { selected: true }),
        descriptor(
            2,
            "Size",
            Role::Slider {
                can_decrease: false,
                can_increase: true,
            },
        ),
        descriptor(3, "Save", Role::Button),
    ];
    let view = Projection::new(&focus, &descriptors).unwrap();
    assert!(view.allows(id(1), Action::Activate));
    assert!(!view.allows(id(2), Action::Activate));
    assert!(view.allows(id(2), Action::Focus));
    assert!(view.allows(id(2), Action::Increase));
    assert!(!view.allows(id(2), Action::Decrease));
    assert!(!view.allows(id(3), Action::Increase));
    assert_eq!(focus.current(), Some(id(1)));

    assert_eq!(focus.step(Direction::Forward), Some(id(2)));
    let view = Projection::new(&focus, &descriptors).unwrap();
    assert!(
        view.controls()
            .find(|item| item.descriptor.id == id(2))
            .unwrap()
            .focused
    );

    focus
        .replace_targets(&[target(4, None, true, true)])
        .unwrap();
    let view = Projection::new(&focus, &descriptors).unwrap();
    assert_eq!(view.controls().count(), 0);
    assert!(!view.allows(id(3), Action::Activate));
    assert!(!view.allows(id(4), Action::Focus));
}
