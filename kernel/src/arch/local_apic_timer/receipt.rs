//! Two supervisor one-shots followed by one directed pair on its exact owner.
//! Each transition sets a distinct bit. A later arm cannot erase an earlier
//! receipt even when the BSP samples a slot during its successor window.

use core::sync::atomic::{AtomicU16, Ordering};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Pulse {
    Boot,
    Rearm,
    Wake,
    Repeat,
}

const FIRST_ARM: u16 = 1;
const NEXT_ARM: u16 = 8;
const NEXT_ARMED: u16 = NEXT_ARM | (NEXT_ARM - 1);
const WAKE_ARM: u16 = 64;
const WAKE_ARMED: u16 = WAKE_ARM | (WAKE_ARM - 1);
const IDLE_ARM: u16 = 1 << 9;
const IDLE_ARMED: u16 = IDLE_ARM | (IDLE_ARM - 1);
const WATCHDOG_ACK: u16 = 1 << 12;
const CLOSED: u16 = 1 << 15;

impl Pulse {
    /// The local timer and the physical message use distinct IDT entries.
    /// A supervisor expiry can close an arm, never earn a wake receipt.
    pub(crate) const fn vector(self) -> u8 {
        match self {
            Self::Boot | Self::Rearm => 0xf2,
            Self::Wake => 0xf3,
            Self::Repeat => 0xf5,
        }
    }

    pub(crate) fn accepts(self, gate: u8, authorized: bool) -> bool {
        gate == self.vector() && authorized
    }

    fn arm_bit(self) -> u16 {
        match self {
            Self::Boot => FIRST_ARM,
            Self::Rearm => NEXT_ARM,
            Self::Wake => WAKE_ARM,
            Self::Repeat => IDLE_ARM,
        }
    }
}

pub(crate) struct Receipt(AtomicU16);

impl Receipt {
    pub(crate) const fn new() -> Self {
        Self(AtomicU16::new(0))
    }

    fn record(&self, bit: u16) -> bool {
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
            WAKE_ARMED => Some(Pulse::Wake),
            IDLE_ARMED => Some(Pulse::Repeat),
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

    /// Only the validated fallback interrupt may publish this after EOI.
    /// Compete with the repeat delivery without setting either wake bit.
    pub(crate) fn record_watchdog(&self) -> bool {
        self.0
            .compare_exchange(
                IDLE_ARMED,
                IDLE_ARMED | WATCHDOG_ACK | CLOSED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }

    pub(crate) fn watchdog_acknowledged(&self) -> bool {
        self.0.load(Ordering::Acquire) & WATCHDOG_ACK != 0
    }

    pub(crate) fn close(&self) {
        self.0.fetch_or(CLOSED, Ordering::Release);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Pulse::{Boot, Rearm, Repeat, Wake},
        Receipt,
    };

    #[test]
    fn watchdog_cannot_claim_a_closed_or_delivered_arm() {
        for outcome in 0..3 {
            let r = Receipt::new();
            for pulse in [Boot, Rearm, Wake] {
                assert!(!r.record_watchdog());
                assert!(r.arm(pulse));
                assert!(!r.record_watchdog());
                assert!(r.record_delivery(pulse));
                assert!(r.record_eoi(pulse));
            }
            assert!(!r.record_watchdog());
            assert!(r.arm(Repeat));
            match outcome {
                0 => r.close(),
                1 => assert!(r.record_watchdog()),
                _ => {
                    assert!(r.record_delivery(Repeat));
                    assert!(!r.record_watchdog());
                    assert!(r.record_eoi(Repeat));
                }
            }
            assert!(!r.record_watchdog());
            assert!(!r.record_delivery(Repeat));
            assert_eq!(r.armed(), None);
            r.close();
            assert_eq!(r.watchdog_acknowledged(), outcome == 1);
            assert_eq!(r.counts(Wake), (1, 1));
            let count = usize::from(outcome == 2);
            assert_eq!(r.counts(Repeat), (count, count));
        }
    }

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

    #[test]
    fn third_vector_needs_both_prior_eois_and_cannot_reuse_either_timer() {
        let r = Receipt::new();
        for prior in [Boot, Rearm] {
            assert!(!r.arm(Wake));
            assert!(r.arm(prior));
            assert!(!r.record_delivery(Wake));
            assert!(r.record_delivery(prior));
            assert!(!r.arm(Wake));
            assert!(r.record_eoi(prior));
        }
        assert_eq!(r.counts(Wake), (0, 0));
        assert!(r.arm(Wake));
        assert_eq!(r.armed(), Some(Wake));
        assert!(!r.record_delivery(Rearm));
        assert!(!r.record_eoi(Wake));
        assert!(r.record_delivery(Wake));
        assert!(!r.record_eoi(Rearm));
        assert!(r.record_eoi(Wake));
        assert_eq!(r.armed(), None);
        for phase in [Boot, Rearm, Wake] {
            assert_eq!(r.counts(phase), (1, 1));
            assert!(!r.arm(phase));
            assert!(!r.record_delivery(phase));
            assert!(!r.record_eoi(phase));
        }
    }

    #[test]
    fn closed_or_delayed_directed_events_never_complete_a_new_generation() {
        for frame_observed in [false, true] {
            let r = Receipt::new();
            for pulse in [Boot, Rearm] {
                assert!(r.arm(pulse));
                assert!(r.record_delivery(pulse));
                assert!(r.record_eoi(pulse));
            }
            assert!(r.arm(Wake));
            assert!(!r.record_eoi(Boot));
            assert!(!r.record_delivery(Rearm));
            if frame_observed {
                assert!(r.record_delivery(Wake));
                assert!(!r.record_delivery(Wake));
            }
            r.close();
            assert_eq!(r.armed(), None);
            assert_eq!(r.counts(Wake), (usize::from(frame_observed), 0));
            for retired in [Boot, Rearm, Wake] {
                assert!(!r.arm(retired));
                assert!(!r.record_delivery(retired));
                assert!(!r.record_eoi(retired));
            }
            assert_eq!(r.counts(Boot), (1, 1));
            assert_eq!(r.counts(Rearm), (1, 1));
            assert_eq!(r.counts(Wake), (usize::from(frame_observed), 0));
        }
    }

    #[test]
    fn a_parked_idle_wake_requires_fresh_delivery_and_its_own_eoi() {
        for expiry in [false, true] {
            let r = Receipt::new();
            for previous in [Boot, Rearm, Wake] {
                assert!(!r.arm(Repeat));
                assert!(r.arm(previous));
                assert!(r.record_delivery(previous));
                assert!(!r.arm(Repeat));
                assert!(r.record_eoi(previous));
            }
            assert!(r.arm(Repeat));
            assert_eq!(r.armed(), Some(Repeat));
            for vector in [0xf2, 0xf3, 0xf4, 0xff] {
                assert!(!Repeat.accepts(vector, true));
            }
            assert!(!Repeat.accepts(0xf5, false));
            assert!(!r.record_eoi(Repeat));
            if expiry {
                r.close();
                assert!(!r.record_delivery(Repeat));
                assert_eq!(r.counts(Repeat), (0, 0));
            } else {
                assert!(Repeat.accepts(0xf5, true));
                assert!(r.record_delivery(Repeat));
                assert!(!r.record_eoi(Wake));
                assert!(r.record_eoi(Repeat));
                assert_eq!(r.counts(Repeat), (1, 1));
            }
            assert_eq!(r.armed(), None);
            assert_eq!(r.counts(Wake), (1, 1));
            assert!(!r.record_delivery(Repeat));
            assert!(!r.record_eoi(Repeat));
            assert!(!r.arm(Repeat));
        }
    }
}
