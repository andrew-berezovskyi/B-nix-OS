use super::*;
use crate::{Layout, PixelFormat, window_stack::StackError};

fn stack() -> WindowStack {
    WindowStack::new(Layout::new(320, 240, 1280, PixelFormat::Rgba8888).unwrap())
}

fn bounds(x: i32, y: i32, width: u32, height: u32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn decoration(window: WindowId) -> Decoration {
    Decoration {
        window,
        side: Side::Right,
        mode: Mode::Floating,
        resizable: true,
    }
}

#[test]
fn trusted_titlebar_and_exclusive_edges_override_matching_client_hints() {
    let mut stack = stack();
    let owner = stack.connect_client().unwrap();
    let window = stack.insert_owned(owner, bounds(20, 30, 200, 130)).unwrap();
    let hint = Some(ClientHint {
        client: owner,
        window,
        shape: ClientShape::Text,
    });
    let settings = decoration(window);
    let at =
        |local: (i32, i32)| resolve(&stack, (local.0 + 20, local.1 + 30), Some(settings), hint);
    for (point, shape) in [
        ((0, 0), CursorShape::ResizeDiagonalNwSe),
        ((0, 129), CursorShape::ResizeDiagonalNeSw),
        ((199, 129), CursorShape::ResizeDiagonalNwSe),
        ((199, 0), CursorShape::Arrow),
        ((50, 0), CursorShape::ResizeVertical),
        ((50, 8), CursorShape::Move),
        ((104, 8), CursorShape::Arrow),
        ((103, 8), CursorShape::Move),
        ((7, 80), CursorShape::ResizeHorizontal),
        ((8, 80), CursorShape::Text),
        ((50, 122), CursorShape::ResizeVertical),
        ((50, 121), CursorShape::Text),
        ((200, 80), CursorShape::Arrow),
    ] {
        assert_eq!(at(point), shape, "{point:?}");
    }

    for settings in [
        Decoration {
            mode: Mode::SnapLeft,
            ..settings
        },
        Decoration {
            resizable: false,
            ..settings
        },
    ] {
        assert_eq!(
            resolve(&stack, (21, 90), Some(settings), hint),
            CursorShape::Text
        );
    }
    let mirrored = Decoration {
        side: Side::Left,
        ..settings
    };
    assert_eq!(
        resolve(&stack, (23, 38), Some(mirrored), hint),
        CursorShape::Arrow
    );
}

#[test]
fn only_live_hovered_owner_content_controls_its_cursor_and_modals_block_parents() {
    let mut stack = stack();
    let owner = stack.connect_client().unwrap();
    let foreign = stack.connect_client().unwrap();
    let parent = stack.insert_owned(owner, bounds(-10, 0, 210, 170)).unwrap();
    let other = stack
        .insert_owned(foreign, bounds(100, 0, 205, 170))
        .unwrap();
    let hint = ClientHint {
        window: parent,
        client: owner,
        shape: ClientShape::Link,
    };
    assert_eq!(
        resolve(&stack, (0, 80), Some(decoration(parent)), Some(hint)),
        CursorShape::Link
    );
    assert_eq!(
        resolve(&stack, (120, 80), Some(decoration(other)), Some(hint)),
        CursorShape::Arrow
    );
    assert_eq!(
        resolve(&stack, (0, 80), None, Some(hint)),
        CursorShape::Arrow
    );
    assert_eq!(
        resolve(&stack, (0, 80), Some(decoration(other)), Some(hint)),
        CursorShape::Arrow
    );
    let forged = ClientHint {
        window: other,
        ..hint
    };
    assert_eq!(
        resolve(&stack, (120, 80), Some(decoration(other)), Some(forged),),
        CursorShape::Arrow
    );
    assert_eq!(
        resolve(&stack, (-1, 80), None, Some(hint)),
        CursorShape::Arrow
    );

    let modal = stack
        .insert_modal(owner, parent, bounds(40, 45, 80, 70))
        .unwrap();
    assert_eq!(
        resolve(&stack, (0, 80), Some(decoration(parent)), Some(hint)),
        CursorShape::NotAllowed
    );
    let modal_hint = ClientHint {
        window: modal,
        ..hint
    };
    assert_eq!(
        resolve(&stack, (60, 95), Some(decoration(modal)), Some(modal_hint)),
        CursorShape::Link
    );
    stack.disconnect_client(owner).unwrap();
    assert_eq!(
        resolve(&stack, (60, 95), Some(decoration(modal)), Some(modal_hint)),
        CursorShape::Arrow
    );
}

#[test]
fn capture_uses_press_geometry_and_current_resize_policy() {
    let mut stack = stack();
    let owner = stack.connect_client().unwrap();
    let window = stack.insert_owned(owner, bounds(20, 30, 200, 130)).unwrap();
    let settings = decoration(window);
    stack.capture_pointer(owner, window, (219, 159)).unwrap();
    stack.move_to(window, 30, 40).unwrap();
    assert_eq!(
        resolve(&stack, (-1, -1), Some(settings), None),
        CursorShape::ResizeDiagonalNwSe
    );

    for changed in [
        Decoration {
            resizable: false,
            ..settings
        },
        Decoration {
            mode: Mode::Maximized,
            ..settings
        },
        Decoration {
            mode: Mode::SnapRight,
            ..settings
        },
    ] {
        assert_eq!(
            resolve(&stack, (-1, -1), Some(changed), None),
            CursorShape::Arrow
        );
    }
    assert_eq!(resolve(&stack, (-1, -1), None, None), CursorShape::Arrow);

    stack.release_pointer(owner, window).unwrap();
    assert_eq!(
        resolve(&stack, (-1, -1), Some(settings), None),
        CursorShape::Arrow
    );
    stack.capture_pointer(owner, window, (110, 90)).unwrap();
    assert_eq!(
        resolve(&stack, (-1, -1), Some(settings), None),
        CursorShape::Arrow
    );
    stack.release_pointer(owner, window).unwrap();

    stack.capture_pointer(owner, window, (100, 55)).unwrap();
    assert_eq!(
        resolve(&stack, (-1, -1), Some(settings), None),
        CursorShape::Move
    );
    stack
        .insert_modal(owner, window, bounds(40, 55, 100, 80))
        .unwrap();
    assert_eq!(
        stack.release_pointer(owner, window),
        Err(StackError::NoCapture)
    );
    assert_eq!(
        resolve(&stack, (-1, -1), Some(settings), None),
        CursorShape::Arrow
    );
}

#[test]
fn identical_stacks_derive_drag_from_their_own_current_decoration() {
    let setup = || {
        let mut stack = stack();
        let owner = stack.connect_client().unwrap();
        let window = stack.insert_owned(owner, bounds(20, 30, 200, 130)).unwrap();
        stack.capture_pointer(owner, window, (100, 44)).unwrap();
        (stack, window)
    };
    let (first, first_id) = setup();
    let (second, second_id) = setup();
    assert_eq!(first_id, second_id);
    let right = decoration(first_id);
    let left = Decoration {
        side: Side::Left,
        ..decoration(second_id)
    };

    assert_eq!(
        resolve(&first, (500, 500), Some(right), None),
        CursorShape::Move
    );
    assert_eq!(
        resolve(&second, (500, 500), Some(left), None),
        CursorShape::Arrow
    );
    assert_eq!(resolve(&second, (500, 500), None, None), CursorShape::Arrow);
    assert_eq!(
        resolve(&first, (500, 500), Some(left), None),
        CursorShape::Arrow
    );
    assert_eq!(
        resolve(&first, (500, 500), Some(right), None),
        CursorShape::Move
    );
}
