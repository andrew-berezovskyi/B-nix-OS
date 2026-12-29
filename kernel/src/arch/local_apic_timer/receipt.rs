//! One immutable pair of supervisor one-shots per registered local owner.
//! Each transition sets a distinct bit. A later arm cannot erase an earlier
//! receipt even when the BSP samples the slot during the second window.

use core::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Pulse {
    Boot,
    Rearm,
}

const FIRST_ARM: u8 = 1;
const NEXT_ARM: u8 = 8;
const NEXT_ARMED: u8 = NEXT_ARM | (NEXT_ARM - 1);
const CLOSED: u8 = 128;

impl Pulse {
    fn arm_bit(self) -> u8 {
        match self {
            Self::Boot => FIRST_ARM,
            Self::Rearm => NEXT_ARM,
        }
    }
}

pub(crate) struct Receipt(AtomicU8);

impl Receipt {
    pub(crate) const fn new() -> Self {
        Self(AtomicU8::new(0))
    }

    fn record(&self, bit: u8) -> bool {
        // All lower bits, and no other bits, must have been published.
        self.0
            .compare_exchange(
                bit - 1,
                (bit - 1) | bit,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }

    pub(crate) fn arm(&self, pulse: Pulse) -> bool {
        self.record(pulse.arm_bit())
    }

    pub(crate) fn armed(&self) -> Option<Pulse> {
        match self.0.load(Ordering::Acquire) {
            FIRST_ARM => Some(Pulse::Boot),
            NEXT_ARMED => Some(Pulse::Rearm),
            _ => None,
        }
    }

    pub(crate) fn record_delivery(&self, pulse: Pulse) -> bool {
        self.record(pulse.arm_bit() << 1)
    }

    pub(crate) fn record_eoi(&self, pulse: Pulse) -> bool {
        self.record(pulse.arm_bit() << 2)
    }

    /// Read the actual per-round hardware-frame and EOI observations. A
    /// complete receipt alone does not authorize the final parked handoff.
    pub(crate) fn counts(&self, pulse: Pulse) -> (usize, usize) {
        let bits = self.0.load(Ordering::Acquire);
        let arm = pulse.arm_bit();
        (
            usize::from(bits & (arm << 1) != 0),
            usize::from(bits & (arm << 2) != 0),
        )
    }

    pub(crate) fn close(&self) {
        self.0.fetch_or(CLOSED, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Pulse::{Boot, Rearm},
        Receipt,
    };

    #[test]
    fn rearm_requires_the_first_irq_and_its_exact_eoi() {
        let r = Receipt::new();
        assert!(!r.arm(Rearm));
        assert!(r.arm(Boot));
        assert_eq!(r.armed(), Some(Boot));
        assert!(!r.arm(Boot));
        assert!(!r.record_eoi(Boot));
        assert!(!r.record_delivery(Rearm));
        assert!(r.record_delivery(Boot));
        assert_eq!(r.armed(), None);
        assert_eq!(r.counts(Boot), (1, 0));
        assert!(!r.arm(Rearm));
        assert!(!r.record_eoi(Rearm));
        assert!(r.record_eoi(Boot));
        assert_eq!(r.counts(Boot), (1, 1));
        assert_eq!(r.counts(Rearm), (0, 0));
    }

    #[test]
    fn exact_second_receipt_preserves_the_first_and_rejects_replay() {
        let r = Receipt::new();
        assert!(r.arm(Boot));
        assert!(r.record_delivery(Boot));
        assert!(r.record_eoi(Boot));
        assert!(r.arm(Rearm));
        assert_eq!(r.armed(), Some(Rearm));
        assert_eq!(r.counts(Boot), (1, 1));
        assert!(!r.record_delivery(Boot));
        assert!(!r.record_eoi(Boot));
        assert!(!r.record_eoi(Rearm));
        assert!(r.record_delivery(Rearm));
        assert_eq!(r.counts(Rearm), (1, 0));
        assert!(r.record_eoi(Rearm));
        assert_eq!(r.armed(), None);
        for pulse in [Boot, Rearm] {
            assert_eq!(r.counts(pulse), (1, 1));
            assert!(!r.arm(pulse));
            assert!(!r.record_delivery(pulse));
            assert!(!r.record_eoi(pulse));
        }
    }

    #[test]
    fn closing_a_partly_completed_pair_cannot_forge_the_successor() {
        let r = Receipt::new();
        assert!(r.arm(Boot));
        assert!(r.record_delivery(Boot));
        assert!(r.record_eoi(Boot));
        assert!(r.arm(Rearm));
        r.close();
        assert_eq!(r.armed(), None);
        assert_eq!(r.counts(Boot), (1, 1));
        assert_eq!(r.counts(Rearm), (0, 0));
        assert!(!r.record_delivery(Rearm));
        assert!(!r.record_eoi(Rearm));
        assert!(!r.arm(Boot));
    }
}
