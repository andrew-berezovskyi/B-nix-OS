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
