//! Pure acceptance policy for two exclusive fixture PIT/TSC samples.

const MIN_SAMPLE: u64 = 1_000_000;
const MAX_SAMPLE: u64 = 200_000_000;
// Keep the original 250 ms fixture budget and conservative smaller sample.
const SERVICE_INTERVALS: u64 = 25;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Refusal {
    SampleRange,
    Agreement,
}

impl Refusal {
    pub(crate) fn reason(self) -> &'static str {
        match self {
            Self::SampleRange => "sample-range",
            Self::Agreement => "agreement",
        }
    }
}

pub(crate) fn budget(first: u64, second: u64) -> Result<u64, Refusal> {
    let small = first.min(second);
    let large = first.max(second);
    if !(MIN_SAMPLE..=MAX_SAMPLE).contains(&small) {
        return Err(Refusal::SampleRange);
    }
    // The bound on the smaller sample makes both arithmetic operations safe.
    if large > small + small / 4 {
        return Err(Refusal::Agreement);
    }
    Ok(small * SERVICE_INTERVALS)
}

#[cfg(test)]
mod tests {
    use super::{Refusal, budget};

    #[test]
    fn observed_good_samples_choose_the_smaller_budget_in_either_order() {
        for (first, second) in [(25_045_952, 25_051_057), (23_072_407, 23_297_191)] {
            let expected = first.min(second) * 25;
            assert_eq!(budget(first, second), Ok(expected));
            assert_eq!(budget(second, first), Ok(expected));
        }
    }

    #[test]
    fn original_range_includes_both_endpoints() {
        assert_eq!(budget(1_000_000, 1_000_000), Ok(25_000_000));
        assert_eq!(budget(200_000_000, 200_000_000), Ok(5_000_000_000));
        assert_eq!(budget(999_999, 1_000_000), Err(Refusal::SampleRange));
        assert_eq!(budget(200_000_001, 200_000_001), Err(Refusal::SampleRange));
        assert_eq!(Refusal::SampleRange.reason(), "sample-range");
    }

    #[test]
    fn agreement_includes_exactly_twenty_five_percent_with_integer_rounding() {
        assert_eq!(budget(1_000_003, 1_250_003), Ok(25_000_075));
        assert_eq!(budget(1_250_003, 1_000_003), Ok(25_000_075));
        assert_eq!(budget(1_000_003, 1_250_004), Err(Refusal::Agreement));
        assert_eq!(budget(1_250_004, 1_000_003), Err(Refusal::Agreement));
        // The existing absolute range applies to the smaller observation.
        assert_eq!(budget(200_000_000, 250_000_000), Ok(5_000_000_000));
        assert_eq!(budget(200_000_000, 250_000_001), Err(Refusal::Agreement));
        assert_eq!(Refusal::Agreement.reason(), "agreement");
    }

    #[test]
    fn malformed_large_pair_is_rejected_without_overflow() {
        assert_eq!(budget(0, u64::MAX), Err(Refusal::SampleRange));
        assert_eq!(budget(u64::MAX, u64::MAX), Err(Refusal::SampleRange));
        assert_eq!(budget(200_000_000, u64::MAX), Err(Refusal::Agreement));
    }
}
