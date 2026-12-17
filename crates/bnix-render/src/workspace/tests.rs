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
