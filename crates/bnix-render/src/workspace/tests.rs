use super::*;
use crate::{Layout, PixelFormat, Rect};

fn stack() -> WindowStack {
    WindowStack::new(Layout::new(80, 60, 320, PixelFormat::Rgba8888).unwrap())
}

fn bounds(x: i32) -> Rect {
    Rect {
        x,
        y: 3,
        width: 12,
        height: 8,
    }
}

#[test]
fn selection_cycles_and_removal_uses_an_adjacent_survivor() {
    let mut set = Workspaces::new();
    let first = set.active();
    let second = set.create().unwrap();
    let third = set.create().unwrap();
    assert!(set.ids().eq([first, second, third]));
    assert_eq!(set.adjacent(Direction::Previous), third);
    assert_eq!(set.adjacent(Direction::Next), second);
    assert_eq!(set.active(), first);
    assert_eq!(set.cycle(Direction::Previous), third);
    assert_eq!(set.cycle(Direction::Next), first);
    assert_eq!(set.cycle(Direction::Next), second);
    set.remove(second).unwrap();
    assert_eq!(set.active(), third);
    set.remove(third).unwrap();
    assert_eq!(set.active(), first);
    assert_eq!(set.remove(first), Err(Error::LastWorkspace));
    assert_eq!(set.select(second), Err(Error::UnknownWorkspace));
}

#[test]
fn overview_preserves_real_painter_order_and_window_ownership_after_a_move() {
    let mut set = Workspaces::new();
    let first = set.active();
    let second = set.create().unwrap();
    let mut windows = stack();
    let owner_a = windows.connect_client().unwrap();
    let owner_b = windows.connect_client().unwrap();
    let a = windows.insert_owned(owner_a, bounds(1)).unwrap();
    let b = windows.insert_owned(owner_b, bounds(2)).unwrap();
    let c = windows.insert_owned(owner_a, bounds(3)).unwrap();

    for (window, workspace) in [(a, first), (b, second), (c, first)] {
        set.track(&windows, window, workspace).unwrap();
    }
    assert_eq!(set.track(&windows, a, second), Err(Error::TrackedWindow));
    assert!(
        set.overview(&windows, first)
            .unwrap()
            .map(|window| window.id)
            .eq([a, c])
    );
    windows.focus(a).unwrap();
    assert!(
        set.overview(&windows, first)
            .unwrap()
            .map(|window| window.id)
            .eq([c, a])
    );
    assert_eq!(set.remove(first), Err(Error::OccupiedWorkspace));
    set.move_window(&windows, a, second).unwrap();
    assert!(
        set.overview(&windows, second)
            .unwrap()
            .map(|window| window.id)
            .eq([b, a])
    );
    assert_eq!(windows.authorize(owner_a, a), Ok(()));
    assert!(windows.authorize(owner_b, a).is_err());
}

#[test]
fn remembered_focus_is_local_and_falls_back_after_hide_move_or_close() {
    let mut set = Workspaces::new();
    let first = set.active();
    let second = set.create().unwrap();
    let mut windows = stack();
    let lower = windows.insert(bounds(1)).unwrap();
    let front = windows.insert(bounds(2)).unwrap();
    let other = windows.insert(bounds(3)).unwrap();
    for (window, workspace) in [(lower, first), (front, first), (other, second)] {
        set.track(&windows, window, workspace).unwrap();
    }
    assert_eq!(
        set.remember_focus(&windows, other),
        Err(Error::UnavailableFocus)
    );
    set.remember_focus(&windows, lower).unwrap();
    assert_eq!(set.preferred_focus(&windows, first), Ok(Some(lower)));
    set.select(second).unwrap();
    set.remember_focus(&windows, other).unwrap();
    set.select(first).unwrap();
    assert_eq!(set.preferred_focus(&windows, first), Ok(Some(lower)));
    windows.set_visible(lower, false).unwrap();
    assert_eq!(set.preferred_focus(&windows, first), Ok(Some(front)));
    set.move_window(&windows, lower, second).unwrap();
    windows.close(front).unwrap();
    assert_eq!(set.preferred_focus(&windows, first), Ok(None));
    assert_eq!(set.preferred_focus(&windows, second), Ok(Some(other)));
}

#[test]
fn workspace_generations_and_closed_membership_cannot_be_reused() {
    let mut set = Workspaces::new();
    let first = set.active();
    let old = set.create().unwrap();
    for _ in 2..MAX_WORKSPACES {
        set.create().unwrap();
    }
    assert_eq!(set.create(), Err(Error::Capacity));
    set.remove(old).unwrap();
    let new = set.create().unwrap();
    assert_ne!(old, new);
    let mut windows = stack();
    let client = windows.connect_client().unwrap();
    let original = windows.insert_owned(client, bounds(1)).unwrap();
    set.track(&windows, original, new).unwrap();
    windows.disconnect_client(client).unwrap();
    assert_eq!(
        set.track(&windows, original, first),
        Err(Error::UnknownWindow)
    );
    assert_eq!(
        set.move_window(&windows, original, first),
        Err(Error::UnknownWindow)
    );
    assert!(set.overview(&windows, new).unwrap().next().is_none());
    set.prune_closed(&windows);
    set.remove(new).unwrap();
    set.next_id = u64::MAX;
    assert_eq!(set.create(), Err(Error::IdentityExhausted));
    assert_eq!(set.active(), first);
}

#[test]
fn keyboard_navigation_wraps_in_both_directions_while_focus_raises_each_target() {
    let mut workspaces = Workspaces::new();
    let mut stack = stack();
    let active = workspaces.active();
    let ids: [WindowId; 4] = core::array::from_fn(|index| {
        let id = stack.insert(bounds(index as i32 + 1)).unwrap();
        workspaces.track(&stack, id, active).unwrap();
        id
    });

    stack.focus(ids[1]).unwrap();
    for next in [ids[2], ids[3], ids[0], ids[1], ids[2]] {
        assert_eq!(workspaces.next_window(&stack, Direction::Next), Some(next));
        stack.focus(next).unwrap();
        assert_eq!(stack.windows().last().unwrap().id, next);
    }
    for previous in [ids[1], ids[0], ids[3], ids[2], ids[1]] {
        assert_eq!(
            workspaces.next_window(&stack, Direction::Previous),
            Some(previous)
        );
        stack.focus(previous).unwrap();
    }
}

#[test]
fn keyboard_navigation_skips_hidden_closed_untracked_and_other_workspaces() {
    let mut workspaces = Workspaces::new();
    let active = workspaces.active();
    let other = workspaces.create().unwrap();
    let mut stack = stack();
    assert_eq!(workspaces.next_window(&stack, Direction::Next), None);

    let [first, hidden, removed, last, moved]: [WindowId; 5] = core::array::from_fn(|index| {
        let id = stack.insert(bounds(index as i32 + 1)).unwrap();
        workspaces.track(&stack, id, active).unwrap();
        id
    });
    let untracked = stack.insert(bounds(7)).unwrap();
    stack.focus(untracked).unwrap();
    stack.set_visible(hidden, false).unwrap();
    stack.close(removed).unwrap();
    workspaces.move_window(&stack, moved, other).unwrap();
    assert_eq!(workspaces.next_window(&stack, Direction::Next), Some(first));
    assert_eq!(
        workspaces.next_window(&stack, Direction::Previous),
        Some(last)
    );
    stack.focus(last).unwrap();
    assert_eq!(workspaces.next_window(&stack, Direction::Next), Some(first));
    stack.focus(first).unwrap();
    assert_eq!(
        workspaces.next_window(&stack, Direction::Previous),
        Some(last)
    );

    workspaces.prune_closed(&stack);
    let replacement = stack.insert(bounds(9)).unwrap();
    assert_ne!(replacement, removed);
    workspaces.track(&stack, replacement, active).unwrap();
    stack.focus(first).unwrap();
    assert_eq!(
        workspaces.next_window(&stack, Direction::Next),
        Some(replacement)
    );
    stack.focus(replacement).unwrap();
    assert_eq!(workspaces.next_window(&stack, Direction::Next), Some(last));

    workspaces.select(other).unwrap();
    assert_eq!(workspaces.next_window(&stack, Direction::Next), Some(moved));
    stack.focus(moved).unwrap();
    assert_eq!(
        workspaces.next_window(&stack, Direction::Previous),
        Some(moved)
    );
    stack.set_visible(moved, false).unwrap();
    assert_eq!(workspaces.next_window(&stack, Direction::Next), None);
}

#[test]
fn modal_chains_take_one_workspace_cycle_slot_and_yield_the_current_leaf() {
    let mut workspaces = Workspaces::new();
    let active = workspaces.active();
    let other_workspace = workspaces.create().unwrap();
    let mut stack = stack();
    let client = stack.connect_client().unwrap();
    let first = stack.insert_owned(client, bounds(1)).unwrap();
    let second = stack.insert(bounds(12)).unwrap();
    let third = stack.insert(bounds(25)).unwrap();
    let outside = stack.insert(bounds(39)).unwrap();
    for (id, workspace) in [
        (first, active),
        (second, active),
        (third, active),
        (outside, other_workspace),
    ] {
        workspaces.track(&stack, id, workspace).unwrap();
    }
    stack.focus(first).unwrap();
    let dialog = stack.insert_modal(client, first, bounds(2)).unwrap();
    let confirmation = stack.insert_modal(client, dialog, bounds(3)).unwrap();
    assert_eq!(stack.focused(), Some(confirmation));
    assert_eq!(stack.focused_root(), Some(first));
    assert_eq!(stack.focus_root(dialog), Ok(first));
    assert_eq!(
        workspaces.track(&stack, confirmation, other_workspace),
        Err(Error::ModalWindow)
    );
    assert_eq!(
        workspaces.move_window(&stack, dialog, other_workspace),
        Err(Error::ModalWindow)
    );
    assert_eq!(
        workspaces.preferred_focus(&stack, active),
        Ok(Some(confirmation))
    );

    for expected in [second, third, confirmation, second, third] {
        assert_eq!(
            workspaces.next_window(&stack, Direction::Next),
            Some(expected)
        );
        stack.focus(expected).unwrap();
    }
    for expected in [second, confirmation, third] {
        assert_eq!(
            workspaces.next_window(&stack, Direction::Previous),
            Some(expected)
        );
        stack.focus(expected).unwrap();
    }
    workspaces.select(other_workspace).unwrap();
    assert_eq!(
        workspaces.next_window(&stack, Direction::Previous),
        Some(outside)
    );
}

#[test]
fn modal_workspace_membership_and_remembered_focus_follow_the_root_lifetime() {
    let mut workspaces = Workspaces::new();
    let current = workspaces.active();
    let target = workspaces.create().unwrap();
    let mut stack = stack();
    let client = stack.connect_client().unwrap();
    let root = stack.insert_owned(client, bounds(1)).unwrap();
    let other = stack.insert(bounds(35)).unwrap();
    workspaces.track(&stack, root, current).unwrap();
    workspaces.track(&stack, other, target).unwrap();
    let dialog = stack.insert_modal(client, root, bounds(2)).unwrap();
    workspaces.remember_focus(&stack, dialog).unwrap();

    workspaces.move_window(&stack, root, target).unwrap();
    assert!(
        workspaces
            .overview(&stack, current)
            .unwrap()
            .next()
            .is_none()
    );
    assert!(
        workspaces
            .overview(&stack, target)
            .unwrap()
            .map(|window| window.id)
            .eq([root, other, dialog])
    );
    assert_eq!(
        workspaces.remember_focus(&stack, dialog),
        Err(Error::UnavailableFocus)
    );
    workspaces.select(target).unwrap();
    workspaces.remember_focus(&stack, dialog).unwrap();

    stack.close(dialog).unwrap();
    stack.focus(other).unwrap();
    assert_eq!(workspaces.preferred_focus(&stack, target), Ok(Some(root)));
    let replacement = stack.insert_modal(client, root, bounds(3)).unwrap();
    assert_ne!(replacement, dialog);
    assert_eq!(
        workspaces.preferred_focus(&stack, target),
        Ok(Some(replacement))
    );
    stack.disconnect_client(client).unwrap();
    assert_eq!(stack.focused_root(), Some(other));
    assert_eq!(workspaces.preferred_focus(&stack, target), Ok(Some(other)));
    assert!(
        workspaces
            .overview(&stack, target)
            .unwrap()
            .map(|window| window.id)
            .eq([other])
    );
}

#[test]
fn activation_switches_modal_families_and_restores_focus_without_unminimizing() {
    let mut workspaces = Workspaces::new();
    let source = workspaces.active();
    let destination = workspaces.create().unwrap();
    let mut stack = stack();
    let client_a = stack.connect_client().unwrap();
    let client_b = stack.connect_client().unwrap();
    let root_a = stack.insert_owned(client_a, bounds(1)).unwrap();
    let root_b = stack.insert_owned(client_b, bounds(20)).unwrap();
    let minimized = stack.insert_owned(client_b, bounds(42)).unwrap();
    let shell = stack.insert(bounds(62)).unwrap();
    for (root, workspace) in [
        (root_a, source),
        (root_b, destination),
        (minimized, destination),
    ] {
        workspaces.track(&stack, root, workspace).unwrap();
    }
    stack.focus(root_a).unwrap();
    let modal_a = stack.insert_modal(client_a, root_a, bounds(2)).unwrap();
    let modal_b = stack.insert_modal(client_b, root_b, bounds(21)).unwrap();
    let modal_minimized = stack.insert_modal(client_b, minimized, bounds(43)).unwrap();
    stack.capture_pointer(client_a, modal_a, (3, 4)).unwrap();

    assert_eq!(
        workspaces.activate_workspace(&mut stack, destination, &[minimized]),
        Ok(Some(modal_b))
    );
    assert_eq!(workspaces.active(), destination);
    assert_eq!(stack.focused_root(), Some(root_b));
    assert_eq!(stack.focused(), Some(modal_b));
    assert_eq!(
        stack.release_pointer(client_a, modal_a),
        Err(crate::window_stack::StackError::NoCapture)
    );
    for id in [root_a, modal_a, minimized, modal_minimized] {
        assert_eq!(stack.clipped_bounds(id), Ok(None));
    }
    assert!(stack.clipped_bounds(shell).unwrap().is_some());

    assert_eq!(
        workspaces.activate_workspace(&mut stack, source, &[]),
        Ok(Some(modal_a))
    );
    assert_eq!(stack.focused_root(), Some(root_a));
    assert_eq!(
        workspaces.activate_workspace(&mut stack, destination, &[minimized]),
        Ok(Some(modal_b))
    );
    assert_eq!(stack.clipped_bounds(modal_minimized), Ok(None));
    assert!(stack.clipped_bounds(modal_b).unwrap().is_some());
}

#[test]
fn activation_rejects_stale_or_invalid_members_before_changing_the_scene() {
    let mut workspaces = Workspaces::new();
    let source = workspaces.active();
    let destination = workspaces.create().unwrap();
    let unknown = workspaces.create().unwrap();
    workspaces.remove(unknown).unwrap();
    let mut stack = stack();
    let first = stack.insert(bounds(1)).unwrap();
    let next = stack.insert(bounds(2)).unwrap();
    let stale = stack.insert(bounds(3)).unwrap();
    workspaces.track(&stack, first, source).unwrap();
    workspaces.track(&stack, next, destination).unwrap();
    workspaces.track(&stack, stale, destination).unwrap();
    stack.close(stale).unwrap();
    stack.clear_damage();
    let before = [stack.windows()[0], stack.windows()[1]];

    assert_eq!(
        workspaces.activate_workspace(&mut stack, unknown, &[]),
        Err(Error::UnknownWorkspace)
    );
    assert_eq!(
        workspaces.activate_workspace(&mut stack, destination, &[first]),
        Err(Error::InvalidMinimizedRoots)
    );
    assert_eq!(
        workspaces.activate_workspace(&mut stack, destination, &[next, next]),
        Err(Error::InvalidMinimizedRoots)
    );
    assert_eq!(
        workspaces.activate_workspace(&mut stack, destination, &[]),
        Err(Error::UnknownWindow)
    );
    assert_eq!(workspaces.active(), source);
    assert_eq!(stack.focused(), Some(first));
    assert_eq!(stack.windows(), &before);
    assert!(stack.damage().is_empty());

    workspaces.prune_closed(&stack);
    assert_eq!(
        workspaces.activate_workspace(&mut stack, destination, &[next]),
        Ok(None)
    );
    assert!(stack.focused().is_none());
    assert_eq!(workspaces.active(), destination);
    assert_eq!(
        workspaces.activate_workspace(&mut stack, destination, &[]),
        Ok(Some(next))
    );
    assert_eq!(stack.focused(), Some(next));
}

#[test]
fn workspace_names_are_bounded_utf8_and_reset_to_a_caller_caption() {
    let mut set = Workspaces::new();
    let first = set.active();
    let second = set.create().unwrap();
    assert_eq!(set.custom_name(first), Ok(None));
    let name = "Caf\u{e9} \u{2605}";
    set.rename(first, Some(name)).unwrap();
    set.rename(second, Some(name)).unwrap();
    assert_eq!(set.custom_name(first), Ok(Some(name)));
    assert_eq!(set.custom_name(second), Ok(Some(name)));

    let edge = "\u{e9}".repeat(MAX_WORKSPACE_NAME_BYTES / 2);
    set.rename(first, Some(&edge)).unwrap();
    assert_eq!(set.custom_name(first), Ok(Some(edge.as_str())));
    let long = edge.clone() + "!";
    for bad in [
        "",
        " \u{2003}",
        "embedded\nline",
        "control\u{7f}",
        "line\u{2028}break",
        &long,
    ] {
        assert_eq!(set.rename(first, Some(bad)), Err(Error::InvalidName));
        assert_eq!(set.custom_name(first), Ok(Some(edge.as_str())));
    }
    set.rename(first, None).unwrap();
    assert_eq!(set.custom_name(first), Ok(None));
    assert_eq!(set.custom_name(second), Ok(Some(name)));

    set.remove(second).unwrap();
    let new = set.create().unwrap();
    assert_eq!(set.custom_name(new), Ok(None));
    assert_eq!(set.custom_name(second), Err(Error::UnknownWorkspace));
    assert_eq!(set.rename(second, Some(name)), Err(Error::UnknownWorkspace));
}

#[test]
fn reordering_preserves_membership_selection_and_remembered_modal_focus() {
    let mut set = Workspaces::new();
    let first = set.active();
    let second = set.create().unwrap();
    let third = set.create().unwrap();
    let mut stack = stack();
    let client = stack.connect_client().unwrap();
    let root = stack.insert_owned(client, bounds(1)).unwrap();
    let dialog = stack.insert_modal(client, root, bounds(2)).unwrap();
    let alternate = stack.insert(bounds(22)).unwrap();
    let other = stack.insert(bounds(42)).unwrap();
    for (window, workspace) in [(root, second), (alternate, second), (other, first)] {
        set.track(&stack, window, workspace).unwrap();
    }
    set.select(second).unwrap();
    set.remember_focus(&stack, dialog).unwrap();
    stack.focus(alternate).unwrap();
    set.rename(second, Some("Files")).unwrap();

    set.reorder(&[third, first, second]).unwrap();
    assert!(set.ids().eq([third, first, second]));
    assert_eq!(set.active(), second);
    assert_eq!(set.custom_name(second), Ok(Some("Files")));
    assert_eq!(stack.focused(), Some(alternate));
    assert_eq!(set.preferred_focus(&stack, second), Ok(Some(dialog)));
    assert!(
        set.overview(&stack, second)
            .unwrap()
            .map(|window| window.id)
            .eq([root, dialog, alternate])
    );
    assert!(
        set.overview(&stack, first)
            .unwrap()
            .map(|window| window.id)
            .eq([other])
    );
    assert_eq!(set.cycle(Direction::Next), third);
    assert_eq!(set.cycle(Direction::Previous), second);
}

#[test]
fn full_workspace_reorder_validates_every_id_before_mutating() {
    let mut set = Workspaces::new();
    let retired = set.create().unwrap();
    set.remove(retired).unwrap();
    while set.count < MAX_WORKSPACES {
        set.create().unwrap();
    }
    assert_eq!(set.create(), Err(Error::Capacity));
    let mut order = [set.active(); MAX_WORKSPACES];
    for (out, id) in order.iter_mut().zip(set.ids()) {
        *out = id;
    }
    let active = order[2];
    set.select(active).unwrap();
    set.rename(active, Some("Current")).unwrap();
    let mut reverse = order;
    reverse.reverse();
    let mut duplicate = reverse;
    duplicate[MAX_WORKSPACES - 1] = reverse[0];
    let mut stale = reverse;
    stale[MAX_WORKSPACES - 1] = retired;

    for (invalid, expected) in [
        (&reverse[..MAX_WORKSPACES - 1], Error::InvalidOrder),
        (&duplicate[..], Error::DuplicateWorkspace),
        (&stale[..], Error::UnknownWorkspace),
    ] {
        assert_eq!(set.reorder(invalid), Err(expected));
        assert!(set.ids().eq(order));
        assert_eq!(set.active(), active);
        assert_eq!(set.custom_name(active), Ok(Some("Current")));
    }
    set.reorder(&reverse).unwrap();
    assert!(set.ids().eq(reverse));
    assert_eq!(set.active(), active);
    set.reorder(&reverse).unwrap();
    assert_eq!(set.active(), active);
}

#[test]
fn workspace_definitions_are_canonical_and_restore_only_empty_layout() {
    let mut model = Workspaces::new();
    let first = model.active();
    let retired = model.create().unwrap();
    model.remove(retired).unwrap();
    let named = model.create().unwrap();
    model.rename(named, Some("Caf\u{e9}")).unwrap();
    model.reorder(&[named, first]).unwrap();
    let mut windows = stack();
    let root = windows.insert(bounds(1)).unwrap();
    model.track(&windows, root, named).unwrap();
    model.select(named).unwrap();
    model.remember_focus(&windows, root).unwrap();
    model.select(first).unwrap();

    let mut bytes = [0xA5; 24];
    let used = model.encode_definitions(&mut bytes).unwrap();
    assert_eq!(&bytes[..used], b"BNWS\x01\x02\x01\x00\x05Caf\xc3\xa9\x00");
    assert!(bytes[used..].iter().all(|&byte| byte == 0xA5));

    let mut restored = Workspaces::from_definitions(&bytes[..used]).unwrap();
    let new_named = restored.ids().next().unwrap();
    let new_default = restored.ids().nth(1).unwrap();
    assert_ne!(new_named, named);
    assert_eq!(restored.active(), new_default);
    assert_eq!(restored.custom_name(new_named), Ok(Some("Caf\u{e9}")));
    assert_eq!(restored.custom_name(new_default), Ok(None));
    assert_eq!(restored.overview(&windows, new_named).unwrap().count(), 0);
    assert_eq!(restored.preferred_focus(&windows, new_named), Ok(None));
    restored.track(&windows, root, new_named).unwrap();
    let mut encoded = [0; 24];
    assert_eq!(restored.encode_definitions(&mut encoded), Ok(used));
    assert_eq!(&encoded[..used], &bytes[..used]);
}

#[test]
fn full_workspace_definition_record_has_an_exact_bounded_size() {
    let mut model = Workspaces::new();
    let name = "\u{e9}".repeat(32);
    model.rename(model.active(), Some(&name)).unwrap();
    for _ in 1..MAX_WORKSPACES {
        let id = model.create().unwrap();
        model.rename(id, Some(&name)).unwrap();
        model.select(id).unwrap();
    }
    let mut short = [0xC3; MAX_WORKSPACE_DEFINITIONS_BYTES - 1];
    assert_eq!(
        model.encode_definitions(&mut short),
        Err(DefinitionsError::OutputTooSmall)
    );
    assert!(short.iter().all(|&byte| byte == 0xC3));
    let mut bytes = [0; MAX_WORKSPACE_DEFINITIONS_BYTES];
    assert_eq!(model.encode_definitions(&mut bytes), Ok(528));
    for end in 0..bytes.len() {
        assert_eq!(
            Workspaces::from_definitions(&bytes[..end]).err(),
            Some(DefinitionsError::Truncated)
        );
    }
    let loaded = Workspaces::from_definitions(&bytes).unwrap();
    assert_eq!(loaded.ids().count(), MAX_WORKSPACES);
    assert_eq!(loaded.ids().last(), Some(loaded.active()));
    assert!(
        loaded
            .ids()
            .all(|id| loaded.custom_name(id) == Ok(Some(name.as_str())))
    );
}

#[test]
fn workspace_definition_decode_rejects_ambiguous_or_invalid_records() {
    let fixtures: &[(&[u8], DefinitionsError)] = &[
        (b"XXWS\x01\x01\x00\x00\x00", DefinitionsError::Magic),
        (b"BNWS\x02\x01\x00\x00\x00", DefinitionsError::Version),
        (b"BNWS\x01\x01\x00\x01\x00", DefinitionsError::Reserved),
        (b"BNWS\x01\x00\x00\x00\x00", DefinitionsError::Count),
        (b"BNWS\x01\x09\x00\x00\x00", DefinitionsError::Count),
        (b"BNWS\x01\x01\x01\x00\x00", DefinitionsError::ActiveOrdinal),
        (b"BNWS\x01\x01\x00\x00\x41", DefinitionsError::Name),
        (b"BNWS\x01\x01\x00\x00\x02\xc3\xff", DefinitionsError::Name),
        (b"BNWS\x01\x01\x00\x00\x02  ", DefinitionsError::Name),
        (
            b"BNWS\x01\x02\x00\x00\x01a\x03\xe2\x80\xa8",
            DefinitionsError::Name,
        ),
        (
            b"BNWS\x01\x01\x00\x00\x00\x00",
            DefinitionsError::TrailingBytes,
        ),
    ];
    for &(record, error) in fixtures {
        assert_eq!(Workspaces::from_definitions(record).err(), Some(error));
    }
}

#[test]
fn focused_family_transfer_stays_on_source_and_preserves_other_focus() {
    use crate::window_stack::StackError;

    let mut set = Workspaces::new();
    let source = set.active();
    let destination = set.create().unwrap();
    let mut stack = stack();
    let client = stack.connect_client().unwrap();
    let root = stack.insert_owned(client, bounds(1)).unwrap();
    let dialog = stack.insert_modal(client, root, bounds(14)).unwrap();
    let fallback = stack.insert(bounds(30)).unwrap();
    let destination_focus = stack.insert(bounds(50)).unwrap();
    for (id, workspace) in [
        (root, source),
        (fallback, source),
        (destination_focus, destination),
    ] {
        set.track(&stack, id, workspace).unwrap();
    }
    set.activate_workspace(&mut stack, destination, &[])
        .unwrap();
    set.remember_focus(&stack, destination_focus).unwrap();
    set.activate_workspace(&mut stack, source, &[]).unwrap();
    stack.focus(root).unwrap();
    assert_eq!(stack.focused(), Some(dialog));
    set.remember_focus(&stack, dialog).unwrap();
    stack.capture_pointer(client, dialog, (15, 4)).unwrap();
    stack.clear_damage();

    set.move_focused_family(&mut stack, dialog, destination)
        .unwrap();
    assert_eq!(set.active(), source);
    assert_eq!(stack.focused(), Some(fallback));
    assert_eq!(set.preferred_focus(&stack, source), Ok(Some(fallback)));
    assert_eq!(stack.clipped_bounds(root), Ok(None));
    assert_eq!(stack.clipped_bounds(dialog), Ok(None));
    assert_eq!(stack.clipped_bounds(destination_focus), Ok(None));
    assert_eq!(
        stack.release_pointer(client, dialog),
        Err(StackError::NoCapture)
    );
    assert!(!stack.damage().is_empty());
    assert!(
        set.overview(&stack, source)
            .unwrap()
            .map(|window| window.id)
            .eq([fallback])
    );
    for id in [root, dialog, destination_focus] {
        assert!(
            set.overview(&stack, destination)
                .unwrap()
                .any(|window| window.id == id)
        );
    }

    assert_eq!(
        set.activate_workspace(&mut stack, destination, &[]),
        Ok(Some(destination_focus))
    );
    assert!(stack.clipped_bounds(root).unwrap().is_some());
    assert!(stack.clipped_bounds(dialog).unwrap().is_some());
    assert_eq!(stack.focus_target(root), Ok(dialog));
    assert_eq!(
        set.activate_workspace(&mut stack, source, &[]),
        Ok(Some(fallback))
    );
}

#[test]
fn focused_family_transfer_rejects_stale_hidden_untracked_and_inactive_identities() {
    let mut set = Workspaces::new();
    let source = set.active();
    let destination = set.create().unwrap();
    let retired = set.create().unwrap();
    set.remove(retired).unwrap();
    let mut stack = stack();
    let client = stack.connect_client().unwrap();
    let root = stack.insert_owned(client, bounds(1)).unwrap();
    let prior = stack.insert_modal(client, root, bounds(2)).unwrap();
    stack.close(prior).unwrap();
    let leaf = stack.insert_modal(client, root, bounds(3)).unwrap();
    let foreign = stack.insert(bounds(30)).unwrap();
    let untracked = stack.insert(bounds(42)).unwrap();
    set.track(&stack, root, source).unwrap();
    set.track(&stack, foreign, destination).unwrap();
    set.activate_workspace(&mut stack, source, &[]).unwrap();
    stack.focus(root).unwrap();
    stack.clear_damage();
    let before = stack.windows().to_vec();

    for id in [prior, root, foreign, untracked] {
        assert_eq!(
            set.move_focused_family(&mut stack, id, destination),
            Err(Error::UnavailableFocus)
        );
    }
    assert_eq!(
        set.move_focused_family(&mut stack, leaf, retired),
        Err(Error::UnknownWorkspace)
    );
    assert_eq!(stack.windows(), &before);
    assert_eq!(stack.focused(), Some(leaf));
    assert_eq!(set.active(), source);
    assert!(stack.damage().is_empty());

    for id in [foreign, untracked] {
        stack.set_family_visible(id, true).unwrap();
        stack.focus(id).unwrap();
        stack.clear_damage();
        assert_eq!(
            set.move_focused_family(&mut stack, id, destination),
            Err(Error::UnavailableFocus)
        );
        assert_eq!(stack.focused(), Some(id));
        assert!(stack.damage().is_empty());
    }
    assert!(
        set.overview(&stack, source)
            .unwrap()
            .map(|window| window.id)
            .eq([root, leaf])
    );
    assert!(
        set.overview(&stack, destination)
            .unwrap()
            .map(|window| window.id)
            .eq([foreign])
    );
}

#[test]
fn moving_to_the_only_workspace_is_a_true_noop() {
    let mut set = Workspaces::new();
    let only = set.active();
    let mut stack = stack();
    let client = stack.connect_client().unwrap();
    let id = stack.insert_owned(client, bounds(1)).unwrap();
    set.track(&stack, id, only).unwrap();
    stack.focus(id).unwrap();
    stack.capture_pointer(client, id, (2, 4)).unwrap();
    stack.clear_damage();
    let before = stack.windows()[0];

    set.move_focused_family(&mut stack, id, only).unwrap();
    assert_eq!(set.active(), only);
    assert_eq!(stack.focused(), Some(id));
    assert_eq!(stack.windows(), &[before]);
    assert!(stack.damage().is_empty());
    stack.release_pointer(client, id).unwrap();
}
