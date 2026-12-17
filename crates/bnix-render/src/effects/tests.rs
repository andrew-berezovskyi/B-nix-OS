use super::*;

const PREFERENCES: Preferences = Preferences {
    low_effects: false,
    motion: Motion::Full,
    transparency: true,
};

fn policy() -> Policy {
    Policy::new(FrameBudget::new(10_000, 18_000, 3, 4).unwrap())
}

fn frame(policy: &mut Policy, sequence: u64, micros: u64) {
    policy.observe(sequence, NonZeroU64::new(micros)).unwrap();
}

#[test]
fn neutral_samples_and_sequence_gaps_break_streaks_without_oscillation() {
    let mut output = policy();
    for (sequence, micros) in [
        (1, 18_000),
        (2, 22_000),
        (3, 11_000),
        (4, 18_000),
        (6, 20_000),
        (7, 18_000),
    ] {
        frame(&mut output, sequence, micros);
        assert!(output.effects(PREFERENCES, true).blur);
    }
    frame(&mut output, 8, u64::MAX);
    assert!(!output.effects(PREFERENCES, true).blur);

    for (sequence, micros) in [
        (9, 10_000),
        (10, 9_999),
        (11, 10_001),
        (12, 10_000),
        (13, 9_999),
        (14, 10_000),
    ] {
        frame(&mut output, sequence, micros);
        assert!(!output.effects(PREFERENCES, true).blur);
    }
    frame(&mut output, 15, 10_000);
    assert!(output.effects(PREFERENCES, true).blur);
}

#[test]
fn pressure_recovers_only_after_new_consecutive_presented_frames() {
    let mut first = policy();
    let mut second = policy();
    first.set_memory_pressure(true);
    assert!(!first.effects(PREFERENCES, true).shadows);
    assert!(second.effects(PREFERENCES, true).shadows);
    for sequence in 1..=5 {
        frame(&mut first, sequence, 7_000);
        assert!(!first.effects(PREFERENCES, true).blur);
    }
    first.set_memory_pressure(false);
    frame(&mut first, 6, 7_000);
    frame(&mut first, 7, 7_000);
    first.observe(8, None).unwrap();
    assert_eq!(
        first.observe(7, NonZeroU64::new(7_000)),
        Err(Error::FrameOrder)
    );
    assert_eq!(
        first.observe(8, NonZeroU64::new(7_000)),
        Err(Error::FrameOrder)
    );
    for sequence in 9..=11 {
        frame(&mut first, sequence, 7_000);
        assert!(!first.effects(PREFERENCES, true).blur);
    }
    frame(&mut first, 12, 7_000);
    assert!(first.effects(PREFERENCES, true).blur);
    frame(&mut second, 1, 30_000);
    assert!(second.effects(PREFERENCES, true).blur);
}

#[test]
fn reduced_motion_transparency_and_capability_are_independent() {
    let output = policy();
    let expected = Effects {
        motion: Motion::Full,
        transparency: true,
        blur: true,
        shadows: true,
    };
    assert_eq!(output.effects(PREFERENCES, true), expected);
    assert_eq!(
        output.effects(
            Preferences {
                motion: Motion::Reduced,
                ..PREFERENCES
            },
            true
        ),
        Effects {
            motion: Motion::Reduced,
            ..expected
        }
    );
    assert_eq!(
        output.effects(
            Preferences {
                transparency: false,
                ..PREFERENCES
            },
            true
        ),
        Effects {
            transparency: false,
            blur: false,
            ..expected
        }
    );
    assert_eq!(
        output.effects(PREFERENCES, false),
        Effects {
            blur: false,
            ..expected
        }
    );
    assert_eq!(
        output.effects(
            Preferences {
                low_effects: true,
                ..PREFERENCES
            },
            true
        ),
        Effects {
            motion: Motion::Reduced,
            transparency: false,
            blur: false,
            shadows: false
        }
    );
}

#[test]
fn invalid_budgets_and_sequence_wrap_cannot_change_policy() {
    for parameters in [
        (0, 1, 3, 4),
        (10, 10, 3, 4),
        (30, 20, 3, 4),
        (10, 20, 0, 4),
        (10, 20, 3, 0),
        (1, MAX_THRESHOLD_MICROS + 1, 3, 4),
    ] {
        let (healthy, slow, drop, recover) = parameters;
        assert_eq!(
            FrameBudget::new(healthy, slow, drop, recover),
            Err(Error::InvalidBudget)
        );
    }
    let mut output = policy();
    frame(&mut output, u64::MAX - 2, 18_000);
    frame(&mut output, u64::MAX - 1, 18_000);
    assert_eq!(
        output.observe(u64::MAX - 1, NonZeroU64::new(18_000)),
        Err(Error::FrameOrder)
    );
    assert!(output.effects(PREFERENCES, true).blur);
    frame(&mut output, u64::MAX, 18_000);
    assert!(!output.effects(PREFERENCES, true).blur);
    assert_eq!(
        output.observe(0, NonZeroU64::new(7_000)),
        Err(Error::FrameOrder)
    );
    assert!(!output.effects(PREFERENCES, true).blur);
}
