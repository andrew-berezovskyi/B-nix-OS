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
    let ticket = scene
        .windows()
        .request_resize(client, window, (1, 1), limits)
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
    let start = OUTPUT_PITCH + 4;
    expected[start..start + 4].copy_from_slice(&[84, 30, 9, 0]);
    assert_eq!(target, expected);
}
