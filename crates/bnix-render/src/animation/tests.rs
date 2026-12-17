use super::*;

const OUTPUT: Extent = Extent {
    width: 200,
    height: 100,
};

fn visual(x: i32, y: i32, width: u32, height: u32, opacity: u8) -> Visual {
    Visual {
        bounds: Rect {
            x,
            y,
            width,
            height,
        },
        opacity,
    }
}

fn area(x: u32, y: u32, width: u32, height: u32) -> Coverage {
    Coverage {
        x,
        y,
        width,
        height,
    }
}

#[test]
fn smoothstep_has_exact_endpoints_and_monotonic_integer_samples() {
    let from = visual(0, 4, 10, 8, 100);
    let to = visual(100, 4, 18, 8, 200);
    let mut transition = Transition::new(from, to, 10, 100, Motion::Full).unwrap();
    assert_eq!(
        transition.sample(0, OUTPUT),
        Sample {
            visual: from,
            damage: None,
            needs_tick: true
        }
    );
    let quarter = transition.sample(35, OUTPUT);
    assert_eq!(quarter.visual, visual(15, 4, 11, 8, 115));
    assert_eq!(quarter.damage, Some(area(0, 4, 26, 8)));
    let rollback = transition.sample(25, OUTPUT);
    assert_eq!(rollback.visual, quarter.visual);
    assert_eq!(rollback.damage, None);
    let halfway = transition.sample(60, OUTPUT);
    assert_eq!(halfway.visual, visual(50, 4, 14, 8, 150));
    assert_eq!(
        transition.sample(110, OUTPUT),
        Sample {
            visual: to,
            damage: Some(area(50, 4, 68, 8)),
            needs_tick: false,
        }
    );
    assert_eq!(transition.sample(111, OUTPUT).damage, None);
}

#[test]
fn reduced_motion_jumps_once_with_clipped_damage_and_no_followup_tick() {
    let from = visual(-3, 1, 7, 4, 255);
    let to = visual(195, 98, 9, 8, 200);
    let mut reduced = Transition::new(from, to, u64::MAX, 120, Motion::Reduced).unwrap();
    assert_eq!(
        reduced.sample(u64::MAX, OUTPUT),
        Sample {
            visual: to,
            damage: Some(area(0, 1, 200, 99)),
            needs_tick: false,
        }
    );
    assert_eq!(reduced.sample(u64::MAX, OUTPUT).damage, None);

    reduced
        .retarget(visual(300, 0, 7, 4, 0), 0, 120, Motion::Reduced)
        .unwrap();
    assert_eq!(reduced.sample(0, OUTPUT).damage, Some(area(195, 98, 5, 2)));
}

#[test]
fn retarget_starts_at_the_displayed_visual_and_invalid_updates_do_not_cancel() {
    let from = visual(0, 4, 10, 8, 255);
    let original = visual(100, 4, 10, 8, 255);
    let next = visual(50, 24, 10, 8, 255);
    let mut transition = Transition::new(from, original, 0, 200, Motion::Full).unwrap();
    let displayed = transition.sample(100, OUTPUT).visual;
    assert_eq!(displayed, visual(50, 4, 10, 8, 255));
    assert_eq!(
        transition.retarget(next, 100, 0, Motion::Full),
        Err(Error::Duration)
    );
    assert_eq!(transition.sample(100, OUTPUT).visual, displayed);
    transition.retarget(next, 100, 80, Motion::Full).unwrap();
    assert_eq!(transition.sample(100, OUTPUT).visual, displayed);
    let end = transition.sample(180, OUTPUT);
    assert_eq!(end.visual, next);
    assert_eq!(end.damage, Some(area(50, 4, 10, 28)));
    assert!(!end.needs_tick);
}

#[test]
fn validates_clock_duration_and_handles_coordinate_extremes() {
    let from = visual(i32::MIN, -1, u32::MAX, 2, 255);
    let to = visual(i32::MAX, 1, 1, 2, 255);
    assert!(matches!(
        Transition::new(from, to, u64::MAX, 1, Motion::Full),
        Err(Error::ClockRange)
    ));
    assert!(matches!(
        Transition::new(from, to, 0, MAX_DURATION_MS + 1, Motion::Full),
        Err(Error::Duration)
    ));
    let mut transition = Transition::new(from, to, 0, MAX_DURATION_MS, Motion::Full).unwrap();
    assert_eq!(
        transition.sample(500, OUTPUT).visual,
        visual(-1, 0, 2_147_483_648, 2, 255)
    );
    let end = transition.sample(1000, OUTPUT);
    assert_eq!(end.visual, to);
    assert_eq!(end.damage, Some(area(0, 0, 200, 2)));

    let mut unchanged = Transition::new(to, to, 0, 1, Motion::Full).unwrap();
    assert_eq!(
        unchanged.sample(0, OUTPUT),
        Sample {
            visual: to,
            damage: None,
            needs_tick: false
        }
    );
}
