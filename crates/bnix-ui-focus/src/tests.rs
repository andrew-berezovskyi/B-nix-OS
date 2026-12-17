use super::*;

fn widget(id: u64) -> WidgetId {
    WidgetId(NonZeroU64::new(id).unwrap())
}

fn modal(id: u64) -> ModalId {
    ModalId(NonZeroU64::new(id).unwrap())
}

fn target(id: u64, scope: Option<ModalId>) -> Target {
    Target {
        id: widget(id),
        modal: scope,
        visible: true,
        enabled: true,
    }
}

#[test]
fn wraps_and_skips_hidden_disabled_or_inactive_targets() {
    let mut focus = Focus::<5, 1>::default();
    focus
        .replace_targets(&[
            target(1, None),
            Target {
                visible: false,
                ..target(2, None)
            },
            Target {
                enabled: false,
                ..target(3, None)
            },
            target(4, Some(modal(1))),
            target(5, None),
        ])
        .unwrap();
    assert_eq!(focus.current(), Some(widget(1)));
    assert_eq!(focus.step(Direction::Forward), Some(widget(5)));
    assert_eq!(focus.step(Direction::Forward), Some(widget(1)));
    assert_eq!(focus.step(Direction::Backward), Some(widget(5)));
    assert_eq!(focus.focus(widget(2)), Err(Error::IneligibleTarget));
    assert_eq!(focus.current(), Some(widget(5)));
}

#[test]
fn focus_edges_remain_inside_modal_scope_and_skip_hidden_targets() {
    let mut focus = Focus::<6, 2>::default();
    let active = modal(1);
    let empty = modal(2);
    focus
        .replace_targets(&[
            target(1, None),
            Target {
                visible: false,
                ..target(2, Some(active))
            },
            target(3, Some(active)),
            target(4, Some(active)),
            Target {
                enabled: false,
                ..target(5, Some(active))
            },
            target(6, None),
        ])
        .unwrap();
    assert_eq!(focus.focus_edge(Edge::Last), Some(widget(6)));
    focus.open_modal(active).unwrap();
    assert_eq!(focus.focus_edge(Edge::Last), Some(widget(4)));
    assert_eq!(focus.focus_edge(Edge::First), Some(widget(3)));
    focus.open_modal(empty).unwrap();
    assert_eq!(focus.focus_edge(Edge::First), None);
    assert_eq!(focus.focus_edge(Edge::Last), None);
    focus.close_modal(empty).unwrap();
    assert_eq!(focus.current(), Some(widget(3)));
    focus.close_modal(active).unwrap();
    assert_eq!(focus.current(), Some(widget(6)));
}

#[test]
fn nested_modals_restore_focus_and_an_empty_modal_captures_traversal() {
    let mut focus = Focus::<4, 3>::default();
    let first = modal(1);
    let second = modal(2);
    let empty = modal(3);
    focus
        .replace_targets(&[
            target(1, None),
            target(2, Some(first)),
            target(3, Some(first)),
            target(4, Some(second)),
        ])
        .unwrap();
    focus.open_modal(first).unwrap();
    assert_eq!(focus.current(), Some(widget(2)));
    assert_eq!(focus.step(Direction::Backward), Some(widget(3)));
    focus.open_modal(second).unwrap();
    focus.open_modal(empty).unwrap();
    assert_eq!(focus.step(Direction::Forward), None);
    assert_eq!(focus.focus(widget(1)), Err(Error::IneligibleTarget));
    assert_eq!(focus.close_modal(first), Err(Error::UnexpectedModal));
    focus.close_modal(empty).unwrap();
    assert_eq!(focus.current(), Some(widget(4)));
    focus.close_modal(second).unwrap();
    assert_eq!(focus.current(), Some(widget(3)));
    focus.close_modal(first).unwrap();
    assert_eq!(focus.current(), Some(widget(1)));
}

#[test]
fn stable_identity_survives_reorder_and_removed_restoration_falls_back() {
    let mut focus = Focus::<4, 1>::default();
    let id = modal(1);
    let targets = [target(1, None), target(2, None), target(3, Some(id))];
    focus.replace_targets(&targets).unwrap();
    focus.focus(widget(2)).unwrap();
    focus
        .replace_targets(&[targets[1], targets[0], targets[2]])
        .unwrap();
    assert_eq!(focus.current(), Some(widget(2)));
    assert_eq!(focus.step(Direction::Forward), Some(widget(1)));
    focus.focus(widget(2)).unwrap();
    focus.open_modal(id).unwrap();
    focus
        .replace_targets(&[targets[0], targets[2], target(4, None)])
        .unwrap();
    focus.close_modal(id).unwrap();
    assert_eq!(focus.current(), Some(widget(1)));
    assert_eq!(focus.focus(widget(2)), Err(Error::IneligibleTarget));
}

#[test]
fn invalid_updates_are_atomic_and_zero_capacity_is_safe() {
    let mut focus = Focus::<1, 2>::default();
    let id = modal(1);
    let second = modal(2);
    focus.replace_targets(&[target(1, None)]).unwrap();
    assert_eq!(
        focus.replace_targets(&[target(2, None), target(3, None)]),
        Err(Error::TargetCapacity)
    );
    assert_eq!(focus.current(), Some(widget(1)));
    focus.open_modal(id).unwrap();
    assert_eq!(focus.open_modal(id), Err(Error::DuplicateModal));
    focus.open_modal(second).unwrap();
    assert_eq!(focus.open_modal(modal(3)), Err(Error::ModalCapacity));
    assert_eq!(focus.current(), None);
    focus.close_modal(second).unwrap();
    focus.close_modal(id).unwrap();
    assert_eq!(focus.current(), Some(widget(1)));

    let mut focus = Focus::<2, 0>::default();
    let first = target(1, None);
    focus.replace_targets(&[first]).unwrap();
    assert_eq!(
        focus.replace_targets(&[first, first]),
        Err(Error::DuplicateTarget)
    );
    assert_eq!(focus.open_modal(id), Err(Error::ModalCapacity));
    assert_eq!(focus.current(), Some(widget(1)));

    let mut empty = Focus::<0, 0>::default();
    empty.replace_targets(&[]).unwrap();
    assert_eq!(empty.step(Direction::Backward), None);
    assert_eq!(empty.close_modal(id), Err(Error::UnexpectedModal));
}
