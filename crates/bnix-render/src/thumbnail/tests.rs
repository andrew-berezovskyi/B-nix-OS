use super::*;
use crate::{Layout, PixelFormat};

const BACKGROUND: [u8; 3] = [20, 40, 60];
const BACKGROUND_BGRA: [u8; 4] = [60, 40, 20, 255];
const VIEWPORT: Rect = Rect {
    x: 0,
    y: 0,
    width: 6,
    height: 4,
};

fn setup() -> (Workspaces, WindowStack, WindowId) {
    let mut workspaces = Workspaces::new();
    let mut stack = WindowStack::new(Layout::new(6, 4, 25, PixelFormat::Bgra8888).unwrap());
    let id = stack
        .insert(Rect {
            x: 0,
            y: 0,
            width: 4,
            height: 2,
        })
        .unwrap();
    workspaces.track(&stack, id, workspaces.active()).unwrap();
    (workspaces, stack, id)
}

fn frame(bytes: &[u8]) -> Surface<'_> {
    Surface::new(Layout::new(4, 2, 17, PixelFormat::Rgba8888).unwrap(), bytes).unwrap()
}

#[test]
fn real_premultiplied_pixels_fit_and_composite_with_channel_conversion() {
    let (workspaces, stack, id) = setup();
    let bounds = Rect {
        x: 1,
        y: 0,
        width: 2,
        height: 3,
    };
    let tile = Tile::new(workspaces.active(), id, bounds, BACKGROUND).unwrap();
    let layout = Layout::new(6, 4, 25, PixelFormat::Bgra8888).unwrap();
    let mut bytes = [0; 33];
    bytes[..4].copy_from_slice(&[64, 20, 30, 128]);
    bytes[4..8].copy_from_slice(&[90, 80, 70, 255]);
    bytes[8..12].copy_from_slice(&[5, 10, 20, 255]);
    bytes[16] = 0xaa;

    let mut actual = [0x5a; 102];
    let result = tile
        .paint(
            &mut SurfaceMut::new(layout, &mut actual[1..]).unwrap(),
            &workspaces,
            &stack,
            Access::Allowed,
            VIEWPORT,
            |requested| {
                assert_eq!(requested, id);
                Some(frame(&bytes))
            },
        )
        .unwrap();
    assert_eq!(
        result,
        Paint {
            damage: Coverage {
                x: 1,
                y: 0,
                width: 2,
                height: 3
            },
            has_frame: true
        }
    );

    let mut expected = [0x5a; 102];
    for y in 0..3 {
        for x in 1..3 {
            let offset = 1 + y * 25 + x * 4;
            expected[offset..offset + 4].copy_from_slice(&BACKGROUND_BGRA);
        }
    }
    expected[30..34].copy_from_slice(&[60, 40, 74, 255]);
    expected[34..38].copy_from_slice(&[20, 10, 5, 255]);
    assert_eq!(actual, expected);
}

#[test]
fn lock_private_wrong_workspace_and_hidden_windows_clear_previews_before_lookup() {
    let (mut workspaces, mut stack, id) = setup();
    let different_workspace = workspaces.create().unwrap();
    let tile = Tile::new(workspaces.active(), id, VIEWPORT, BACKGROUND).unwrap();
    let different = Tile::new(different_workspace, id, VIEWPORT, BACKGROUND).unwrap();
    let (foreign_workspaces, foreign_stack, foreign_id) = setup();
    assert_eq!(foreign_id, id);
    let layout = Layout::new(6, 4, 25, PixelFormat::Bgra8888).unwrap();
    let mut bytes = [0xff; 100];

    for (requested, access, workspaces, stack) in [
        (tile, Access::Locked, &workspaces, &stack),
        (
            tile,
            Access::PrivateOrForeign,
            &foreign_workspaces,
            &foreign_stack,
        ),
        (different, Access::Allowed, &workspaces, &stack),
    ] {
        let result = requested
            .paint(
                &mut SurfaceMut::new(layout, &mut bytes).unwrap(),
                workspaces,
                stack,
                access,
                VIEWPORT,
                |_| panic!("unauthorized frame lookup"),
            )
            .unwrap();
        assert!(!result.has_frame);
        assert_eq!(&bytes[..4], &BACKGROUND_BGRA);
    }

    stack.set_visible(id, false).unwrap();
    let result = tile
        .paint(
            &mut SurfaceMut::new(layout, &mut bytes).unwrap(),
            &workspaces,
            &stack,
            Access::Allowed,
            VIEWPORT,
            |_| panic!("hidden frame lookup"),
        )
        .unwrap();
    assert!(!result.has_frame);
}

#[test]
fn missing_mismatched_and_closed_frames_erase_previous_thumbnail_pixels() {
    let (workspaces, mut stack, id) = setup();
    let tile = Tile::new(workspaces.active(), id, VIEWPORT, BACKGROUND).unwrap();
    let layout = Layout::new(6, 4, 25, PixelFormat::Bgra8888).unwrap();
    let other = Layout::new(1, 1, 4, PixelFormat::Rgba8888).unwrap();
    let mut output = [0xaf; 100];
    let original = [255; 33];
    for candidate in [None, Some(Surface::new(other, &[1, 2, 3, 255]).unwrap())] {
        let mut target = SurfaceMut::new(layout, &mut output).unwrap();
        assert!(
            tile.paint(
                &mut target,
                &workspaces,
                &stack,
                Access::Allowed,
                VIEWPORT,
                |_| Some(frame(&original))
            )
            .unwrap()
            .has_frame
        );
        assert_eq!(&target.bytes[29..33], &[255; 4]);

        let result = tile
            .paint(
                &mut target,
                &workspaces,
                &stack,
                Access::Allowed,
                VIEWPORT,
                |_| candidate,
            )
            .unwrap();
        assert!(!result.has_frame);
        assert_eq!(&target.bytes[29..33], &BACKGROUND_BGRA);
    }
    stack.close(id).unwrap();
    let replacement = stack
        .insert(Rect {
            x: 0,
            y: 0,
            width: 4,
            height: 2,
        })
        .unwrap();
    assert_ne!(id, replacement);
    let result = tile
        .paint(
            &mut SurfaceMut::new(layout, &mut output).unwrap(),
            &workspaces,
            &stack,
            Access::Allowed,
            VIEWPORT,
            |_| panic!("closed frame lookup"),
        )
        .unwrap();
    assert!(!result.has_frame);
}

#[test]
fn clipping_and_tile_preflight_avoid_unnecessary_lookup() {
    let (workspaces, stack, id) = setup();
    assert!(matches!(
        Tile::new(
            workspaces.active(),
            id,
            Rect {
                width: MAX_TILE_EDGE + 1,
                ..VIEWPORT
            },
            BACKGROUND
        ),
        Err(Error::Extent)
    ));
    assert!(matches!(
        Tile::new(
            workspaces.active(),
            id,
            Rect {
                x: i32::MAX,
                ..VIEWPORT
            },
            BACKGROUND
        ),
        Err(Error::Coordinate)
    ));
    let layout = Layout::new(6, 4, 25, PixelFormat::Bgra8888).unwrap();
    let mut bytes = [0x5a; 100];
    let tile = Tile::new(workspaces.active(), id, VIEWPORT, BACKGROUND).unwrap();
    let border = Rect {
        x: 0,
        y: 0,
        width: 6,
        height: 1,
    };
    let mut target = SurfaceMut::new(layout, &mut bytes).unwrap();
    assert!(
        tile.paint(
            &mut target,
            &workspaces,
            &stack,
            Access::Allowed,
            Rect { x: 6, ..VIEWPORT },
            |_| panic!("off-screen frame lookup"),
        )
        .is_none()
    );
    assert!(
        !tile
            .paint(
                &mut target,
                &workspaces,
                &stack,
                Access::Allowed,
                border,
                |_| panic!("letterbox frame lookup"),
            )
            .unwrap()
            .has_frame
    );
    assert_eq!(&bytes[..4], &BACKGROUND_BGRA);
    assert_eq!(&bytes[24..], &[0x5a; 76]);
}
