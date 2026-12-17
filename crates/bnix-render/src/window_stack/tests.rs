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

fn target(client: ClientId, window: WindowId, x: i32, y: i32) -> Option<PointerTarget> {
    Some(PointerTarget {
        client,
        window,
        x,
        y,
    })
}

#[test]
fn capture_requires_the_live_owner_of_the_topmost_press_target() {
    let mut stack = stack();
    let back_client = stack.connect_client().unwrap();
    let front_client = stack.connect_client().unwrap();
    let back = stack.insert_owned(back_client, rect(0, 0, 8, 8)).unwrap();
    let front = stack.insert_owned(front_client, rect(2, 2, 6, 6)).unwrap();
    assert_eq!(
        stack.pointer_target(3, 3),
        Ok(target(front_client, front, 1, 1))
    );
    assert_eq!(
        stack.capture_pointer(back_client, back, (3, 3)),
        Err(StackError::NotPointerTarget)
    );
    assert_eq!(
        stack.capture_pointer(back_client, front, (3, 3)),
        Err(StackError::ForeignWindow)
    );
    assert_eq!(
        stack.capture_pointer(front_client, front, (8, 3)),
        Err(StackError::NotPointerTarget)
    );

    stack.capture_pointer(front_client, front, (3, 3)).unwrap();
    stack.focus(back).unwrap();
    assert_eq!(stack.hit_test(3, 3), Some(back));
    assert_eq!(
        stack.pointer_target(3, 3),
        Ok(target(front_client, front, 1, 1))
    );
    assert_eq!(
        stack.pointer_target(-3, 12),
        Ok(target(front_client, front, -5, 10))
    );
    assert_eq!(
        stack.capture_pointer(back_client, back, (3, 3)),
        Err(StackError::CaptureBusy)
    );
    assert_eq!(
        stack.release_pointer(back_client, front),
        Err(StackError::ForeignWindow)
    );
    assert_eq!(
        stack.release_pointer(back_client, back),
        Err(StackError::NoCapture)
    );
    stack.release_pointer(front_client, front).unwrap();
    assert_eq!(
        stack.pointer_target(3, 3),
        Ok(target(back_client, back, 3, 3))
    );
    assert_eq!(stack.pointer_target(-3, 12), Ok(None));
}

#[test]
fn teardown_and_hide_cancel_capture_without_migrating_it_to_a_replacement() {
    let mut stack = stack();
    let owner = stack.connect_client().unwrap();
    let survivor = stack.connect_client().unwrap();
    let back = stack.insert_owned(survivor, rect(0, 0, 9, 9)).unwrap();
    let first = stack.insert_owned(owner, rect(2, 2, 4, 4)).unwrap();
    stack.capture_pointer(owner, first, (3, 3)).unwrap();
    stack.set_visible(first, false).unwrap();
    assert_eq!(stack.pointer_target(3, 3), Ok(target(survivor, back, 3, 3)));
    stack.set_visible(first, true).unwrap();
    assert_eq!(stack.pointer_target(-1, 3), Ok(None));
    stack.capture_pointer(owner, first, (3, 3)).unwrap();
    stack.close(first).unwrap();
    assert_eq!(stack.pointer_target(3, 3), Ok(target(survivor, back, 3, 3)));
    let next = stack.insert_owned(owner, rect(4, 4, 4, 4)).unwrap();
    stack.capture_pointer(owner, next, (4, 4)).unwrap();
    assert_eq!(stack.disconnect_client(owner), Ok(1));
    let replacement = stack.connect_client().unwrap();
    assert_eq!(
        stack.release_pointer(owner, next),
        Err(StackError::UnknownClient)
    );
    let window = stack.insert_owned(replacement, rect(4, 4, 4, 4)).unwrap();
    assert_eq!(stack.pointer_target(-1, 4), Ok(None));
    assert_eq!(
        stack.pointer_target(4, 4),
        Ok(target(replacement, window, 0, 0))
    );
    stack.capture_pointer(replacement, window, (4, 4)).unwrap();
    stack.cancel_pointer_capture();
    assert_eq!(stack.pointer_target(-1, 4), Ok(None));
}

#[test]
fn compositor_windows_block_hits_and_captured_coordinate_overflow_fails() {
    let mut stack = stack();
    let client = stack.connect_client().unwrap();
    let window = stack.insert_owned(client, rect(0, 0, 8, 8)).unwrap();
    let system = stack.insert(rect(0, 0, 2, 2)).unwrap();
    assert_eq!(stack.hit_test(1, 1), Some(system));
    assert_eq!(stack.pointer_target(1, 1), Ok(None));
    assert_eq!(
        stack.capture_pointer(client, window, (1, 1)),
        Err(StackError::NotPointerTarget)
    );
    stack.capture_pointer(client, window, (3, 3)).unwrap();
    stack.move_to(window, i32::MIN, 0).unwrap();
    assert_eq!(
        stack.pointer_target(i32::MAX, 0),
        Err(StackError::PointerCoordinate)
    );
    assert_eq!(
        stack.pointer_target(i32::MIN, 0),
        Ok(target(client, window, 0, 0))
    );
}

fn limits() -> ResizeLimits {
    ResizeLimits::new((1, 1), (6, 6)).unwrap()
}

fn resize_frame(width: u32, height: u32, bytes: &[u8]) -> Surface<'_> {
    let layout = Layout::new(
        width,
        height,
        width as usize * 4,
        crate::PixelFormat::Rgba8888,
    )
    .unwrap();
    Surface::new(layout, bytes).unwrap()
}

#[test]
fn resize_offer_preserves_geometry_until_exact_owned_frame_is_committed() {
    let mut stack = stack();
    let actor = stack.connect_client().unwrap();
    let foreign = stack.connect_client().unwrap();
    let window = stack.insert_owned(actor, rect(1, 2, 2, 2)).unwrap();
    stack.clear_damage();
    let old = stack
        .request_resize(actor, window, (3, 3), limits())
        .unwrap();
    let current = stack
        .request_resize(actor, window, (4, 3), limits())
        .unwrap();
    assert_eq!(current.dimensions(), (4, 3));
    assert_eq!(
        stack.request_resize(actor, window, (7, 3), limits()),
        Err(StackError::ResizeLimits)
    );
    assert_eq!(
        stack.commit_resize(actor, old, &resize_frame(3, 3, &[0; 36])),
        Err(StackError::StaleResize)
    );
    assert_eq!(
        stack.commit_resize(actor, current, &resize_frame(3, 3, &[0; 36])),
        Err(StackError::ResizeFrame)
    );
    assert_eq!(
        stack.commit_resize(foreign, current, &resize_frame(4, 3, &[0; 48])),
        Err(StackError::ForeignWindow)
    );
    assert_eq!(stack.windows()[0].bounds, rect(1, 2, 2, 2));
    assert!(stack.damage().is_empty());

    stack.move_to(window, 2, 3).unwrap();
    stack.clear_damage();
    let replacement = resize_frame(4, 3, &[0; 48]);
    assert_eq!(stack.commit_resize(actor, current, &replacement), Ok(()));
    assert_eq!(stack.windows()[0].bounds, rect(2, 3, 4, 3));
    assert_eq!(
        stack.damage(),
        &[coverage(2, 3, 2, 2), coverage(2, 3, 4, 3)]
    );
    assert_eq!(
        stack.commit_resize(actor, current, &replacement),
        Err(StackError::StaleResize)
    );
}

#[test]
fn cancelled_direct_and_removed_window_resizes_do_not_reactivate_tickets() {
    let mut stack = stack();
    let client = stack.connect_client().unwrap();
    let window = stack.insert_owned(client, rect(1, 2, 2, 2)).unwrap();
    let frame = resize_frame(2, 2, &[0; 16]);
    let cancelled = stack
        .request_resize(client, window, (2, 2), limits())
        .unwrap();
    stack.cancel_resize(client, cancelled).unwrap();
    assert_eq!(
        stack.commit_resize(client, cancelled, &frame),
        Err(StackError::StaleResize)
    );

    let direct = stack
        .request_resize(client, window, (2, 2), limits())
        .unwrap();
    stack.resize(window, 2, 2).unwrap();
    assert_eq!(
        stack.commit_resize(client, direct, &frame),
        Err(StackError::StaleResize)
    );
    let same_size = stack
        .request_resize(client, window, (2, 2), limits())
        .unwrap();
    stack.clear_damage();
    assert_eq!(stack.commit_resize(client, same_size, &frame), Ok(()));
    assert_eq!(stack.damage(), &[coverage(1, 2, 2, 2)]);

    let orphan = stack
        .request_resize(client, window, (2, 2), limits())
        .unwrap();
    stack.disconnect_client(client).unwrap();
    let new = stack.connect_client().unwrap();
    stack.insert_owned(new, rect(1, 2, 2, 2)).unwrap();
    assert_eq!(
        stack.commit_resize(client, orphan, &frame),
        Err(StackError::UnknownClient)
    );
    assert_eq!(
        stack.commit_resize(new, orphan, &frame),
        Err(StackError::Unknown)
    );
}

#[test]
fn resize_counter_exhaustion_preserves_a_pending_offer_and_valid_recovery() {
    assert_eq!(
        ResizeLimits::new((0, 1), (2, 2)),
        Err(StackError::ResizeLimits)
    );
    assert_eq!(
        ResizeLimits::new((3, 2), (2, 2)),
        Err(StackError::ResizeLimits)
    );
    let mut stack = stack();
    let client = stack.connect_client().unwrap();
    let window = stack.insert_owned(client, rect(1, 2, 2, 2)).unwrap();
    let current = stack
        .request_resize(client, window, (1, 1), limits())
        .unwrap();
    stack.next_resize = u64::MAX;
    stack.clear_damage();
    assert_eq!(
        stack.request_resize(client, window, (2, 2), limits()),
        Err(StackError::IdentityExhausted)
    );
    assert!(stack.damage().is_empty());
    assert_eq!(
        stack.commit_resize(client, current, &resize_frame(1, 1, &[0; 4])),
        Ok(())
    );
    assert_eq!(stack.windows()[0].bounds, rect(1, 2, 1, 1));
}

#[test]
fn window_local_damage_translates_clips_and_never_wraps_at_output_edges() {
    let mut stack = stack();
    let left = stack.insert(rect(-3, -2, 8, 6)).unwrap();
    let right = stack.insert(rect(18, 8, 5, 5)).unwrap();
    let huge = stack
        .insert(rect(i32::MAX, i32::MIN, u32::MAX, u32::MAX))
        .unwrap();
    stack.clear_damage();
    stack
        .invalidate_regions(
            left,
            (8, 6),
            &[Coverage {
                x: 2,
                y: 1,
                width: 3,
                height: 3,
            }],
        )
        .unwrap();
    stack
        .invalidate_regions(
            right,
            (5, 5),
            &[Coverage {
                x: 1,
                y: 0,
                width: 3,
                height: 4,
            }],
        )
        .unwrap();
    stack
        .invalidate_regions(
            huge,
            (u32::MAX, u32::MAX),
            &[Coverage {
                x: u32::MAX - 1,
                y: 1 << 31,
                width: 1,
                height: 1,
            }],
        )
        .unwrap();
    assert_eq!(
        stack.damage(),
        &[
            Coverage {
                x: 0,
                y: 0,
                width: 2,
                height: 2
            },
            Coverage {
                x: 19,
                y: 8,
                width: 1,
                height: 2
            }
        ],
    );
}

#[test]
fn invalid_or_stale_local_damage_keeps_existing_output_damage_untouched() {
    let mut stack = stack();
    let id = stack.insert(rect(4, 3, 5, 5)).unwrap();
    stack.clear_damage();
    let prior = Coverage {
        x: 0,
        y: 0,
        width: 1,
        height: 1,
    };
    stack.invalidate_rect(rect(0, 0, 1, 1));
    let valid = Coverage {
        x: 0,
        y: 0,
        width: 2,
        height: 2,
    };
    let outside = Coverage {
        x: u32::MAX,
        ..valid
    };
    assert_eq!(
        stack.invalidate_regions(id, (5, 5), &[valid, outside]),
        Err(StackError::DamageBounds)
    );
    assert_eq!(
        stack.invalidate_regions(id, (5, 5), &[valid; MAX_SOURCE_DAMAGE_REGIONS + 1]),
        Err(StackError::DamageCount)
    );
    assert_eq!(
        stack.invalidate_regions(id, (5, 5), &[Coverage { height: 0, ..valid }]),
        Err(StackError::DamageBounds)
    );
    assert_eq!(stack.damage(), &[prior]);

    stack.resize(id, 4, 4).unwrap();
    stack.clear_damage();
    assert_eq!(
        stack.invalidate_regions(id, (5, 5), &[valid]),
        Err(StackError::DamageExtent)
    );
    assert!(stack.damage().is_empty());
    stack.set_visible(id, false).unwrap();
    stack.clear_damage();
    stack.invalidate_regions(id, (4, 4), &[valid]).unwrap();
    assert!(stack.damage().is_empty());
    stack.close(id).unwrap();
    stack.insert(rect(4, 3, 4, 4)).unwrap();
    stack.clear_damage();
    assert_eq!(
        stack.invalidate_regions(id, (4, 4), &[valid]),
        Err(StackError::Unknown)
    );
    assert!(stack.damage().is_empty());
}

#[test]
fn window_local_damage_inherits_the_output_tracker_fallback() {
    let mut stack = stack();
    let id = stack.insert(rect(0, 0, 18, 1)).unwrap();
    stack.clear_damage();
    let regions: [Coverage; crate::damage::CAPACITY + 1] = core::array::from_fn(|x| Coverage {
        x: x as u32,
        y: 0,
        width: 1,
        height: 1,
    });
    stack.invalidate_regions(id, (18, 1), &regions).unwrap();
    assert_eq!(
        stack.damage(),
        &[Coverage {
            x: 0,
            y: 0,
            width: 20,
            height: 10
        }]
    );
}

#[test]
fn modal_blocks_only_parent_hits_and_restores_parent_after_nested_close() {
    let mut stack = stack();
    let first = stack.connect_client().unwrap();
    let second = stack.connect_client().unwrap();
    let underneath = stack.insert_owned(second, rect(0, 0, 8, 8)).unwrap();
    let parent = stack.insert_owned(first, rect(0, 0, 8, 8)).unwrap();
    let other = stack.insert_owned(second, rect(12, 0, 6, 8)).unwrap();
    stack.focus(parent).unwrap();
    stack.capture_pointer(first, parent, (0, 0)).unwrap();
    let modal = stack.insert_modal(first, parent, rect(3, 3, 4, 4)).unwrap();
    assert_eq!(stack.focused(), Some(modal));
    assert_eq!(
        stack.release_pointer(first, parent),
        Err(StackError::NoCapture)
    );
    assert_eq!(stack.hit_test(0, 0), Some(parent));
    assert_eq!(stack.pointer_target(0, 0), Ok(None));
    assert_eq!(
        stack.capture_pointer(first, parent, (0, 0)),
        Err(StackError::NotPointerTarget)
    );
    assert_eq!(stack.pointer_target(3, 3).unwrap().unwrap().window, modal);
    assert_eq!(stack.pointer_target(13, 2).unwrap().unwrap().window, other);

    stack.focus(other).unwrap();
    stack.capture_pointer(second, other, (13, 2)).unwrap();
    let nested = stack.insert_modal(first, modal, rect(4, 4, 12, 2)).unwrap();
    assert_eq!(stack.focused(), Some(other));
    assert_eq!(stack.pointer_target(0, 0).unwrap().unwrap().window, other);
    stack.release_pointer(second, other).unwrap();
    assert_eq!(stack.pointer_target(13, 4).unwrap().unwrap().window, other);
    assert_eq!(stack.pointer_target(3, 3), Ok(None));
    assert_eq!(stack.pointer_target(4, 4).unwrap().unwrap().window, nested);
    assert_eq!(stack.focus_target(parent), Ok(nested));

    stack.focus(parent).unwrap();
    assert_eq!(stack.focused(), Some(nested));
    stack.close(nested).unwrap();
    assert_eq!(stack.focused(), Some(modal));
    stack.close(modal).unwrap();
    assert_eq!(stack.focused(), Some(parent));
    assert_eq!(stack.pointer_target(0, 0).unwrap().unwrap().window, parent);
    assert_eq!(stack.authorize(second, underneath), Ok(()));
}

#[test]
fn invalid_modal_operations_are_atomic_and_disconnect_reclaims_the_owned_chain() {
    let mut stack = stack();
    let owner = stack.connect_client().unwrap();
    let sibling = stack.connect_client().unwrap();
    let parent = stack.insert_owned(owner, rect(1, 1, 8, 8)).unwrap();
    let untouched = stack.insert_owned(sibling, rect(12, 1, 6, 6)).unwrap();
    let box_bounds = rect(3, 3, 4, 4);
    stack.set_visible(parent, false).unwrap();
    assert_eq!(
        stack.insert_modal(owner, parent, box_bounds),
        Err(StackError::Hidden)
    );
    stack.set_visible(parent, true).unwrap();
    assert_eq!(
        stack.insert_modal(sibling, parent, box_bounds),
        Err(StackError::ForeignWindow)
    );
    let modal = stack.insert_modal(owner, parent, box_bounds).unwrap();
    let nested = stack.insert_modal(owner, modal, rect(4, 4, 2, 2)).unwrap();
    stack.focus(parent).unwrap();
    stack.clear_damage();

    assert_eq!(
        stack.insert_modal(owner, parent, box_bounds),
        Err(StackError::ModalActive)
    );
    assert_eq!(stack.close(parent), Err(StackError::ModalActive));
    assert_eq!(
        stack.set_visible(parent, false),
        Err(StackError::ModalActive)
    );
    assert_eq!(
        stack.set_visible(nested, false),
        Err(StackError::ModalActive)
    );
    assert_eq!(stack.focused(), Some(nested));
    assert!(stack.damage().is_empty());

    stack.capture_pointer(owner, nested, (4, 4)).unwrap();
    assert_eq!(stack.disconnect_client(owner), Ok(3));
    assert_eq!(stack.focused(), Some(untouched));
    assert_eq!(stack.focus_target(parent), Err(StackError::Unknown));
    assert_eq!(stack.focus_target(nested), Err(StackError::Unknown));
    assert_eq!(
        stack.insert_modal(owner, parent, box_bounds),
        Err(StackError::UnknownClient)
    );
    let replacement = stack.connect_client().unwrap();
    let new_parent = stack.insert_owned(replacement, rect(1, 1, 8, 8)).unwrap();
    assert_eq!(stack.focus_target(new_parent), Ok(new_parent));
    assert_eq!(
        stack.pointer_target(4, 4).unwrap().unwrap().window,
        new_parent
    );
}

#[test]
fn modal_family_hide_and_restore_preserve_focus_capture_and_pending_resize_policy() {
    let mut stack = stack();
    let owner = stack.connect_client().unwrap();
    let another_client = stack.connect_client().unwrap();
    let sibling = stack
        .insert_owned(another_client, rect(0, 0, 10, 9))
        .unwrap();
    let parent = stack.insert_owned(owner, rect(0, 0, 10, 9)).unwrap();
    let independent = stack.insert_owned(owner, rect(13, 0, 6, 8)).unwrap();
    let child = stack.insert_modal(owner, parent, rect(1, 1, 6, 6)).unwrap();
    let nested = stack.insert_modal(owner, child, rect(2, 2, 4, 4)).unwrap();
    let limits = ResizeLimits::new((1, 1), (8, 8)).unwrap();
    let ticket = stack.request_resize(owner, nested, (2, 2), limits).unwrap();
    stack.focus(parent).unwrap();
    stack.capture_pointer(owner, nested, (3, 3)).unwrap();
    let order: [WindowId; 5] = core::array::from_fn(|index| stack.windows()[index].id);
    stack.clear_damage();

    assert_eq!(
        stack.set_family_visible(child, false),
        Err(StackError::ModalRootRequired)
    );
    assert!(stack.damage().is_empty());
    stack.set_family_visible(parent, false).unwrap();
    assert_eq!(stack.focused(), Some(independent));
    assert_eq!(stack.focused_root(), Some(independent));
    assert_eq!(
        stack.release_pointer(owner, nested),
        Err(StackError::NoCapture)
    );
    assert_eq!(stack.focus_target(parent), Err(StackError::Hidden));
    assert_eq!(stack.pointer_target(3, 3).unwrap().unwrap().window, sibling);
    assert_eq!(
        stack.pointer_target(14, 3).unwrap().unwrap().window,
        independent
    );
    let modal_damage = Coverage {
        x: 2,
        y: 2,
        width: 4,
        height: 4,
    };
    assert!(stack.damage().contains(&modal_damage));
    assert!(stack.windows().iter().map(|window| window.id).eq(order));
    stack.clear_damage();
    assert_eq!(stack.set_visible(child, true), Err(StackError::ModalActive));
    stack.set_family_visible(parent, false).unwrap();
    assert!(stack.damage().is_empty());

    let layout = Layout::new(2, 2, 8, PixelFormat::Rgba8888).unwrap();
    let frame = Surface::new(layout, &[0; 16]).unwrap();
    stack.commit_resize(owner, ticket, &frame).unwrap();
    assert!(stack.damage().is_empty());
    stack.set_family_visible(parent, true).unwrap();
    assert_eq!(stack.focused(), Some(independent));
    stack.focus(parent).unwrap();
    assert_eq!(stack.focused_root(), Some(parent));
    assert_eq!(stack.focused(), Some(nested));
    assert_eq!(stack.pointer_target(3, 3).unwrap().unwrap().window, nested);
    assert!(stack.windows().iter().map(|window| window.id).eq(order));
}

#[test]
fn showing_the_only_family_resolves_its_leaf_and_hidden_disconnect_does_not_restore_it() {
    let mut stack = stack();
    let owner = stack.connect_client().unwrap();
    let parent = stack.insert_owned(owner, rect(0, 0, 8, 8)).unwrap();
    let child = stack.insert_modal(owner, parent, rect(2, 2, 4, 4)).unwrap();
    stack.set_family_visible(parent, false).unwrap();
    assert_eq!(stack.focused(), None);
    stack.set_family_visible(parent, true).unwrap();
    assert_eq!(stack.focused(), Some(child));

    stack.set_family_visible(parent, false).unwrap();
    stack.clear_damage();
    assert_eq!(stack.disconnect_client(owner), Ok(2));
    assert!(stack.damage().is_empty());
    assert_eq!(
        stack.set_family_visible(parent, true),
        Err(StackError::Unknown)
    );
    let new_owner = stack.connect_client().unwrap();
    let replacement = stack.insert_owned(new_owner, rect(0, 0, 8, 8)).unwrap();
    assert_ne!(replacement, parent);
    assert_eq!(stack.focused_root(), Some(replacement));
    assert_eq!(
        stack.pointer_target(3, 3).unwrap().unwrap().window,
        replacement
    );
}

#[test]
fn placement_offers_preserve_geometry_until_exact_commit_and_cancel_only_on_changed_moves() {
    let mut stack = stack();
    let owner = stack.connect_client().unwrap();
    let foreign = stack.connect_client().unwrap();
    let original = rect(1, 1, 4, 4);
    let window = stack.insert_owned(owner, original).unwrap();
    let limits = ResizeLimits::new((1, 1), (6, 6)).unwrap();
    let destination = rect(13, 6, 2, 2);
    let layout = Layout::new(2, 2, 8, PixelFormat::Rgba8888).unwrap();
    let frame = Surface::new(layout, &[0; 16]).unwrap();
    stack.clear_damage();

    let offer = stack
        .request_placement(owner, window, destination, limits)
        .unwrap();
    assert_eq!(
        stack.request_placement(owner, window, rect(i32::MAX, 0, 2, 2), limits),
        Err(StackError::PlacementBounds)
    );
    assert_eq!(
        stack.request_placement(owner, window, rect(0, i32::MAX - 1, 2, 2), limits),
        Err(StackError::PlacementBounds)
    );
    assert_eq!(
        stack.commit_resize(foreign, offer, &frame),
        Err(StackError::ForeignWindow)
    );
    stack.move_to(window, original.x, original.y).unwrap();
    assert_eq!(stack.windows()[0].bounds, original);
    assert!(stack.damage().is_empty());
    stack.commit_resize(owner, offer, &frame).unwrap();
    assert_eq!(stack.windows()[0].bounds, destination);

    let old = stack
        .request_placement(owner, window, original, limits)
        .unwrap();
    let latest = stack
        .request_placement(owner, window, rect(2, 2, 2, 2), limits)
        .unwrap();
    assert_eq!(
        stack.commit_resize(owner, old, &frame),
        Err(StackError::StaleResize)
    );
    stack.move_to(window, 6, 5).unwrap();
    stack.clear_damage();
    assert_eq!(
        stack.commit_resize(owner, latest, &frame),
        Err(StackError::StaleResize)
    );
    assert_eq!(stack.windows()[0].bounds, rect(6, 5, 2, 2));
    assert!(stack.damage().is_empty());

    let dimensions_only = stack.request_resize(owner, window, (2, 2), limits).unwrap();
    stack.move_to(window, 3, 2).unwrap();
    stack.commit_resize(owner, dimensions_only, &frame).unwrap();
    assert_eq!(stack.windows()[0].bounds, rect(3, 2, 2, 2));
}

#[test]
fn placement_of_hidden_modal_preserves_family_visibility_and_resolved_focus() {
    let mut stack = stack();
    let owner = stack.connect_client().unwrap();
    let parent = stack.insert_owned(owner, rect(0, 0, 8, 8)).unwrap();
    let modal = stack.insert_modal(owner, parent, rect(2, 2, 4, 4)).unwrap();
    stack.set_family_visible(parent, false).unwrap();
    stack.clear_damage();
    let limits = ResizeLimits::new((1, 1), (6, 6)).unwrap();
    let next = rect(5, 4, 2, 2);
    let ticket = stack.request_placement(owner, modal, next, limits).unwrap();
    let frame = Surface::new(
        Layout::new(2, 2, 8, PixelFormat::Rgba8888).unwrap(),
        &[0; 16],
    )
    .unwrap();
    stack.commit_resize(owner, ticket, &frame).unwrap();
    assert_eq!(stack.clipped_bounds(modal), Ok(None));
    assert!(stack.damage().is_empty());
    stack.set_family_visible(parent, true).unwrap();
    assert_eq!(stack.focused(), Some(modal));
    assert_eq!(stack.focused_root(), Some(parent));
    assert_eq!(stack.hit_test(5, 4), Some(modal));
}
