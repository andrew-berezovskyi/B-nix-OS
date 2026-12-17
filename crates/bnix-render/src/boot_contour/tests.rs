use super::*;

fn segment(start: u16, end: u16) -> Segment {
    Segment { start, end }
}

#[test]
fn unknown_work_sweeps_only_a_bounded_segment_and_wraps_at_the_seam() {
    let mut boot = BootContour::new(100, Motion::Full);
    let first = boot.sample(100).unwrap();
    assert_eq!(first.contour.segments(), &[segment(0, SWEEP_LENGTH)]);
    assert_eq!(first.stage, Stage::Waiting);
    assert!(first.needs_tick);
    assert!(!first.can_reveal());
    let wrapped = boot.sample(2260).unwrap();
    assert_eq!(
        wrapped.contour.segments(),
        &[segment(9000, 10000), segment(0, 600)]
    );
    let next = boot.sample(100 + SWEEP_PERIOD_MS).unwrap();
    assert_eq!(next, first);
    let recent = boot.sample(u64::MAX).unwrap();
    assert!(!recent.can_reveal());
    assert_eq!(
        recent
            .contour
            .segments()
            .iter()
            .map(|r| r.end - r.start)
            .sum::<u16>(),
        SWEEP_LENGTH
    );
}

#[test]
fn measured_progress_validates_units_and_does_not_infer_readiness() {
    let mut boot = BootContour::new(100, Motion::Full);
    assert_eq!(boot.measure(0, 0, 125), Err(Error::InvalidMeasurement));
    assert_eq!(boot.measure(4, 3, 125), Err(Error::InvalidMeasurement));
    boot.measure(1, 3, 110).unwrap();
    let first = boot.sample(115).unwrap();
    assert_eq!(first.contour.segments(), &[segment(0, 3333)]);
    assert!(!first.needs_tick);
    assert_eq!(boot.measure(2, 3, 114), Err(Error::ClockRegression));
    assert_eq!(boot.sample(114), Err(Error::ClockRegression));
    assert_eq!(boot.measure(0, 3, 150), Err(Error::MeasurementRegression));
    assert_eq!(boot.measure(2, 4, 150), Err(Error::ChangedTotal));
    assert_eq!(boot.sample(120).unwrap(), first);
    boot.measure(3, 3, 130).unwrap();
    let complete = boot.sample(10_000).unwrap();
    assert_eq!(complete.contour.segments(), &[segment(0, CONTOUR_UNITS)]);
    assert!(!complete.can_reveal());
}

#[test]
fn explicit_readiness_reveals_immediately_and_freezes_the_fade_contour() {
    let mut boot = BootContour::new(100, Motion::Full);
    let waiting = boot.sample(777).unwrap();
    assert_eq!(boot.ready(776), Err(Error::ClockRegression));
    boot.ready(777).unwrap();
    let first = boot.sample(777).unwrap();
    assert_eq!(first.stage, Stage::Settling);
    assert!(first.can_reveal());
    assert_eq!(first.contour, waiting.contour);
    assert_eq!(first.leaf_opacity, 255);
    let middle = boot.sample(777 + SETTLE_MS / 2).unwrap();
    assert_eq!(middle.leaf_opacity, 128);
    assert_eq!(middle.contour, first.contour);
    assert!(middle.needs_tick);
    let finished = boot.sample(777 + SETTLE_MS).unwrap();
    assert_eq!(finished.stage, Stage::Revealed);
    assert_eq!(finished.leaf_opacity, 0);
    assert!(finished.can_reveal());
    assert!(!finished.needs_tick);
    assert_eq!(boot.ready(1000), Err(Error::Terminal));
    assert_eq!(boot.measure(2, 3, 1000), Err(Error::Terminal));
}

#[test]
fn reduced_motion_is_static_and_reveals_without_a_fade() {
    let mut boot = BootContour::new(0, Motion::Reduced);
    let first = boot.sample(100).unwrap();
    assert!(first.contour.segments().is_empty());
    assert!(!first.needs_tick);
    assert!(!first.can_reveal());
    boot.measure(u64::MAX - 1, u64::MAX, 200).unwrap();
    let genuine = boot.sample(201).unwrap();
    assert_eq!(genuine.contour.segments(), &[segment(0, 9999)]);
    assert!(!genuine.needs_tick);
    boot.ready(201).unwrap();
    let revealed = boot.sample(201).unwrap();
    assert_eq!(revealed.stage, Stage::Revealed);
    assert!(revealed.can_reveal());
    assert!(!revealed.needs_tick);
}

#[test]
fn halt_stops_motion_and_a_clock_endpoint_never_leaves_an_unfinishable_fade() {
    let mut pending = BootContour::new(0, Motion::Full);
    pending.halt(1).unwrap();
    let halt = pending.sample(u64::MAX).unwrap();
    assert_eq!(halt.stage, Stage::Halted);
    assert!(!halt.needs_tick);
    assert!(!halt.can_reveal());
    assert_eq!(pending.ready(u64::MAX), Err(Error::Terminal));

    let mut endpoint = BootContour::new(u64::MAX, Motion::Full);
    endpoint.ready(u64::MAX).unwrap();
    let frame = endpoint.sample(u64::MAX).unwrap();
    assert_eq!(frame.stage, Stage::Revealed);
    assert!(frame.can_reveal());
    assert!(!frame.needs_tick);
}
