use super::*;
use crate::{
    scale::Extent,
    shell_layout::{Items, ShellLayout},
};

fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn point(x: u32, y: u32) -> Point {
    Point { x, y }
}

#[test]
fn left_and_right_controls_mirror_exactly_at_exclusive_edges() {
    let left = Titlebar::new(160, 80, Side::Left, false).unwrap();
    let right = Titlebar::new(160, 80, Side::Right, true).unwrap();
    assert_eq!(
        left.buttons()
            .map(|button| (button.control, button.bounds.x)),
        [
            (Control::Close, 0),
            (Control::Maximize, 32),
            (Control::Minimize, 64)
        ]
    );
    assert_eq!(
        right
            .buttons()
            .map(|button| (button.control, button.bounds.x)),
        [
            (Control::Minimize, 64),
            (Control::Restore, 96),
            (Control::Close, 128)
        ]
    );

    for (x, left_hit, right_hit) in [
        (0, Some(Control::Close), None),
        (31, Some(Control::Close), None),
        (32, Some(Control::Maximize), None),
        (63, Some(Control::Maximize), None),
        (64, Some(Control::Minimize), Some(Control::Minimize)),
        (95, Some(Control::Minimize), Some(Control::Minimize)),
        (96, None, Some(Control::Restore)),
        (127, None, Some(Control::Restore)),
        (128, None, Some(Control::Close)),
        (159, None, Some(Control::Close)),
        (160, None, None),
    ] {
        assert_eq!(left.hit_test(point(x, TITLEBAR_HEIGHT - 1)), left_hit);
        assert_eq!(right.hit_test(point(x, TITLEBAR_HEIGHT - 1)), right_hit);
        assert_eq!(left.hit_test(point(x, TITLEBAR_HEIGHT)), None);
        assert_eq!(right.hit_test(point(x, TITLEBAR_HEIGHT)), None);
    }
    assert!(matches!(
        Titlebar::new(95, 80, Side::Right, false),
        Err(Error::NarrowTitlebar)
    ));
    assert!(matches!(
        Titlebar::new(160, 31, Side::Left, false),
        Err(Error::NarrowTitlebar)
    ));
}

#[test]
fn snap_halves_and_maximize_respect_the_panel_and_dock_insets() {
    let shell = ShellLayout::new(
        Extent {
            width: 641,
            height: 480,
        },
        Items {
            apps: 3,
            ..Items::default()
        },
    )
    .unwrap();
    let area = shell.workspace();
    let original = rect(70, 60, 320, 200);
    let floating = Placement::new(original).unwrap();
    let minimum = (96, 32);
    let left = floating.propose(Mode::SnapLeft, area, minimum).unwrap();
    let right = left.propose(Mode::SnapRight, area, minimum).unwrap();
    let maximized = right.propose(Mode::Maximized, area, minimum).unwrap();
    let restored = maximized.propose(Mode::Floating, area, minimum).unwrap();
    assert_eq!(left.bounds(), rect(0, 36, 320, 384));
    assert_eq!(right.bounds(), rect(320, 36, 321, 384));
    assert_eq!(maximized.bounds(), rect(0, 36, 641, 384));
    assert_eq!(maximized.mode(), Mode::Maximized);
    assert_eq!(restored.bounds(), original);
    assert_eq!(restored.mode(), Mode::Floating);
    assert_eq!(floating.bounds(), original);
}

#[test]
fn restore_fits_a_changed_work_area_without_losing_original_floating_bounds() {
    let original = rect(45, 70, 420, 260);
    let placement = Placement::new(original).unwrap();
    let original_area = Coverage {
        x: 10,
        y: 36,
        width: 800,
        height: 390,
    };
    let changed = Coverage {
        x: 100,
        y: 36,
        width: 280,
        height: 170,
    };
    let max = placement
        .propose(Mode::Maximized, original_area, (64, 64))
        .unwrap();
    let constrained = max.propose(Mode::Floating, changed, (64, 64)).unwrap();
    assert_eq!(constrained.bounds(), rect(100, 36, 280, 170));
    assert_eq!(
        constrained
            .propose(Mode::Floating, original_area, (64, 64))
            .unwrap()
            .bounds(),
        original
    );
}

#[test]
fn invalid_work_areas_and_minimum_sizes_leave_the_original_placement() {
    let original = rect(45, 70, 420, 260);
    assert_eq!(
        Placement::new(rect(0, 0, 0, 1)),
        Err(Error::EmptyFloatingBounds)
    );
    let placement = Placement::new(original).unwrap();
    let work = Coverage {
        x: 0,
        y: 36,
        width: 179,
        height: 220,
    };
    assert_eq!(
        placement.propose(Mode::SnapLeft, work, (90, 32)),
        Err(Error::MinimumSize)
    );
    assert!(placement.propose(Mode::SnapRight, work, (90, 32)).is_ok());
    assert_eq!(
        placement.propose(Mode::Maximized, work, (0, 32)),
        Err(Error::MinimumSize)
    );
    assert_eq!(
        placement.propose(Mode::Maximized, Coverage { width: 0, ..work }, (90, 32)),
        Err(Error::WorkArea)
    );
    assert_eq!(
        placement.propose(
            Mode::Maximized,
            Coverage {
                x: u32::MAX,
                ..work
            },
            (90, 32)
        ),
        Err(Error::WorkArea)
    );
    assert_eq!(placement.bounds(), original);
}

#[test]
fn reflow_accepts_exact_client_dimensions_and_leaves_failed_snap_unchanged() {
    use crate::{Layout, PixelFormat, window_stack::WindowStack};

    let initial = Coverage {
        x: 10,
        y: 36,
        width: 320,
        height: 200,
    };
    let changed = Coverage {
        x: 23,
        y: 42,
        width: 401,
        height: 250,
    };
    let original = rect(70, 60, 240, 180);
    let placement = Placement::new(original).unwrap();
    let limits = ResizeLimits::new((150, 100), (201, 250)).unwrap();
    let current = placement
        .propose_with_limits(Mode::SnapRight, initial, limits)
        .unwrap();
    let rebuilt = current
        .propose_with_limits(current.mode(), changed, limits)
        .unwrap();
    assert_eq!(rebuilt.bounds(), rect(223, 42, 201, 250));

    assert_eq!(
        rebuilt.propose_with_limits(
            rebuilt.mode(),
            Coverage {
                width: 403,
                ..changed
            },
            limits
        ),
        Err(Error::MaximumSize)
    );
    assert_eq!(
        rebuilt.propose_with_limits(
            rebuilt.mode(),
            Coverage {
                width: 297,
                ..changed
            },
            limits
        ),
        Err(Error::MinimumSize)
    );
    assert_eq!(
        rebuilt.propose_with_limits(Mode::Maximized, changed, limits),
        Err(Error::MaximumSize)
    );
    assert_eq!(rebuilt.bounds(), rect(223, 42, 201, 250));
    assert_eq!(current.bounds(), rect(170, 36, 160, 200));

    let mut stack = WindowStack::new(Layout::new(640, 480, 2560, PixelFormat::Rgba8888).unwrap());
    let client = stack.connect_client().unwrap();
    let id = stack.insert_owned(client, current.bounds()).unwrap();
    let bounds = rebuilt.bounds();
    let ticket = stack
        .request_resize(client, id, (bounds.width, bounds.height), limits)
        .unwrap();
    assert_eq!(ticket.dimensions(), (201, 250));
    assert_eq!(stack.windows()[0].bounds, current.bounds());
}

#[test]
fn constrained_floating_restore_keeps_the_saved_bounds_for_relaxed_limits() {
    let original = rect(230, 92, 420, 290);
    let initial_area = Coverage {
        x: 0,
        y: 36,
        width: 900,
        height: 550,
    };
    let changed = Coverage {
        x: 150,
        y: 36,
        width: 320,
        height: 180,
    };
    let broad = ResizeLimits::new((96, 64), (1000, 800)).unwrap();
    let narrow = ResizeLimits::new((96, 64), (260, 145)).unwrap();
    let expanded = Placement::new(original)
        .unwrap()
        .propose_with_limits(Mode::Maximized, initial_area, broad)
        .unwrap();
    let clipped = expanded
        .propose_with_limits(Mode::Floating, changed, narrow)
        .unwrap();
    assert_eq!(clipped.bounds(), rect(210, 71, 260, 145));
    assert_eq!(
        clipped
            .propose_with_limits(clipped.mode(), initial_area, broad)
            .unwrap()
            .bounds(),
        original
    );
}
