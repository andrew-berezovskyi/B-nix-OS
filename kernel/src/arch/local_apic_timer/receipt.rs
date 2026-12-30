//! Two supervisor one-shots and four directed pulses on the same parked owner.
//! Each transition sets a distinct bit. A later arm cannot erase an earlier
//! receipt even when the BSP samples a slot during its successor window.

use core::sync::atomic::{AtomicU32, Ordering};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Pulse {
    Boot,
    Rearm,
    Wake,
    Repeat,
    AliasFirst,
    AliasSecond,
}

// Four ordered bits per pulse: arm, IRQ, EOI, masked supervisor retirement.
// A successful EOI by itself cannot authorize a successor or a parked route.
const FIRST_ARM: u32 = 1;
const NEXT_ARM: u32 = 1 << 4;
const NEXT_ARMED: u32 = NEXT_ARM | (NEXT_ARM - 1);
const WAKE_ARM: u32 = 1 << 8;
const WAKE_ARMED: u32 = WAKE_ARM | (WAKE_ARM - 1);
const IDLE_ARM: u32 = 1 << 12;
const IDLE_ARMED: u32 = IDLE_ARM | (IDLE_ARM - 1);
const FIRST_ALIAS: u32 = 1 << 16;
const SECOND_ALIAS: u32 = 1 << 20;
const FIRST_ALIAS_ARMED: u32 = FIRST_ALIAS | (FIRST_ALIAS - 1);
const SECOND_ALIAS_ARMED: u32 = SECOND_ALIAS | (SECOND_ALIAS - 1);
const WATCHDOG_ACK: u32 = 1 << 24;
const CLOSED: u32 = 1 << 31;

impl Pulse {
    /// The local timer and the physical message use distinct IDT entries.
    /// A supervisor expiry can close an arm, never earn a wake receipt.
    pub(crate) const fn vector(self) -> u8 {
        match self {
            Self::Boot | Self::Rearm => 0xf2,
            Self::Wake => 0xf3,
            Self::Repeat => 0xf5,
            Self::AliasFirst => 0xf6,
            Self::AliasSecond => 0xf7,
        }
    }

    pub(crate) fn accepts(self, gate: u8, authorized: bool) -> bool {
        gate == self.vector() && authorized
    }

    fn arm_bit(self) -> u32 {
        match self {
            Self::Boot => FIRST_ARM,
            Self::Rearm => NEXT_ARM,
            Self::Wake => WAKE_ARM,
            Self::Repeat => IDLE_ARM,
            Self::AliasFirst => FIRST_ALIAS,
            Self::AliasSecond => SECOND_ALIAS,
        }
    }
}

pub(crate) struct Receipt(AtomicU32);

impl Receipt {
    pub(crate) const fn new() -> Self {
        Self(AtomicU32::new(0))
    }

    fn record(&self, bit: u32) -> bool {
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
            FIRST_ALIAS_ARMED => Some(Pulse::AliasFirst),
            SECOND_ALIAS_ARMED => Some(Pulse::AliasSecond),
            _ => None,
        }
    }

    pub(crate) fn record_delivery(&self, pulse: Pulse) -> bool {
        self.record(pulse.arm_bit() << 1)
    }

    pub(crate) fn record_eoi(&self, pulse: Pulse) -> bool {
        self.record(pulse.arm_bit() << 2)
    }

    /// Published by the resumed supervisor, never from the interrupt frame.
    /// The exact predecessor includes this generation's device EOI.
    pub(crate) fn retire(&self, pulse: Pulse) -> bool {
        self.record(pulse.arm_bit() << 3)
    }

    /// A historical EOI remains observable in counts, but cannot stand in
    /// for the current idle CPU after rearm, a failed successor or closure.
    pub(crate) fn retired(&self, pulse: Pulse) -> bool {
        self.0.load(Ordering::Acquire) == (pulse.arm_bit() << 4) - 1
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
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |armed| {
                matches!(armed, IDLE_ARMED | FIRST_ALIAS_ARMED | SECOND_ALIAS_ARMED)
                    .then_some(armed | WATCHDOG_ACK | CLOSED)
            })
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
    fn later_invalidations_need_new_frames_eois_and_exact_parked_restoration() {
        use super::Pulse::{AliasFirst, AliasSecond};
        let r = Receipt::new();
        for previous in [Boot, Rearm, Wake, Repeat] {
            assert!(!r.arm(AliasFirst));
            assert!(r.arm(previous));
            assert!(r.record_delivery(previous));
            assert!(r.record_eoi(previous));
            assert!(!r.arm(AliasFirst));
            assert!(r.retire(previous));
        }
        assert!(!r.arm(AliasSecond));
        for pulse in [AliasFirst, AliasSecond] {
            assert!(r.arm(pulse));
            assert!(!r.retired(Repeat));
            assert_eq!(r.armed(), Some(pulse));
            assert!(!pulse.accepts(Repeat.vector(), true));
            assert!(!pulse.accepts(pulse.vector(), false));
            assert!(pulse.accepts(pulse.vector(), true));
            assert!(!r.record_delivery(Repeat));
            assert!(r.record_delivery(pulse));
            assert!(!r.record_watchdog());
            assert!(!r.record_eoi(Repeat));
            assert!(r.record_eoi(pulse));
            assert!(!r.retired(pulse));
            assert!(r.retire(pulse));
            assert!(r.retired(pulse));
            assert!(!r.arm(pulse));
            assert_eq!(r.counts(pulse), (1, 1));
        }
        assert_ne!(AliasFirst.vector(), AliasSecond.vector());
        assert!(!AliasSecond.accepts(AliasFirst.vector(), true));
        assert_eq!(r.counts(Repeat), (1, 1));
    }

    #[test]
    fn neither_alias_watchdog_can_authorize_success_or_the_next_arm() {
        use super::Pulse::{AliasFirst, AliasSecond};
        for last in [AliasFirst, AliasSecond] {
            let r = Receipt::new();
            for pulse in [Boot, Rearm, Wake, Repeat, AliasFirst, AliasSecond] {
                assert!(r.arm(pulse));
                if pulse == last {
                    assert!(r.record_watchdog());
                    assert!(r.watchdog_acknowledged());
                    assert!(!r.record_delivery(pulse));
                    assert_eq!(r.counts(pulse), (0, 0));
                    assert!(!r.retire(pulse));
                    assert!(!r.arm(AliasSecond));
                    break;
                }
                assert!(r.record_delivery(pulse));
                assert!(r.record_eoi(pulse));
                assert!(r.retire(pulse));
            }
        }
    }

    #[test]
    fn exact_parked_retirement_is_distinct_from_the_irq_and_eoi() {
        let r = Receipt::new();
        for (pulse, next) in [(Boot, Rearm), (Rearm, Wake), (Wake, Repeat), (Repeat, Boot)] {
            assert!(!r.retire(pulse));
            assert!(r.arm(pulse));
            assert!(!r.retire(pulse));
            assert!(r.record_delivery(pulse));
            assert!(!r.retire(pulse));
            assert!(r.record_eoi(pulse));
            assert_eq!(r.counts(pulse), (1, 1));
            assert!(!r.retired(pulse));
            assert!(!r.arm(next));
            assert!(!r.retire(next));
            assert!(r.retire(pulse));
            assert!(!r.retire(pulse));
            assert!(r.retired(pulse));
            assert!(!r.retired(next));
        }
        r.close();
        assert!(!r.retired(Boot) && !r.retired(Repeat));
        assert_eq!(r.counts(Boot), (1, 1));
        assert!(!r.arm(Boot));
    }

    #[test]
    fn failed_restoration_after_eoi_cannot_retire_or_advance() {
        let r = Receipt::new();
        assert!(r.arm(Boot));
        assert!(r.record_delivery(Boot));
        assert!(r.record_eoi(Boot));
        r.close();
        assert_eq!(r.counts(Boot), (1, 1));
        assert!(!r.retire(Boot));
        assert!(!r.retired(Boot));
        assert!(!r.arm(Rearm));
    }

    #[test]
    fn closing_after_eoi_revokes_every_parked_predecessor() {
        let phases = [Boot, Rearm, Wake, Repeat];
        for (index, current) in phases.into_iter().enumerate() {
            let r = Receipt::new();
            for prior in &phases[..index] {
                assert!(r.arm(*prior));
                assert!(r.record_delivery(*prior));
                assert!(r.record_eoi(*prior));
                assert!(r.retire(*prior));
                assert!(r.retired(*prior));
            }
            assert!(r.arm(current));
            for pulse in phases {
                assert!(!r.retired(pulse));
            }
            assert!(r.record_delivery(current));
            assert!(r.record_eoi(current));
            // A complete IRQ and EOI do not prove a masked supervisor return.
            assert!(!r.record_watchdog());
            r.close();
            assert_eq!(r.armed(), None);
            for (i, pulse) in phases.into_iter().enumerate() {
                let seen = usize::from(i <= index);
                assert_eq!(r.counts(pulse), (seen, seen));
                assert!(!r.retired(pulse));
                assert!(!r.retire(pulse));
                assert!(!r.arm(pulse));
            }
            assert!(!r.watchdog_acknowledged());
        }
    }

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
                assert!(r.retire(pulse));
            }
            assert!(!r.record_watchdog());
            assert!(r.arm(Repeat));
            match outcome {
                0 => r.close(),
                1 => {
                    assert!(r.record_watchdog());
                    // Check before close(): the fallback itself must be terminal.
                    assert!(r.watchdog_acknowledged());
                    assert_eq!(r.armed(), None);
                    for pulse in [Boot, Rearm, Wake, Repeat] {
                        assert!(!r.retired(pulse));
                        assert!(!r.record_delivery(pulse));
                        assert!(!r.record_eoi(pulse));
                        assert!(!r.retire(pulse));
                        assert!(!r.arm(pulse));
                    }
                }
                _ => {
                    assert!(r.record_delivery(Repeat));
                    assert!(!r.record_watchdog());
                    assert!(r.record_eoi(Repeat));
                    assert!(r.retire(Repeat));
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
        assert!(r.retire(Boot));
        assert_eq!(r.counts(Boot), (1, 1));
        assert_eq!(r.counts(Rearm), (0, 0));
    }

    #[test]
    fn exact_second_receipt_preserves_the_first_and_rejects_replay() {
        let r = Receipt::new();
        assert!(r.arm(Boot));
        assert!(r.record_delivery(Boot));
        assert!(r.record_eoi(Boot));
        assert!(r.retire(Boot));
        assert!(r.arm(Rearm));
        assert!(!r.retired(Boot));
        assert_eq!(r.armed(), Some(Rearm));
        assert_eq!(r.counts(Boot), (1, 1));
        assert!(!r.record_delivery(Boot));
        assert!(!r.record_eoi(Boot));
        assert!(!r.record_eoi(Rearm));
        assert!(r.record_delivery(Rearm));
        assert_eq!(r.counts(Rearm), (1, 0));
        assert!(r.record_eoi(Rearm));
        assert!(r.retire(Rearm));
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
        assert!(r.retire(Boot));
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
    fn third_vector_needs_both_prior_retirements_and_cannot_reuse_either_timer() {
        let r = Receipt::new();
        for prior in [Boot, Rearm] {
            assert!(!r.arm(Wake));
            assert!(r.arm(prior));
            assert!(!r.record_delivery(Wake));
            assert!(r.record_delivery(prior));
            assert!(!r.arm(Wake));
            assert!(r.record_eoi(prior));
            assert!(r.retire(prior));
        }
        assert_eq!(r.counts(Wake), (0, 0));
        assert!(r.arm(Wake));
        assert_eq!(r.armed(), Some(Wake));
        assert!(!r.record_delivery(Rearm));
        assert!(!r.record_eoi(Wake));
        assert!(r.record_delivery(Wake));
        assert!(!r.record_eoi(Rearm));
        assert!(r.record_eoi(Wake));
        assert!(r.retire(Wake));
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
                assert!(r.retire(pulse));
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
                assert!(r.retire(previous));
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
                assert!(r.retire(Repeat));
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
