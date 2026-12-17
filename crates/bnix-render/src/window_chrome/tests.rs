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
