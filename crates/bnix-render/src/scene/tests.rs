use super::*;
use crate::{PixelFormat, presentation::OutputFormat};

const WIDTH: u32 = 6;
const HEIGHT: u32 = 4;
const SCRATCH_PITCH: usize = 25;
const OUTPUT_PITCH: usize = 27;
const BASE: [u8; 16] = [
    8, 4, 2, 255, 32, 16, 8, 255, 64, 24, 12, 255, 96, 48, 24, 255,
];
const TOP: [u8; 16] = [20, 12, 0, 128, 44, 64, 28, 255, 0, 0, 0, 0, 10, 20, 25, 128];
const BG: [u8; 3] = [12, 24, 36];

fn bounds(x: i32, y: i32) -> Rect {
    Rect {
        x,
        y,
        width: 2,
        height: 2,
    }
}

fn frame(bytes: &[u8]) -> Surface<'_> {
    let layout = Layout::new(2, 2, 8, PixelFormat::Rgba8888).unwrap();
    Surface::new(layout, bytes).unwrap()
}

fn scratch_layout() -> Layout {
    Layout::new(WIDTH, HEIGHT, SCRATCH_PITCH, PixelFormat::Bgra8888).unwrap()
}

fn format() -> OutputFormat {
    OutputFormat::rgb(16, 8, 0).unwrap()
}

fn repaint(
    scene: &mut Scene,
    layers: &[Layer<'_>],
    scratch: &mut [u8],
    target: &mut [u8],
) -> Result<(), SceneError> {
    let mut scratch = SurfaceMut::new(scratch_layout(), scratch).unwrap();
    let mut output = OutputBuffer::new(WIDTH, HEIGHT, OUTPUT_PITCH, format(), target).unwrap();
    scene.repaint(layers, &mut scratch, &mut output)
}

#[test]
fn backdrop_is_below_windows_and_wrong_extent_keeps_damage() {
    let backdrop_layout =
        Layout::new(WIDTH, HEIGHT, WIDTH as usize * 4, PixelFormat::Rgba8888).unwrap();
    let pixels = [30, 50, 70, 255].repeat((WIDTH * HEIGHT) as usize);
    let mut scene = Scene::new(scratch_layout(), BG).unwrap();
    let window = scene.windows().insert(bounds(1, 1)).unwrap();
    let layers = [Layer {
        window,
        surface: frame(&BASE),
    }];
    let mut scratch = [0; SCRATCH_PITCH * HEIGHT as usize];
    let mut output = [0x5a; OUTPUT_PITCH * HEIGHT as usize];
    let mut scratch = SurfaceMut::new(scratch_layout(), &mut scratch).unwrap();
    let mut target = OutputBuffer::new(WIDTH, HEIGHT, OUTPUT_PITCH, format(), &mut output).unwrap();
    assert_eq!(
        scene.repaint_with_backdrop(
            &layers,
            None,
            &[],
            Some(frame(&TOP)),
            &mut scratch,
            &mut target
        ),
        Err(SceneError::OutputGeometry)
    );
    assert!(!scene.windows().damage().is_empty());
    let backdrop = Surface::new(backdrop_layout, &pixels).unwrap();
    scene
        .repaint_with_backdrop(
            &layers,
            None,
            &[],
            Some(backdrop),
            &mut scratch,
            &mut target,
        )
        .unwrap();
    assert_eq!(&output[..4], &[70, 50, 30, 0]);
    assert_eq!(&output[OUTPUT_PITCH + 4..OUTPUT_PITCH + 8], &[2, 4, 8, 0]);
    let mut translucent = pixels;
    translucent[..4].copy_from_slice(&[15, 25, 35, 128]);
    let backdrop = Surface::new(backdrop_layout, &translucent).unwrap();
    let mut target = OutputBuffer::new(WIDTH, HEIGHT, OUTPUT_PITCH, format(), &mut output).unwrap();
    scene.windows().invalidate_rect(bounds(0, 0));
    scene
        .repaint_with_backdrop(
            &layers,
            None,
            &[],
            Some(backdrop),
            &mut scratch,
            &mut target,
        )
        .unwrap();
    assert_eq!(&output[..4], &[53, 37, 21, 0]);
    assert_eq!(&output[4..8], &[70, 50, 30, 0]);
}

#[test]
fn opaque_seed_copies_only_the_verified_rectangle_and_preserves_padding() {
    let layout = Layout::new(2, 2, 9, PixelFormat::Rgba8888).unwrap();
    let damage = Coverage {
        x: 2,
        y: 1,
        width: 1,
        height: 2,
    };
    let source_bounds = bounds(1, 1);
    let origin = source_origin(source_bounds, damage).unwrap();
    assert_eq!(origin, (1, 0));
    assert_eq!(source_origin(bounds(0, 1), damage), None);
    assert_eq!(source_origin(bounds(i32::MIN, 1), damage), None);
    let mut pixels = [0; 17];
    pixels[4..8].copy_from_slice(&[31, 71, 93, 255]);
    pixels[13..17].copy_from_slice(&[90, 51, 13, 255]);
    for format in [PixelFormat::Rgba8888, PixelFormat::Bgra8888] {
        let mut target = [0xa5; SCRATCH_PITCH * HEIGHT as usize];
        let scratch_layout = Layout::new(WIDTH, HEIGHT, SCRATCH_PITCH, format).unwrap();
        let mut expected = target;
        let first = SCRATCH_PITCH + 8;
        expected[first..first + 4].copy_from_slice(&format.rgba([31, 71, 93, 255]));
        let second = first + SCRATCH_PITCH;
        expected[second..second + 4].copy_from_slice(&format.rgba([90, 51, 13, 255]));
        assert!(copy_opaque(
            &mut SurfaceMut::new(scratch_layout, &mut target).unwrap(),
            damage,
            Surface::new(layout, &pixels).unwrap(),
            origin,
        ));
        assert_eq!(target, expected);
        let mut translucent = pixels;
        translucent[16] = 254;
        target.fill(0x5a);
        assert!(!copy_opaque(
            &mut SurfaceMut::new(scratch_layout, &mut target).unwrap(),
            damage,
            Surface::new(layout, &translucent).unwrap(),
            origin,
        ));
        assert_eq!(target, [0x5a; SCRATCH_PITCH * HEIGHT as usize]);
    }
}

#[test]
fn opaque_middle_layer_culls_hidden_pixels_and_keeps_translucent_upper_order() {
    let mut scene = Scene::new(scratch_layout(), BG).unwrap();
    let middle_bounds = bounds(-1, 1);
    let upper_bounds = bounds(0, 0);
    let lower = scene.windows().insert(middle_bounds).unwrap();
    let middle = scene.windows().insert(middle_bounds).unwrap();
    let upper = scene.windows().insert(upper_bounds).unwrap();
    // Only the second column of the middle frame is on screen.
    const MIDDLE: [u8; 16] = [0, 0, 0, 0, 20, 80, 50, 255, 0, 0, 0, 0, 70, 21, 95, 255];
    const WITH_HOLE: [u8; 16] = [0, 0, 0, 0, 20, 80, 50, 255, 0, 0, 0, 0, 10, 11, 12, 64];
    const REPLACEMENT: [u8; 16] = [
        111, 120, 130, 255, 111, 120, 130, 255, 111, 120, 130, 255, 111, 120, 130, 255,
    ];
    let mut layers = [
        Layer {
            window: upper,
            surface: frame(&TOP),
        },
        Layer {
            window: lower,
            surface: frame(&BASE),
        },
        Layer {
            window: middle,
            surface: frame(&MIDDLE),
        },
    ];
    let mut scratch = [0xa5; SCRATCH_PITCH * HEIGHT as usize];
    let mut target = [0x5a; OUTPUT_PITCH * HEIGHT as usize];
    repaint(&mut scene, &layers, &mut scratch, &mut target).unwrap();
    let initial = reference(&[
        (middle_bounds, &BASE),
        (middle_bounds, &MIDDLE),
        (upper_bounds, &TOP),
    ]);
    assert_eq!(target, initial);

    scene.windows().invalidate(lower).unwrap();
    assert_eq!(
        scene.windows().damage(),
        &[Coverage {
            x: 0,
            y: 1,
            width: 1,
            height: 2
        }]
    );
    layers[1].surface = frame(&REPLACEMENT);
    repaint(&mut scene, &layers, &mut scratch, &mut target).unwrap();
    assert_eq!(target, initial);

    scene.windows().invalidate(middle).unwrap();
    layers[2].surface = frame(&WITH_HOLE);
    repaint(&mut scene, &layers, &mut scratch, &mut target).unwrap();
    assert_eq!(
        target,
        reference(&[
            (middle_bounds, &REPLACEMENT),
            (middle_bounds, &WITH_HOLE),
            (upper_bounds, &TOP)
        ])
    );
    assert!(scene.windows().damage().is_empty());
}

fn reference(layers: &[(Rect, &[u8])]) -> [u8; OUTPUT_PITCH * HEIGHT as usize] {
    let mut result = [0x5a; OUTPUT_PITCH * HEIGHT as usize];
    for y in 0..HEIGHT as i32 {
        for x in 0..WIDTH as i32 {
            let mut channels = BG;
            for &(bounds, pixels) in layers {
                let (u, v) = (x - bounds.x, y - bounds.y);
                if !(0..2).contains(&u) || !(0..2).contains(&v) {
                    continue;
                }
                let index = (v * 2 + u) as usize * 4;
                let alpha = f64::from(pixels[index + 3]) / 255.0;
                for (channel, destination) in channels.iter_mut().enumerate() {
                    let source = f64::from(pixels[index + channel]);
                    *destination = (source + f64::from(*destination) * (1.0 - alpha)).round() as u8;
                }
            }
            let start = y as usize * OUTPUT_PITCH + x as usize * 4;
            result[start..start + 4].copy_from_slice(&[channels[2], channels[1], channels[0], 0]);
        }
    }
    result
}

#[test]
fn dirty_scene_matches_full_reference_after_move_restack_and_removal() {
    let mut scene = Scene::new(scratch_layout(), BG).unwrap();
    let base = scene.windows().insert(bounds(1, 1)).unwrap();
    let top = scene.windows().insert(bounds(2, 1)).unwrap();
    let layers = [
        Layer {
            window: top,
            surface: frame(&TOP),
        },
        Layer {
            window: base,
            surface: frame(&BASE),
        },
    ];
    let mut scratch = [0xa5; SCRATCH_PITCH * HEIGHT as usize];
    let mut target = [0x5a; OUTPUT_PITCH * HEIGHT as usize];
    repaint(&mut scene, &layers, &mut scratch, &mut target).unwrap();
    assert_eq!(
        target,
        reference(&[(bounds(1, 1), &BASE), (bounds(2, 1), &TOP)])
    );

    scene.windows().move_to(top, 3, 2).unwrap();
    repaint(&mut scene, &layers, &mut scratch, &mut target).unwrap();
    assert_eq!(
        target,
        reference(&[(bounds(1, 1), &BASE), (bounds(3, 2), &TOP)])
    );

    scene.windows().move_to(top, 1, 2).unwrap();
    scene.windows().focus(base).unwrap();
    repaint(&mut scene, &layers, &mut scratch, &mut target).unwrap();
    assert_eq!(
        target,
        reference(&[(bounds(1, 2), &TOP), (bounds(1, 1), &BASE)])
    );

    scene.windows().close(base).unwrap();
    repaint(&mut scene, &layers[..1], &mut scratch, &mut target).unwrap();
    assert_eq!(target, reference(&[(bounds(1, 2), &TOP)]));
    assert!(scene.windows().damage().is_empty());
}

#[test]
fn failed_preflight_preserves_damage_and_output_until_successful_retry() {
    let mut scene = Scene::new(scratch_layout(), BG).unwrap();
    let key = scene.windows().insert(bounds(0, 0)).unwrap();
    let layer = Layer {
        window: key,
        surface: frame(&BASE),
    };
    let scratch_before = [0xa5; SCRATCH_PITCH * HEIGHT as usize];
    let before = [0x5a; OUTPUT_PITCH * HEIGHT as usize];
    let mut scratch = scratch_before;
    let mut target = before;
    assert_eq!(
        repaint(&mut scene, &[], &mut scratch, &mut target),
        Err(SceneError::MissingLayer(key))
    );
    let duplicate = [Layer { ..layer }, layer];
    assert_eq!(
        repaint(&mut scene, &duplicate, &mut scratch, &mut target),
        Err(SceneError::DuplicateLayer(key))
    );
    let short = Layout::new(1, 1, 4, PixelFormat::Rgba8888).unwrap();
    let bad = Layer {
        window: key,
        surface: Surface::new(short, &[0; 4]).unwrap(),
    };
    assert_eq!(
        repaint(&mut scene, &[bad], &mut scratch, &mut target),
        Err(SceneError::LayerGeometry(key))
    );

    let mut small = [0xe5; 4];
    let mut wrong = OutputBuffer::new(1, 1, 4, format(), &mut small).unwrap();
    let mut buffer = SurfaceMut::new(scratch_layout(), &mut scratch).unwrap();
    assert_eq!(
        scene.repaint(&duplicate[..1], &mut buffer, &mut wrong),
        Err(SceneError::OutputGeometry)
    );
    assert_eq!(scratch, scratch_before);
    assert_eq!(target, before);
    assert_eq!(small, [0xe5; 4]);
    assert_eq!(
        scene.windows().damage(),
        &[Coverage {
            x: 0,
            y: 0,
            width: WIDTH,
            height: HEIGHT
        }]
    );

    repaint(&mut scene, &duplicate[..1], &mut scratch, &mut target).unwrap();
    assert_eq!(target, reference(&[(bounds(0, 0), &BASE)]));
    assert!(scene.windows().damage().is_empty());
}

#[test]
fn explicit_invalidation_updates_window_content_and_background() {
    let mut scene = Scene::new(scratch_layout(), BG).unwrap();
    let key = scene.windows().insert(bounds(-1, 0)).unwrap();
    let mut scratch = [0xa5; SCRATCH_PITCH * HEIGHT as usize];
    let mut target = [0x5a; OUTPUT_PITCH * HEIGHT as usize];
    repaint(
        &mut scene,
        &[Layer {
            window: key,
            surface: frame(&BASE),
        }],
        &mut scratch,
        &mut target,
    )
    .unwrap();
    scene.windows().invalidate(key).unwrap();
    repaint(
        &mut scene,
        &[Layer {
            window: key,
            surface: frame(&TOP),
        }],
        &mut scratch,
        &mut target,
    )
    .unwrap();
    assert_eq!(target, reference(&[(bounds(-1, 0), &TOP)]));

    scene.windows().set_visible(key, false).unwrap();
    scene.set_background([0, 0, 0]);
    repaint(&mut scene, &[], &mut scratch, &mut target).unwrap();
    for row in target.chunks_exact(OUTPUT_PITCH) {
        assert_eq!(row[..24], [0; 24]);
        assert_eq!(row[24..], [0x5a; 3]);
    }
}

#[test]
fn cursor_hotspot_move_and_hide_match_the_full_odd_stride_reference() {
    let mut scene = Scene::new(scratch_layout(), BG).unwrap();
    let window = scene.windows().insert(bounds(1, 1)).unwrap();
    let layers = [Layer {
        window,
        surface: frame(&BASE),
    }];
    let cursor_layout = Layout::new(2, 2, 9, PixelFormat::Rgba8888).unwrap();
    let mut cursor_pixels = [0x5a; 17];
    cursor_pixels[..8].copy_from_slice(&TOP[..8]);
    cursor_pixels[9..17].copy_from_slice(&TOP[8..]);
    let bitmap = Surface::new(cursor_layout, &cursor_pixels).unwrap();
    let mut scratch = [0xa5; SCRATCH_PITCH * HEIGHT as usize];
    let mut target = [0x5a; OUTPUT_PITCH * HEIGHT as usize];

    let paint = |scene: &mut Scene, cursor, scratch: &mut [u8], target: &mut [u8]| {
        let mut scratch = SurfaceMut::new(scratch_layout(), scratch).unwrap();
        let mut output = OutputBuffer::new(WIDTH, HEIGHT, OUTPUT_PITCH, format(), target).unwrap();
        scene.repaint_with_cursor(&layers, cursor, &mut scratch, &mut output)
    };

    scene.set_cursor(Some(Cursor::new((1, 1), (1, 1), (2, 2)).unwrap()));
    paint(&mut scene, Some(bitmap), &mut scratch, &mut target).unwrap();
    assert_eq!(
        target,
        reference(&[(bounds(1, 1), &BASE), (bounds(0, 0), &TOP)])
    );
    assert_eq!(scene.windows().hit_test(0, 0), None);
    assert_eq!(scene.windows().hit_test(1, 1), Some(window));

    scene.set_cursor(Some(Cursor::new((6, 4), (1, 1), (2, 2)).unwrap()));
    assert_eq!(
        scene.windows().damage(),
        &[
            Coverage {
                x: 0,
                y: 0,
                width: 2,
                height: 2
            },
            Coverage {
                x: 5,
                y: 3,
                width: 1,
                height: 1
            },
        ]
    );
    let pending = target;
    let scratch_before = scratch;
    let wrong = Surface::new(
        Layout::new(1, 1, 4, PixelFormat::Rgba8888).unwrap(),
        &[0; 4],
    )
    .unwrap();
    assert_eq!(
        paint(&mut scene, None, &mut scratch, &mut target),
        Err(SceneError::CursorFrame)
    );
    assert_eq!(
        paint(&mut scene, Some(wrong), &mut scratch, &mut target),
        Err(SceneError::CursorFrame)
    );
    assert_eq!(target, pending);
    assert_eq!(scratch, scratch_before);
    assert_eq!(scene.windows().damage().len(), 2);

    paint(&mut scene, Some(bitmap), &mut scratch, &mut target).unwrap();
    assert_eq!(
        target,
        reference(&[(bounds(1, 1), &BASE), (bounds(5, 3), &TOP)])
    );
    scene.set_cursor(None);
    paint(&mut scene, None, &mut scratch, &mut target).unwrap();
    assert_eq!(target, reference(&[(bounds(1, 1), &BASE)]));
    assert!(scene.windows().damage().is_empty());
}

#[test]
fn cursor_rejects_invalid_geometry_and_handles_negative_origins() {
    assert_eq!(Cursor::new((0, 0), (0, 0), (0, 1)), Err(CursorError::Size));
    assert_eq!(
        Cursor::new((0, 0), (0, 0), (1, MAX_CURSOR_EDGE + 1)),
        Err(CursorError::Size)
    );
    assert_eq!(
        Cursor::new((0, 0), (2, 0), (2, 2)),
        Err(CursorError::Hotspot)
    );
    assert_eq!(
        Cursor::new((i32::MIN, 0), (1, 0), (2, 2)),
        Err(CursorError::Coordinate)
    );
    assert_eq!(
        Cursor::new((0, 0), (1, 1), (2, 2)).unwrap().bounds,
        bounds(-1, -1)
    );
}

#[test]
fn disconnect_repaints_the_exposed_pixels_of_the_surviving_scene() {
    let mut scene = Scene::new(scratch_layout(), BG).unwrap();
    let surviving = scene.windows().connect_client().unwrap();
    let departing = scene.windows().connect_client().unwrap();
    let back_bounds = bounds(1, 0);
    let departing_bounds = bounds(2, 1);
    let front_bounds = bounds(3, 1);
    let back = scene
        .windows()
        .insert_owned(surviving, back_bounds)
        .unwrap();
    let obscuring = scene
        .windows()
        .insert_owned(departing, departing_bounds)
        .unwrap();
    let front = scene
        .windows()
        .insert_owned(surviving, front_bounds)
        .unwrap();
    let layers = [
        Layer {
            window: front,
            surface: frame(&TOP),
        },
        Layer {
            window: back,
            surface: frame(&BASE),
        },
        Layer {
            window: obscuring,
            surface: frame(&TOP),
        },
    ];
    let mut scratch = [0xa5; SCRATCH_PITCH * HEIGHT as usize];
    let mut target = [0x5a; OUTPUT_PITCH * HEIGHT as usize];
    repaint(&mut scene, &layers, &mut scratch, &mut target).unwrap();
    assert_eq!(
        target,
        reference(&[
            (back_bounds, &BASE),
            (departing_bounds, &TOP),
            (front_bounds, &TOP)
        ])
    );

    assert_eq!(scene.windows().disconnect_client(departing), Ok(1));
    assert_eq!(
        scene.windows().damage(),
        &[Coverage {
            x: 2,
            y: 1,
            width: 2,
            height: 2
        }]
    );
    repaint(&mut scene, &layers[..2], &mut scratch, &mut target).unwrap();
    assert_eq!(
        target,
        reference(&[(back_bounds, &BASE), (front_bounds, &TOP)])
    );
}

#[test]
fn old_scene_remains_renderable_until_a_replacement_resize_frame_arrives() {
    check_negotiated_geometry(None);
}

#[test]
fn placement_commit_repaints_exposure_and_the_relocated_frame() {
    check_negotiated_geometry(Some((4, 2)));
}

fn check_negotiated_geometry(origin: Option<(i32, i32)>) {
    use crate::window_stack::{ResizeLimits, StackError};

    let mut scene = Scene::new(scratch_layout(), BG).unwrap();
    let client = scene.windows().connect_client().unwrap();
    let window = scene.windows().insert_owned(client, bounds(1, 1)).unwrap();
    let old = frame(&BASE);
    let mut scratch = [0xa5; SCRATCH_PITCH * HEIGHT as usize];
    let mut target = [0x5a; OUTPUT_PITCH * HEIGHT as usize];
    repaint(
        &mut scene,
        &[Layer {
            window,
            surface: old,
        }],
        &mut scratch,
        &mut target,
    )
    .unwrap();
    let original = target;
    let limits = ResizeLimits::new((1, 1), (4, 4)).unwrap();
    let ticket = match origin {
        Some((x, y)) => scene.windows().request_placement(
            client,
            window,
            Rect {
                x,
                y,
                width: 1,
                height: 1,
            },
            limits,
        ),
        None => scene
            .windows()
            .request_resize(client, window, (1, 1), limits),
    }
    .unwrap();
    assert_eq!(
        scene.windows().commit_resize(client, ticket, &old),
        Err(StackError::ResizeFrame)
    );
    repaint(
        &mut scene,
        &[Layer {
            window,
            surface: old,
        }],
        &mut scratch,
        &mut target,
    )
    .unwrap();
    assert_eq!(target, original);

    let replacement = Surface::new(
        Layout::new(1, 1, 4, PixelFormat::Rgba8888).unwrap(),
        &[9, 30, 84, 255],
    )
    .unwrap();
    scene
        .windows()
        .commit_resize(client, ticket, &replacement)
        .unwrap();
    repaint(
        &mut scene,
        &[Layer {
            window,
            surface: replacement,
        }],
        &mut scratch,
        &mut target,
    )
    .unwrap();
    let mut expected = reference(&[]);
    let (x, y) = origin.unwrap_or((1, 1));
    let start = y as usize * OUTPUT_PITCH + x as usize * 4;
    expected[start..start + 4].copy_from_slice(&[84, 30, 9, 0]);
    assert_eq!(target, expected);
}

#[test]
fn shell_repaint_preserves_damage_boundaries_and_menu_occludes_dock_art() {
    use super::shell::{Art, Palette, Selection, Shell};
    use crate::{
        scale::Extent,
        shell_layout::{Hit, Items, ShellLayout},
    };

    const WIDTH: u32 = 128;
    const HEIGHT: u32 = 132;
    const PITCH: usize = WIDTH as usize * 4 + 1;
    const BYTES: usize = PITCH * HEIGHT as usize;
    let layout = Layout::new(WIDTH, HEIGHT, PITCH, PixelFormat::Rgba8888).unwrap();
    let mut scene = Scene::new(layout, [1, 2, 3]).unwrap();
    let under_panel = scene.windows().insert(bounds(14, 4)).unwrap();
    let windows = [Layer {
        window: under_panel,
        surface: frame(&BASE),
    }];
    let mut scratch = [0xa5; BYTES];
    let mut target = [0x5a; BYTES];
    let palette = Palette {
        panel: [4, 5, 6],
        dock: [7, 8, 9],
        menu: [10, 11, 12],
        selected: [13, 14, 15],
    };
    let extent = Extent {
        width: WIDTH,
        height: HEIGHT,
    };
    let items = Items {
        apps: 1,
        status: 1,
        clock_width: 20,
        ..Items::default()
    };
    let closed = ShellLayout::new(extent, items).unwrap();
    let selection = Selection {
        app: Some(0),
        ..Selection::default()
    };
    let icon_layout = Layout::new(1, 1, 4, PixelFormat::Rgba8888).unwrap();
    let app = Surface::new(icon_layout, &[20, 21, 22, 255]).unwrap();
    let status = Surface::new(icon_layout, &[0, 0, 32, 128]).unwrap();
    let artwork = [
        Art {
            slot: Hit::DockApp(0),
            frame: app,
        },
        Art {
            slot: Hit::Status(0),
            frame: status,
        },
    ];
    scene
        .set_shell(Some(Shell::new(closed, palette, selection).unwrap()))
        .unwrap();

    let paint = |scene: &mut Scene, target: &mut [u8], scratch: &mut [u8]| {
        let mut output = OutputBuffer::new(WIDTH, HEIGHT, PITCH, format(), target).unwrap();
        let mut scratch = SurfaceMut::new(layout, scratch).unwrap();
        scene
            .repaint_with_shell(&windows, None, &artwork, &mut scratch, &mut output)
            .unwrap();
    };
    let at = |x: usize, y: usize| y * PITCH + x * 4;
    let pixel =
        |target: &[u8], x, y| -> [u8; 4] { target[at(x, y)..at(x, y) + 4].try_into().unwrap() };
    paint(&mut scene, &mut target, &mut scratch);
    assert_eq!(pixel(&target, 15, 5), [6, 5, 4, 0]);
    assert_eq!(pixel(&target, 91, 17), [35, 2, 2, 0]);
    assert_eq!(pixel(&target, 39, 75), [9, 8, 7, 0]);
    assert_eq!(pixel(&target, 63, 96), [15, 14, 13, 0]);
    assert_eq!(pixel(&target, 63, 97), [22, 21, 20, 0]);

    let untouched = at(120, 124);
    target[untouched..untouched + 4].fill(0xc3);
    let open = ShellLayout::new(
        extent,
        Items {
            open_menu_items: 2,
            ..items
        },
    )
    .unwrap();
    let selected_menu = Selection {
        menu: Some(1),
        ..selection
    };
    scene
        .set_shell(Some(Shell::new(open, palette, selected_menu).unwrap()))
        .unwrap();
    paint(&mut scene, &mut target, &mut scratch);
    assert_eq!(pixel(&target, 63, 97), [15, 14, 13, 0]);
    assert_eq!(pixel(&target, 0, 36), [12, 11, 10, 0]);
    assert_eq!(pixel(&target, 120, 124), [0xc3; 4]);
    assert!(target.chunks_exact(PITCH).all(|row| row[PITCH - 1] == 0x5a));

    let closed = ShellLayout::new(extent, items).unwrap();
    scene
        .set_shell(Some(Shell::new(closed, palette, selection).unwrap()))
        .unwrap();
    paint(&mut scene, &mut target, &mut scratch);
    assert_eq!(pixel(&target, 63, 97), [22, 21, 20, 0]);
    assert_eq!(pixel(&target, 0, 36), [3, 2, 1, 0]);
    scene.set_shell(None).unwrap();
    let mut output = OutputBuffer::new(WIDTH, HEIGHT, PITCH, format(), &mut target).unwrap();
    let mut scratch = SurfaceMut::new(layout, &mut scratch).unwrap();
    scene.repaint(&windows, &mut scratch, &mut output).unwrap();
    assert_eq!(pixel(&target, 14, 4), [2, 4, 8, 0]);
    assert_eq!(pixel(&target, 63, 97), [3, 2, 1, 0]);
}

#[test]
fn unavailable_oversized_and_duplicate_shell_art_fails_before_damage_is_consumed() {
    use super::shell::{Art, Error, Palette, Selection, Shell};
    use crate::{
        scale::Extent,
        shell_layout::{Hit, Items, ShellLayout},
    };

    let scene_layout = Layout::new(64, 82, 256, PixelFormat::Rgba8888).unwrap();
    let mut scene = Scene::new(scene_layout, BG).unwrap();
    let extent = Extent {
        width: 64,
        height: 82,
    };
    let layout = ShellLayout::new(extent, Items::default()).unwrap();
    let palette = Palette {
        panel: BG,
        dock: BG,
        menu: BG,
        selected: BG,
    };
    assert!(matches!(
        Shell::new(
            layout,
            palette,
            Selection {
                app: Some(0),
                ..Selection::default()
            }
        ),
        Err(Error::Unavailable(Hit::DockApp(0)))
    ));
    let layout = ShellLayout::new(extent, Items::default()).unwrap();
    scene
        .set_shell(Some(
            Shell::new(layout, palette, Selection::default()).unwrap(),
        ))
        .unwrap();
    let mut target_bytes = [0x5a; 64 * 82 * 4];
    let mut scratch_bytes = [0xa5; 64 * 82 * 4];
    let mut output = OutputBuffer::new(64, 82, 256, format(), &mut target_bytes).unwrap();
    let mut scratch = SurfaceMut::new(scene_layout, &mut scratch_bytes).unwrap();
    let icon = frame(&BASE);
    let wrong_slot = [Art {
        slot: Hit::Status(0),
        frame: icon,
    }];
    assert_eq!(
        scene.repaint_with_shell(&[], None, &wrong_slot, &mut scratch, &mut output),
        Err(SceneError::Shell(Error::Unavailable(Hit::Status(0))))
    );
    let large = Surface::new(
        Layout::new(37, 1, 148, PixelFormat::Rgba8888).unwrap(),
        &[0; 148],
    )
    .unwrap();
    let oversized = [Art {
        slot: Hit::SystemMenu,
        frame: large,
    }];
    assert_eq!(
        scene.repaint_with_shell(&[], None, &oversized, &mut scratch, &mut output),
        Err(SceneError::Shell(Error::ArtGeometry(Hit::SystemMenu)))
    );
    let duplicate = [
        Art {
            slot: Hit::SystemMenu,
            frame: icon,
        },
        Art {
            slot: Hit::SystemMenu,
            frame: icon,
        },
    ];
    assert_eq!(
        scene.repaint_with_shell(&[], None, &duplicate, &mut scratch, &mut output),
        Err(SceneError::Shell(Error::Duplicate(Hit::SystemMenu)))
    );
    assert_eq!(target_bytes, [0x5a; 64 * 82 * 4]);
    assert_eq!(scratch_bytes, [0xa5; 64 * 82 * 4]);
    assert_eq!(scene.windows().damage().len(), 1);
}

#[test]
fn window_local_damage_repaints_a_changed_pixel_under_a_translucent_layer() {
    let mut scene = Scene::new(scratch_layout(), BG).unwrap();
    let base = scene.windows().insert(bounds(1, 1)).unwrap();
    let top = scene.windows().insert(bounds(2, 1)).unwrap();
    let mut scratch = [0xa5; SCRATCH_PITCH * HEIGHT as usize];
    let mut target = [0x5a; OUTPUT_PITCH * HEIGHT as usize];
    let mut updated = BASE;
    let mut layers = [
        Layer {
            window: base,
            surface: frame(&BASE),
        },
        Layer {
            window: top,
            surface: frame(&TOP),
        },
    ];
    repaint(&mut scene, &layers, &mut scratch, &mut target).unwrap();
    let previous = target;
    // Change the local right pixel of the base, under the top layer's
    // translucent left pixel. Other pixels retain the previous frame.
    updated[4..8].copy_from_slice(&[140, 20, 90, 255]);
    layers[0].surface = frame(&updated);
    scene
        .windows()
        .invalidate_regions(
            base,
            (2, 2),
            &[Coverage {
                x: 1,
                y: 0,
                width: 1,
                height: 1,
            }],
        )
        .unwrap();
    repaint(&mut scene, &layers, &mut scratch, &mut target).unwrap();
    assert_eq!(
        target,
        reference(&[(bounds(1, 1), &updated), (bounds(2, 1), &TOP)])
    );
    let changed = OUTPUT_PITCH + 8;
    assert_ne!(target[changed..changed + 4], previous[changed..changed + 4]);
    assert_eq!(target[..changed], previous[..changed]);
    assert_eq!(target[changed + 4..], previous[changed + 4..]);
    assert!(scene.windows().damage().is_empty());
}

#[test]
fn output_resize_reclips_windows_and_keeps_owners_focus_and_resize_tickets() {
    use crate::window_stack::ResizeLimits;

    let mut scene = Scene::new(scratch_layout(), BG).unwrap();
    let owner = scene.windows().connect_client().unwrap();
    let lower = scene.windows().insert(bounds(1, 0)).unwrap();
    let upper = scene.windows().insert_owned(owner, bounds(4, 2)).unwrap();
    scene.windows().focus(upper).unwrap();
    let limits = ResizeLimits::new((1, 1), (4, 4)).unwrap();
    let ticket = scene
        .windows()
        .request_resize(owner, upper, (1, 1), limits)
        .unwrap();
    let layers = [
        Layer {
            window: lower,
            surface: frame(&BASE),
        },
        Layer {
            window: upper,
            surface: frame(&TOP),
        },
    ];
    let mut scratch = [0xa5; SCRATCH_PITCH * HEIGHT as usize];
    let mut target = [0x5a; OUTPUT_PITCH * HEIGHT as usize];
    repaint(&mut scene, &layers, &mut scratch, &mut target).unwrap();

    let small = Layout::new(2, 2, 9, PixelFormat::Bgra8888).unwrap();
    scene.reconfigure_output(small, None, None).unwrap();
    let full_small = Coverage {
        x: 0,
        y: 0,
        width: 2,
        height: 2,
    };
    assert_eq!(scene.windows().damage(), &[full_small]);
    assert_eq!(scene.windows().clipped_bounds(upper), Ok(None));
    assert_eq!(scene.windows().focused(), Some(upper));
    assert_eq!(scene.windows().authorize(owner, upper), Ok(()));
    assert_eq!(
        repaint(&mut scene, &layers, &mut scratch, &mut target),
        Err(SceneError::OutputGeometry)
    );
    assert_eq!(scene.windows().damage(), &[full_small]);

    let mut small_scratch = [0xa5; 18];
    let mut small_target = [0x5a; 20];
    scene
        .repaint(
            &layers,
            &mut SurfaceMut::new(small, &mut small_scratch).unwrap(),
            &mut OutputBuffer::new(2, 2, 10, format(), &mut small_target).unwrap(),
        )
        .unwrap();
    let baseline = reference(&[(bounds(1, 0), &BASE), (bounds(4, 2), &TOP)]);
    assert_eq!(&small_target[..8], &baseline[..8]);
    assert_eq!(
        &small_target[10..18],
        &baseline[OUTPUT_PITCH..OUTPUT_PITCH + 8]
    );
    assert_eq!(&small_target[8..10], &[0x5a; 2]);
    assert_eq!(&small_target[18..20], &[0x5a; 2]);

    scene
        .reconfigure_output(scratch_layout(), None, None)
        .unwrap();
    assert_eq!(scene.windows().hit_test(5, 3), Some(upper));
    target.fill(0x5a);
    repaint(&mut scene, &layers, &mut scratch, &mut target).unwrap();
    assert_eq!(target, baseline);
    assert_eq!(scene.windows().focused(), Some(upper));
    let replacement = Layout::new(1, 1, 4, PixelFormat::Rgba8888).unwrap();
    scene
        .windows()
        .commit_resize(
            owner,
            ticket,
            &Surface::new(replacement, &BASE[..4]).unwrap(),
        )
        .unwrap();
    assert_eq!(scene.windows().windows()[1].bounds.width, 1);
}

#[test]
fn bad_shell_or_output_leaves_active_damage_and_chrome_unchanged() {
    use crate::{
        scale::Extent,
        shell_layout::{Items, ShellLayout},
    };

    let layout =
        |width| Layout::new(width, 48, width as usize * 4 + 1, PixelFormat::Bgra8888).unwrap();
    let make_shell = |width| {
        let layout = ShellLayout::new(Extent { width, height: 48 }, Items::default()).unwrap();
        shell::Shell::new(
            layout,
            shell::Palette {
                panel: [34, 61, 93],
                dock: BG,
                menu: BG,
                selected: BG,
            },
            shell::Selection::default(),
        )
        .unwrap()
    };
    let mut scene = Scene::new(layout(80), BG).unwrap();
    scene.set_shell(Some(make_shell(80))).unwrap();
    let cursor = Cursor::new((1, 1), (0, 0), (1, 1)).unwrap();
    scene.set_cursor(Some(cursor));
    scene.windows().clear_damage();
    scene.windows().invalidate_rect(bounds(7, 3));
    let old_damage = Coverage {
        x: 7,
        y: 3,
        width: 2,
        height: 2,
    };

    let invalid_width = i32::MAX as u32 + 1;
    let invalid = Layout::new(
        invalid_width,
        1,
        invalid_width as usize * 4,
        PixelFormat::Rgba8888,
    )
    .unwrap();
    assert_eq!(
        scene.reconfigure_output(invalid, None, None),
        Err(SceneError::OutputGeometry)
    );
    assert_eq!(
        scene.reconfigure_output(layout(64), Some(make_shell(80)), None),
        Err(SceneError::Shell(shell::Error::OutputGeometry))
    );
    assert_eq!(scene.windows().output_extent(), (80, 48));
    assert_eq!(scene.windows().damage(), &[old_damage]);
    assert_eq!(scene.cursor, Some(cursor));
    assert_eq!(scene.shell.as_ref().unwrap().layout().panel().width, 80);

    let next = layout(64);
    let cursor = Cursor::new((0, 0), (0, 0), (1, 1)).unwrap();
    scene
        .reconfigure_output(next, Some(make_shell(64)), Some(cursor))
        .unwrap();
    assert_eq!(
        scene.windows().damage(),
        &[Coverage {
            x: 0,
            y: 0,
            width: 64,
            height: 48
        }]
    );
    let mut scratch = [0xa5; 257 * 48];
    let mut target = [0x5a; 259 * 48];
    let cursor_layout = Layout::new(1, 1, 4, PixelFormat::Rgba8888).unwrap();
    scene
        .repaint_with_shell(
            &[],
            Some(Surface::new(cursor_layout, &BASE[..4]).unwrap()),
            &[],
            &mut SurfaceMut::new(next, &mut scratch).unwrap(),
            &mut OutputBuffer::new(64, 48, 259, format(), &mut target).unwrap(),
        )
        .unwrap();
    assert_eq!(&target[..4], &[2, 4, 8, 0]);
    assert_eq!(&target[4..8], &[93, 61, 34, 0]);
    assert_eq!(&target[256..259], &[0x5a; 3]);
    assert!(scene.windows().damage().is_empty());
}

#[test]
fn versioned_cursor_matches_full_repaint_for_style_shape_clip_and_offscreen_updates() {
    use crate::desktop_art::{CursorShape, CursorStyle, paint_cursor_shape};

    let layout = Layout::new(32, 24, 129, PixelFormat::Rgba8888).unwrap();
    let bitmap_layout = Layout::new(16, 16, 65, PixelFormat::Rgba8888).unwrap();
    let mut scene = Scene::new(layout, BG).unwrap();
    let mut scratch = [0xa5; 129 * 24];
    let mut actual = [0x5a; 131 * 24];
    let mut previous_hotspot = None;

    for (position, shape, style, revision, changed) in [
        ((1, 1), CursorShape::Arrow, CursorStyle::Dark, 1, true),
        ((1, 1), CursorShape::Arrow, CursorStyle::Dark, 1, false),
        ((1, 1), CursorShape::Arrow, CursorStyle::Light, 2, true),
        ((1, 1), CursorShape::Text, CursorStyle::Light, 3, true),
        ((44, 35), CursorShape::Text, CursorStyle::Light, 3, true),
        ((46, 38), CursorShape::Text, CursorStyle::Light, 3, false),
        ((31, 23), CursorShape::Text, CursorStyle::Light, 3, true),
    ] {
        let mut pixels = [0; 65 * 16];
        let mut bitmap = SurfaceMut::new(bitmap_layout, &mut pixels).unwrap();
        let art = paint_cursor_shape(&mut bitmap, shape, style, (0, 0), 16).unwrap();
        if let Some((previous_shape, hotspot)) = previous_hotspot
            && previous_shape == shape
        {
            assert_eq!(art.hotspot, hotspot);
        }
        previous_hotspot = Some((shape, art.hotspot));
        let bitmap = Surface::new(bitmap_layout, &pixels).unwrap();
        let cursor = Cursor::new(position, art.hotspot, (art.size, art.size)).unwrap();

        let past_scratch = scratch;
        let past_output = actual;
        scene.set_cursor_versioned(Some((cursor, CursorRevision(revision))));
        assert_eq!(!scene.windows().damage().is_empty(), changed);
        scene
            .repaint_with_cursor(
                &[],
                Some(bitmap),
                &mut SurfaceMut::new(layout, &mut scratch).unwrap(),
                &mut OutputBuffer::new(32, 24, 131, format(), &mut actual).unwrap(),
            )
            .unwrap();

        let mut reference = Scene::new(layout, BG).unwrap();
        let mut full_scratch = [0xa5; 129 * 24];
        let mut full = [0x5a; 131 * 24];
        reference.set_cursor(Some(cursor));
        reference
            .repaint_with_cursor(
                &[],
                Some(bitmap),
                &mut SurfaceMut::new(layout, &mut full_scratch).unwrap(),
                &mut OutputBuffer::new(32, 24, 131, format(), &mut full).unwrap(),
            )
            .unwrap();
        assert_eq!(actual, full);
        if !changed {
            assert_eq!(actual, past_output);
            assert_eq!(scratch, past_scratch);
        }
    }

    scene.set_cursor_versioned(None);
    scene
        .repaint_with_cursor(
            &[],
            None,
            &mut SurfaceMut::new(layout, &mut scratch).unwrap(),
            &mut OutputBuffer::new(32, 24, 131, format(), &mut actual).unwrap(),
        )
        .unwrap();
    for row in actual.chunks_exact(131) {
        assert!(
            row[..128]
                .chunks_exact(4)
                .all(|pixel| pixel == [BG[2], BG[1], BG[0], 0])
        );
        assert_eq!(&row[128..], &[0x5a; 3]);
    }
}

#[test]
fn cursor_legacy_refresh_and_output_replacement_forget_the_previous_revision() {
    let cursor = Cursor::new((2, 1), (1, 1), (2, 2)).unwrap();
    let state = Some((cursor, CursorRevision(7)));
    let mut scene = Scene::new(scratch_layout(), BG).unwrap();
    scene.set_cursor_versioned(state);
    scene.windows().clear_damage();
    scene.set_cursor_versioned(state);
    assert!(scene.windows().damage().is_empty());

    scene.set_cursor(Some(cursor));
    assert!(!scene.windows().damage().is_empty());
    scene.windows().clear_damage();
    scene.set_cursor_versioned(state);
    assert!(!scene.windows().damage().is_empty());

    scene
        .reconfigure_output(scratch_layout(), None, Some(cursor))
        .unwrap();
    scene.windows().clear_damage();
    scene.set_cursor_versioned(state);
    assert!(!scene.windows().damage().is_empty());
}
