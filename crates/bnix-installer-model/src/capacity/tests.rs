use super::*;
use crate::{Keyboard, Locale, Privacy, Profile, Updates};

fn fixture(capacity: u64) -> Fixture {
    Fixture::new(19, 2, capacity).unwrap()
}
fn estimate(base: u64, desktop: Option<u64>, reserve: u64) -> Estimate {
    Estimate {
        base_bytes: NonZeroU64::new(base).unwrap(),
        extra_desktop_bytes: desktop.map(|bytes| NonZeroU64::new(bytes).unwrap()),
        reserved_bytes: reserve,
    }
}

#[test]
fn accepts_exact_fit_and_reports_remaining_bytes_with_component_rounding() {
    let sizes = estimate(513, Some(17), 30);
    assert_eq!(
        sizes.check(fixture(2048), Components::BaseAndDesktop),
        Ok(Fit {
            required_bytes: 2048,
            remaining_bytes: 0
        })
    );
    assert_eq!(
        sizes.check(fixture(2048), Components::Base),
        Ok(Fit {
            required_bytes: 1536,
            remaining_bytes: 512
        })
    );
    assert_eq!(
        sizes.check(fixture(1536), Components::BaseAndDesktop),
        Err(Error::InsufficientCapacity {
            required_bytes: 2048,
            available_bytes: 1536
        })
    );
}

#[test]
fn requires_a_desktop_estimate_only_when_selected() {
    let base = estimate(512, None, 0);
    assert_eq!(
        base.check(fixture(512), Components::Base),
        Ok(Fit {
            required_bytes: 512,
            remaining_bytes: 0
        })
    );
    assert_eq!(
        base.check(fixture(512), Components::BaseAndDesktop),
        Err(Error::MissingDesktopEstimate)
    );
    assert_eq!(
        estimate(512, Some(u64::MAX), 0).check(fixture(512), Components::Base),
        Ok(Fit {
            required_bytes: 512,
            remaining_bytes: 0
        })
    );
}

#[test]
fn rejects_rounding_and_sum_overflow_without_truncation() {
    let largest_aligned = u64::MAX - (u64::MAX % FIXTURE_SECTOR_BYTES);
    let target = fixture(largest_aligned);
    assert_eq!(
        estimate(u64::MAX, None, 0).check(target, Components::Base),
        Err(Error::Overflow)
    );
    assert_eq!(
        estimate(512, None, u64::MAX).check(target, Components::Base),
        Err(Error::Overflow)
    );
    assert_eq!(
        estimate(largest_aligned, None, 1).check(target, Components::Base),
        Err(Error::Overflow)
    );
    assert_eq!(
        estimate(largest_aligned, Some(1), 0).check(target, Components::BaseAndDesktop),
        Err(Error::Overflow)
    );
    assert_eq!(
        estimate(largest_aligned, None, 0).check(target, Components::Base),
        Ok(Fit {
            required_bytes: largest_aligned,
            remaining_bytes: 0
        })
    );
}

#[test]
fn checks_the_existing_plan_target_and_component_choice_without_mutating_it() {
    let approved = Plan {
        fixture: fixture(512),
        locale: Locale::English,
        keyboard: Keyboard::Us,
        components: Components::BaseAndDesktop,
        profile: Profile::new("owner", "bnix-test").unwrap(),
        privacy: Privacy::LocalOnly,
        updates: Updates::Offline,
    };
    let unchanged = approved;
    assert_eq!(
        approved.check_capacity(estimate(512, Some(1), 0)),
        Err(Error::InsufficientCapacity {
            required_bytes: 1024,
            available_bytes: 512
        })
    );
    assert_eq!(approved, unchanged);
}
