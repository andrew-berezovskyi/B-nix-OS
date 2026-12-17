use super::*;
use crate::{launcher, scale::Extent, shell_layout::Items};

fn app(id: u64) -> AppId {
    AppId::new(id).unwrap()
}

fn layout(width: u32, apps: u8, menu_items: u8) -> ShellLayout {
    ShellLayout::new(
        Extent { width, height: 200 },
        Items {
            apps,
            open_menu_items: menu_items,
            ..Items::default()
        },
    )
    .unwrap()
}

#[test]
fn dock_groups_running_observations_without_changing_pinned_order() {
    let mut dock = Dock::new();
    assert!(dock.is_empty());
    assert_eq!(dock.visible(&layout(400, 4, 0)).len(), 0);
    assert_eq!(AppId::new(0), Err(launcher::Error::InvalidId));
    dock.reconcile(
        &[app(20), app(10)],
        &[app(40), app(20), app(30), app(40), app(20), app(40)],
    )
    .unwrap();
    let shell = layout(400, dock.len(), 0);
    assert!(dock.pinned_ids().eq([app(20), app(10)]));
    assert!(
        dock.visible(&shell)
            .map(|entry| (entry.app, entry.pinned, entry.running_windows))
            .eq([
                (app(20), true, 2),
                (app(10), true, 0),
                (app(40), false, 3),
                (app(30), false, 1),
            ])
    );
    dock.reconcile(&[app(20), app(10)], &[app(30), app(20), app(40)])
        .unwrap();
    assert!(
        dock.visible(&shell)
            .map(|entry| entry.app)
            .eq([app(20), app(10), app(30), app(40)])
    );
    dock.reconcile(&[], &[]).unwrap();
    assert!(dock.is_empty());
}

#[test]
fn moving_pins_preserves_their_app_and_window_counts() {
    let mut dock = Dock::new();
    dock.reconcile(&[app(1), app(2), app(3)], &[app(2), app(4), app(2), app(5)])
        .unwrap();
    dock.move_pin(app(3), 0).unwrap();
    dock.move_pin(app(1), 2).unwrap();
    dock.move_pin(app(2), 1).unwrap();
    assert_eq!(dock.move_pin(app(4), 0), Err(Error::UnknownPin));
    assert_eq!(dock.move_pin(app(2), 3), Err(Error::PinIndex));
    assert!(dock.pinned_ids().eq([app(3), app(2), app(1)]));
    assert!(
        dock.visible(&layout(400, dock.len(), 0))
            .map(|entry| (entry.app, entry.running_windows))
            .eq([
                (app(3), 0),
                (app(2), 2),
                (app(1), 0),
                (app(4), 1),
                (app(5), 1),
            ])
    );
}

#[test]
fn snapshots_are_atomic_at_duplicate_and_capacity_limits() {
    let mut dock = Dock::new();
    let pins: [AppId; CAPACITY] = core::array::from_fn(|index| app(index as u64 + 1));
    dock.reconcile(&pins, &[app(1); MAX_WINDOWS]).unwrap();
    let shell = layout(2048, dock.len(), 0);
    assert_eq!(dock.visible(&shell).len(), CAPACITY);
    assert_eq!(
        dock.visible(&shell).next().unwrap().running_windows,
        MAX_WINDOWS
    );

    assert_eq!(
        dock.reconcile(&pins, &[app(CAPACITY as u64 + 1)]),
        Err(Error::Capacity)
    );
    assert_eq!(
        dock.reconcile(&[app(1); CAPACITY + 1], &[]),
        Err(Error::TooManyPins)
    );
    assert_eq!(
        dock.reconcile(&[], &[app(1); MAX_WINDOWS + 1]),
        Err(Error::TooManyWindows)
    );
    assert_eq!(
        dock.reconcile(&[app(2), app(2)], &[]),
        Err(Error::DuplicatePin)
    );
    assert!(dock.pinned_ids().eq(pins));
    assert_eq!(
        dock.visible(&shell).next().unwrap().running_windows,
        MAX_WINDOWS
    );
    assert_eq!(dock.len(), MAX_APPS);
}

#[test]
fn hit_uses_the_current_visible_prefix_and_shell_occlusion() {
    let mut dock = Dock::new();
    dock.reconcile(&[app(11), app(12), app(13)], &[app(14)])
        .unwrap();
    let narrow = layout(120, dock.len(), 0);
    assert_eq!(narrow.visible_apps(), 2);
    assert!(
        dock.visible(&narrow)
            .map(|entry| entry.app)
            .eq([app(11), app(12)])
    );
    let hit = |shell: &ShellLayout, index| {
        let slot = shell.dock_app(index).unwrap();
        Point {
            x: slot.x,
            y: slot.y,
        }
    };
    assert_eq!(
        dock.hit_test(&narrow, hit(&narrow, 1)).unwrap().app,
        app(12)
    );
    assert!(narrow.dock_app(2).is_none());
    let left = narrow.dock_app(0).unwrap();
    assert_eq!(
        dock.hit_test(
            &narrow,
            Point {
                x: left.x + left.width,
                y: left.y
            }
        ),
        None
    );

    let older = layout(400, dock.len(), 0);
    dock.reconcile(&[app(11)], &[]).unwrap();
    assert_eq!(dock.hit_test(&older, hit(&older, 3)), None);
    let popup = layout(120, 1, 5);
    assert_eq!(dock.hit_test(&popup, hit(&popup, 0)), None);
}
