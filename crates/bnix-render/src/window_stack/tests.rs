use super::*;
use crate::PixelFormat;

fn stack() -> WindowStack {
    WindowStack::new(Layout::new(20, 10, 80, PixelFormat::Rgba8888).unwrap())
}

fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

#[test]
fn insertion_orders_hits_and_click_focus_raises_without_reordering_siblings() {
    let mut stack = stack();
    let a = stack.insert(rect(0, 0, 8, 8)).unwrap();
    let b = stack.insert(rect(2, 2, 8, 8)).unwrap();
    let c = stack.insert(rect(3, 3, 8, 7)).unwrap();
    assert_eq!(stack.hit_test(3, 3), Some(c));
    assert_eq!(stack.focused(), Some(a));
    stack.focus(b).unwrap();
    assert_eq!(stack.focused(), Some(b));
    assert_eq!(stack.hit_test(3, 3), Some(b));
    assert!(stack.windows().iter().map(|window| window.id).eq([a, c, b]));
    assert_eq!(stack.hit_test(10, 3), Some(c));
    assert_eq!(stack.hit_test(11, 3), None);
}

#[test]
fn moving_a_window_updates_clipped_hits_and_preserves_its_identity() {
    let mut stack = stack();
    let id = stack.insert(rect(-3, -4, 5, 6)).unwrap();
    assert_eq!(
        stack.clipped_bounds(id),
        Ok(Some(Coverage {
            x: 0,
            y: 0,
            width: 2,
            height: 2
        }))
    );
    assert_eq!(stack.hit_test(1, 1), Some(id));
    assert_eq!(stack.hit_test(2, 1), None);
    stack.move_to(id, 18, 8).unwrap();
    assert_eq!(stack.hit_test(1, 1), None);
    assert_eq!(stack.hit_test(19, 9), Some(id));
    assert_eq!(stack.hit_test(20, 9), None);
    assert_eq!(stack.hit_test(19, 10), None);
    stack.move_to(id, i32::MIN, i32::MAX).unwrap();
    assert_eq!(stack.clipped_bounds(id), Ok(None));
    assert_eq!(stack.focused(), Some(id));
    let huge = stack
        .insert(rect(i32::MIN, i32::MIN, u32::MAX, u32::MAX))
        .unwrap();
    assert_eq!(
        stack.clipped_bounds(huge),
        Ok(Some(Coverage {
            x: 0,
            y: 0,
            width: 20,
            height: 10
        }))
    );
}

#[test]
fn hidden_and_closed_windows_do_not_receive_hits_or_focus() {
    let mut stack = stack();
    let a = stack.insert(rect(0, 0, 5, 5)).unwrap();
    let b = stack.insert(rect(0, 0, 5, 5)).unwrap();
    stack.focus(b).unwrap();
    stack.set_visible(b, false).unwrap();
    assert_eq!(stack.hit_test(0, 0), Some(a));
    assert_eq!(stack.clipped_bounds(b), Ok(None));
    assert_eq!(stack.focus(b), Err(StackError::Hidden));
    assert_eq!(stack.focused(), Some(a));
    stack.set_visible(b, true).unwrap();
    assert_eq!(stack.focused(), Some(a));
    assert_eq!(stack.hit_test(0, 0), Some(b));
    stack.close(a).unwrap();
    assert_eq!(stack.focused(), Some(b));
    stack.close(b).unwrap();
    assert_eq!(stack.focused(), None);
    assert_eq!(stack.hit_test(0, 0), None);
    assert_eq!(stack.focus(b), Err(StackError::Unknown));
}

#[test]
fn capacity_and_identity_exhaustion_do_not_reuse_stale_ids() {
    let mut stack = stack();
    let bounds = rect(0, 0, 1, 1);
    assert_eq!(stack.insert(rect(0, 0, 0, 1)), Err(StackError::EmptyBounds));
    let first = stack.insert(bounds).unwrap();
    for _ in 1..MAX_WINDOWS {
        stack.insert(bounds).unwrap();
    }
    assert_eq!(stack.insert(bounds), Err(StackError::Capacity));
    stack.close(first).unwrap();
    let replacement = stack.insert(bounds).unwrap();
    assert_ne!(replacement, first);
    assert_eq!(stack.move_to(first, 2, 2), Err(StackError::Unknown));
    stack.close(replacement).unwrap();
    stack.next_id = u64::MAX;
    assert_eq!(stack.insert(bounds), Err(StackError::IdentityExhausted));
    assert_eq!(stack.windows().len(), MAX_WINDOWS - 1);
}

fn coverage(x: u32, y: u32, width: u32, height: u32) -> Coverage {
    Coverage {
        x,
        y,
        width,
        height,
    }
}

#[test]
fn marks_clipped_old_and_new_bounds_when_moving_and_resizing() {
    let mut stack = stack();
    let id = stack.insert(rect(-2, 1, 6, 4)).unwrap();
    assert_eq!(stack.damage(), &[coverage(0, 1, 4, 4)]);
    stack.clear_damage();
    stack.move_to(id, 17, 8).unwrap();
    assert_eq!(
        stack.damage(),
        &[coverage(0, 1, 4, 4), coverage(17, 8, 3, 2)]
    );
    stack.clear_damage();
    stack.resize(id, 2, 1).unwrap();
    assert_eq!(
        stack.damage(),
        &[coverage(17, 8, 3, 2), coverage(17, 8, 2, 1)]
    );
    stack.clear_damage();
    assert_eq!(stack.resize(id, 0, 1), Err(StackError::EmptyBounds));
    stack.resize(id, 2, 1).unwrap();
    stack.move_to(id, 17, 8).unwrap();
    assert!(stack.damage().is_empty());
    assert_eq!(stack.clipped_bounds(id), Ok(Some(coverage(17, 8, 2, 1))));
}

#[test]
fn visibility_close_and_focus_mark_exposure_and_changed_focus_bounds() {
    let mut stack = stack();
    let back = stack.insert(rect(0, 0, 10, 5)).unwrap();
    let front = stack.insert(rect(4, 2, 8, 4)).unwrap();
    stack.clear_damage();
    stack.focus(front).unwrap();
    assert_eq!(
        stack.damage(),
        &[coverage(0, 0, 10, 5), coverage(4, 2, 8, 4)]
    );
    stack.clear_damage();
    stack.focus(back).unwrap();
    assert_eq!(
        stack.damage(),
        &[coverage(0, 0, 10, 5), coverage(4, 2, 8, 4)]
    );
    stack.clear_damage();
    stack.set_visible(back, false).unwrap();
    assert_eq!(
        stack.damage(),
        &[coverage(0, 0, 10, 5), coverage(4, 2, 8, 4)]
    );
    stack.clear_damage();
    stack.move_to(back, 16, 7).unwrap();
    stack.resize(back, 3, 2).unwrap();
    stack.set_visible(back, false).unwrap();
    assert!(stack.damage().is_empty());
    stack.set_visible(back, true).unwrap();
    assert_eq!(stack.damage(), &[coverage(16, 7, 3, 2)]);
    stack.clear_damage();
    stack.close(front).unwrap();
    assert_eq!(
        stack.damage(),
        &[coverage(4, 2, 8, 4), coverage(16, 7, 3, 2)]
    );
}

#[test]
fn reference_scene_exposed_and_new_pixels_are_covered() {
    let mut stack = stack();
    let background = stack.insert(rect(0, 0, 20, 10)).unwrap();
    let floating = stack.insert(rect(1, 1, 2, 2)).unwrap();
    stack.clear_damage();
    let pixel = |stack: &WindowStack, x, y| {
        let hit = stack.hit_test(x, y);
        (hit, hit == stack.focused())
    };
    let previous: [[_; 20]; 10] =
        core::array::from_fn(|y| core::array::from_fn(|x| pixel(&stack, x as u32, y as u32)));
    stack.move_to(floating, 10, 5).unwrap();
    assert_eq!(previous[1][1].0, Some(floating));
    assert_eq!(pixel(&stack, 1, 1).0, Some(background));
    assert_eq!(pixel(&stack, 10, 5).0, Some(floating));
    for (y, row) in previous.into_iter().enumerate() {
        for (x, prior) in row.into_iter().enumerate() {
            let (x, y) = (x as u32, y as u32);
            let covered = stack
                .damage()
                .iter()
                .any(|r| (r.x..r.x + r.width).contains(&x) && (r.y..r.y + r.height).contains(&y));
            assert_eq!(prior != pixel(&stack, x, y), covered);
        }
    }
}

#[test]
fn repeated_geometry_changes_fall_back_to_full_output_damage() {
    let mut stack = stack();
    let id = stack.insert(rect(0, 0, 1, 1)).unwrap();
    for x in 1..17 {
        stack.move_to(id, x, 0).unwrap();
    }
    assert_eq!(stack.damage(), &[coverage(0, 0, 20, 10)]);
    stack.clear_damage();
    stack.move_to(id, 18, 0).unwrap();
    assert_eq!(
        stack.damage(),
        &[coverage(16, 0, 1, 1), coverage(18, 0, 1, 1)]
    );
}

#[test]
fn disconnect_removes_only_owned_windows_preserving_survivor_order_and_damage() {
    let mut stack = stack();
    let a = stack.connect_client().unwrap();
    let b = stack.connect_client().unwrap();
    let first = stack.insert_owned(b, rect(0, 0, 2, 2)).unwrap();
    let doomed = stack.insert_owned(a, rect(-1, 1, 4, 3)).unwrap();
    let last = stack.insert_owned(b, rect(6, 5, 4, 3)).unwrap();
    let hidden = stack.insert_owned(a, rect(15, 0, 2, 2)).unwrap();
    stack.set_visible(hidden, false).unwrap();
    stack.focus(doomed).unwrap();
    stack.clear_damage();

    assert_eq!(stack.disconnect_client(a), Ok(2));
    assert_eq!(stack.focused(), Some(last));
    assert!(
        stack
            .windows()
            .iter()
            .map(|window| window.id)
            .eq([first, last])
    );
    assert_eq!(
        stack.damage(),
        &[coverage(0, 1, 3, 3), coverage(6, 5, 4, 3)]
    );
    assert_eq!(stack.authorize(b, first), Ok(()));
    assert_eq!(stack.authorize(b, last), Ok(()));
    assert_eq!(stack.authorize(b, doomed), Err(StackError::Unknown));
    assert_eq!(stack.authorize(a, first), Err(StackError::UnknownClient));
}

#[test]
fn client_slot_reuse_does_not_authorize_stale_or_foreign_requests() {
    let mut stack = stack();
    let dropped = stack.connect_client().unwrap();
    let other = stack.connect_client().unwrap();
    let foreign = stack.insert_owned(other, rect(0, 0, 1, 1)).unwrap();
    let system = stack.insert(rect(0, 0, 1, 1)).unwrap();
    assert_eq!(
        stack.authorize(dropped, foreign),
        Err(StackError::ForeignWindow)
    );
    assert_eq!(
        stack.authorize(other, system),
        Err(StackError::ForeignWindow)
    );
    for _ in 2..MAX_CLIENTS {
        stack.connect_client().unwrap();
    }
    assert_eq!(stack.connect_client(), Err(StackError::ClientCapacity));
    assert_eq!(stack.disconnect_client(dropped), Ok(0));
    let replacement = stack.connect_client().unwrap();
    assert_ne!(dropped, replacement);
    assert_eq!(
        stack.disconnect_client(dropped),
        Err(StackError::UnknownClient)
    );
    assert_eq!(
        stack.insert_owned(dropped, rect(0, 0, 1, 1)),
        Err(StackError::UnknownClient)
    );
    assert_eq!(
        stack.authorize(replacement, foreign),
        Err(StackError::ForeignWindow)
    );
    stack.disconnect_client(replacement).unwrap();
    stack.next_client = u64::MAX;
    assert_eq!(stack.connect_client(), Err(StackError::IdentityExhausted));
    assert_eq!(stack.authorize(other, foreign), Ok(()));
}
