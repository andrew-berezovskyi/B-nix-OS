use super::*;
use crate::{
    Rect,
    scale::{OutputScale, Scale},
};

fn extent(width: u32, height: u32) -> Extent {
    Extent { width, height }
}

fn point(x: u32, y: u32) -> Point {
    Point { x, y }
}

#[test]
fn panel_right_aligns_live_items_and_reserves_the_dock_work_area() {
    let items = Items {
        apps: 3,
        status: 2,
        active_label_width: 120,
        clock_width: 65,
        open_menu_items: 0,
    };
    let shell = ShellLayout::new(extent(640, 480), items).unwrap();
    assert_eq!(shell.panel(), region(0, 0, 640, 36));
    assert_eq!(shell.system_menu(), region(0, 0, 36, 36));
    assert_eq!(shell.active_app(), Some(region(36, 0, 120, 36)));
    assert_eq!(shell.status_item(0), Some(region(511, 0, 32, 36)));
    assert_eq!(shell.status_item(1), Some(region(543, 0, 32, 36)));
    assert_eq!(shell.clock(), Some(region(575, 0, 65, 36)));
    assert_eq!(shell.dock(), Some(region(246, 420, 148, 52)));
    assert_eq!(shell.workspace(), region(0, 36, 640, 384));
    assert_eq!(shell.dock_app(0), Some(region(250, 424, 44, 44)));
    assert_eq!(shell.dock_app(3), None);
    assert_eq!(shell.hit_test(point(35, 35)), Some(Hit::SystemMenu));
    assert_eq!(shell.hit_test(point(36, 35)), Some(Hit::ActiveApp));
    assert_eq!(shell.hit_test(point(543, 0)), Some(Hit::Status(1)));
    assert_eq!(shell.hit_test(point(575, 0)), Some(Hit::Clock));
    assert_eq!(shell.hit_test(point(250, 424)), Some(Hit::DockApp(0)));
    assert_eq!(shell.hit_test(point(294, 424)), Some(Hit::Chrome));
    assert_eq!(shell.hit_test(point(298, 424)), Some(Hit::DockApp(1)));
    assert_eq!(shell.hit_test(point(640, 424)), None);
}

#[test]
fn menu_overlay_wins_over_dock_and_workspace_hits() {
    let closed = Items {
        apps: 2,
        ..Items::default()
    };
    let open = Items {
        open_menu_items: 8,
        ..closed
    };
    let shell = ShellLayout::new(extent(160, 220), open).unwrap();
    assert_eq!(shell.visible_menu_items(), 5);
    assert_eq!(shell.popup(), Some(region(0, 36, 160, 160)));
    assert_eq!(shell.menu_item(4), Some(region(0, 164, 160, 32)));
    assert_eq!(shell.menu_item(5), None);
    assert_eq!(shell.hit_test(point(35, 168)), Some(Hit::MenuItem(4)));
    assert_eq!(shell.hit_test(point(10, 39)), Some(Hit::MenuItem(0)));
    assert_eq!(shell.hit_test(point(35, 196)), Some(Hit::DockApp(0)));
    let closed = ShellLayout::new(extent(160, 220), closed).unwrap();
    assert_eq!(closed.hit_test(point(35, 168)), Some(Hit::DockApp(0)));
    assert_eq!(closed.hit_test(point(10, 39)), Some(Hit::Workspace));
    assert_eq!(closed.workspace(), shell.workspace());
}

#[test]
fn narrow_output_clips_visible_counts_without_inventing_chrome() {
    let items = Items {
        apps: MAX_APPS,
        status: MAX_STATUS_ITEMS,
        active_label_width: u32::MAX,
        clock_width: 30,
        open_menu_items: MAX_MENU_ITEMS,
    };
    let shell = ShellLayout::new(extent(75, 110), items).unwrap();
    assert_eq!(shell.visible_apps(), 1);
    assert_eq!(shell.visible_status_items(), 0);
    assert_eq!(shell.visible_menu_items(), 2);
    assert_eq!(shell.active_app(), Some(region(36, 0, 9, 36)));
    assert_eq!(shell.status_item(0), None);
    assert_eq!(shell.clock(), Some(region(45, 0, 30, 36)));
    assert_eq!(shell.dock(), Some(region(11, 50, 52, 52)));
    assert_eq!(shell.dock_app(1), None);
    let tiny = ShellLayout::new(extent(36, 38), items).unwrap();
    assert_eq!(tiny.dock(), None);
    assert_eq!(tiny.clock(), None);
    assert_eq!(tiny.popup(), None);
    assert_eq!(tiny.workspace(), region(0, 36, 36, 2));
    let empty = ShellLayout::new(extent(640, 480), Items::default()).unwrap();
    assert_eq!(empty.dock(), None);
    assert_eq!(empty.hit_test(point(600, 12)), Some(Hit::Chrome));
    assert!(matches!(
        ShellLayout::new(extent(35, 39), items),
        Err(LayoutError::Output)
    ));
    assert!(matches!(
        ShellLayout::new(
            extent(75, 110),
            Items {
                apps: MAX_APPS + 1,
                ..items
            }
        ),
        Err(LayoutError::Items)
    ));
}

#[test]
fn output_local_scale_drives_the_same_logical_menu_hit() {
    let a = OutputScale::new(extent(1280, 720), Scale::P100).unwrap();
    let b = OutputScale::new(extent(1920, 1080), Scale::P150).unwrap();
    let items = Items {
        apps: 4,
        ..Items::default()
    };
    let first = ShellLayout::new(a.logical_extent(), items).unwrap();
    let second = ShellLayout::new(b.logical_extent(), items).unwrap();
    assert_eq!(first.workspace(), second.workspace());
    assert_eq!(
        first.hit_test(a.logical_point(point(24, 16)).unwrap()),
        Some(Hit::SystemMenu)
    );
    assert_eq!(
        second.hit_test(b.logical_point(point(36, 24)).unwrap()),
        Some(Hit::SystemMenu)
    );
    let menu = second.system_menu();
    assert_eq!(
        b.physical_damage(Rect {
            x: menu.x as i32,
            y: menu.y as i32,
            width: menu.width,
            height: menu.height
        }),
        Some(region(0, 0, 54, 54))
    );
    assert_eq!(
        second.hit_test(b.logical_point(point(54, 24)).unwrap()),
        Some(Hit::Chrome)
    );
}
