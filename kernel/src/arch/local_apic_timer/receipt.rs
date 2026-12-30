//! Six boot pulses retain immutable history. Later directed arms use an exact
//! generation and one reusable four-bit receipt in the same atomic word.
//! Neither an old IRQ nor a parked predecessor can retire the current arm.

use core::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Pulse {
    Boot,
    Rearm,
    Wake,
    Repeat,
    AliasFirst,
    AliasSecond,
    Recall(u32),
}

// Four ordered bits per pulse: arm, IRQ, EOI, masked supervisor retirement.
// A successful EOI by itself cannot authorize a successor or a parked route.
const FIRST_ARM: u64 = 1;
const NEXT_ARM: u64 = 1 << 4;
const NEXT_ARMED: u64 = NEXT_ARM | (NEXT_ARM - 1);
const WAKE_ARM: u64 = 1 << 8;
const WAKE_ARMED: u64 = WAKE_ARM | (WAKE_ARM - 1);
const IDLE_ARM: u64 = 1 << 12;
const IDLE_ARMED: u64 = IDLE_ARM | (IDLE_ARM - 1);
const FIRST_ALIAS: u64 = 1 << 16;
const SECOND_ALIAS: u64 = 1 << 20;
const FIRST_ALIAS_ARMED: u64 = FIRST_ALIAS | (FIRST_ALIAS - 1);
const SECOND_ALIAS_ARMED: u64 = SECOND_ALIAS | (SECOND_ALIAS - 1);
const WATCHDOG_ACK: u64 = 1 << 24;
const CLOSED: u64 = 1 << 31;

// Bits 0..23 remain the immutable boot prefix. Keep WATCHDOG_ACK and CLOSED
// disjoint from both the reusable nibble and the 32-bit generation tag.
const BOOT_RETIRED: u64 = (SECOND_ALIAS << 4) - 1;
const RECALL_ARM: u64 = 1 << 25;
const GENERATION_SHIFT: u32 = 32;
const FIRST_RECALL: u32 = 9;

impl Pulse {
    /// The local timer and the physical message use distinct IDT entries.
    /// A supervisor expiry can close an arm, never earn a wake receipt.
    pub(crate) const fn vector(self) -> u8 {
        match self {
            Self::Boot | Self::Rearm => 0xf2,
            // A fixed IPI carries no generation. This gate is reusable only
            // after the previous exact join and a fresh empty IRR/ISR check.
            Self::Wake | Self::Recall(_) => 0xf3,
            Self::Repeat => 0xf5,
            Self::AliasFirst => 0xf6,
            Self::AliasSecond => 0xf7,
        }
    }

    pub(crate) fn accepts(self, gate: u8, authorized: bool) -> bool {
        gate == self.vector() && authorized
    }

    fn arm_bit(self) -> u64 {
        match self {
            Self::Boot => FIRST_ARM,
            Self::Rearm => NEXT_ARM,
            Self::Wake => WAKE_ARM,
            Self::Repeat => IDLE_ARM,
            Self::AliasFirst => FIRST_ALIAS,
            Self::AliasSecond => SECOND_ALIAS,
            Self::Recall(_) => RECALL_ARM,
        }
    }

    fn prefix(self) -> Option<u64> {
        match self {
            Self::Recall(round) if round >= FIRST_RECALL => {
                Some(BOOT_RETIRED | (u64::from(round) << GENERATION_SHIFT))
            }
            Self::Recall(_) => None,
            _ => Some(self.arm_bit() - 1),
        }
    }

    fn complete(self) -> Option<u64> {
        Some(self.prefix()? | (self.arm_bit() * 15))
    }
}

pub(crate) struct Receipt(AtomicU64);

impl Receipt {
    pub(crate) const fn new() -> Self {
        Self(AtomicU64::new(0))
    }

    fn record(&self, pulse: Pulse, stage: u32) -> bool {
        let Some(prefix) = pulse.prefix() else {
            return false;
        };
        let bit = pulse.arm_bit();
        let before = if stage == 0 {
            match pulse {
                Pulse::Recall(FIRST_RECALL) => BOOT_RETIRED,
                // prefix() rejects rounds below FIRST_RECALL. A successor
                // replaces only the exact prior masked retirement, never EOI.
                Pulse::Recall(round) => {
                    let Some(previous) = Pulse::Recall(round - 1).complete() else {
                        return false;
                    };
                    previous
                }
                _ => prefix,
            }
        } else {
            prefix | (bit * ((1 << stage) - 1))
        };
        let after = prefix | (bit * ((2 << stage) - 1));
        self.0
            .compare_exchange(before, after, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    pub(crate) fn arm(&self, pulse: Pulse) -> bool {
        self.record(pulse, 0)
    }

    fn decode_armed(word: u64) -> Option<Pulse> {
        match word {
            FIRST_ARM => Some(Pulse::Boot),
            NEXT_ARMED => Some(Pulse::Rearm),
            WAKE_ARMED => Some(Pulse::Wake),
            IDLE_ARMED => Some(Pulse::Repeat),
            FIRST_ALIAS_ARMED => Some(Pulse::AliasFirst),
            SECOND_ALIAS_ARMED => Some(Pulse::AliasSecond),
            _ => {
                let pulse = Pulse::Recall((word >> GENERATION_SHIFT) as u32);
                (word == (pulse.prefix()? | RECALL_ARM)).then_some(pulse)
            }
        }
    }

    pub(crate) fn armed(&self) -> Option<Pulse> {
        Self::decode_armed(self.0.load(Ordering::Acquire))
    }

    pub(crate) fn record_delivery(&self, pulse: Pulse) -> bool {
        self.record(pulse, 1)
    }

    pub(crate) fn record_eoi(&self, pulse: Pulse) -> bool {
        self.record(pulse, 2)
    }

    /// Published by the resumed supervisor, never from the interrupt frame.
    /// The exact predecessor includes this generation's device EOI.
    pub(crate) fn retire(&self, pulse: Pulse) -> bool {
        self.record(pulse, 3)
    }

    /// A historical EOI remains observable in counts, but cannot stand in
    /// for the current idle CPU after rearm, a failed successor or closure.
    pub(crate) fn retired(&self, pulse: Pulse) -> bool {
        pulse
            .complete()
            .is_some_and(|word| self.0.load(Ordering::Acquire) == word)
    }

    /// Read the actual per-round hardware-frame and EOI observations. A
    /// complete receipt alone does not authorize the final parked handoff.
    pub(crate) fn counts(&self, pulse: Pulse) -> (usize, usize) {
        let bits = self.0.load(Ordering::Acquire);
        if let Pulse::Recall(round) = pulse
            && (round < FIRST_RECALL || bits >> GENERATION_SHIFT != u64::from(round))
        {
            return (0, 0);
        }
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
                matches!(
                    Self::decode_armed(armed),
                    Some(Pulse::Repeat | Pulse::AliasFirst | Pulse::AliasSecond | Pulse::Recall(_))
                )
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

    fn after_aliases() -> Receipt {
        let receipt = Receipt::new();
        for pulse in [
            Boot,
            Rearm,
            Wake,
            Repeat,
            super::Pulse::AliasFirst,
            super::Pulse::AliasSecond,
        ] {
            assert!(receipt.arm(pulse));
            assert!(receipt.record_delivery(pulse));
            assert!(receipt.record_eoi(pulse));
            assert!(receipt.retire(pulse));
        }
        receipt
    }

    #[test]
    fn reused_wake_gate_keeps_the_boot_prefix_and_requires_a_fresh_ordered_receipt() {
        use super::Pulse::{AliasSecond, Recall};
        assert!(!Receipt::new().arm(Recall(9)));
        let receipt = after_aliases();
        for stale in [0, 7, 8, 10, u32::MAX] {
            assert!(!receipt.arm(Recall(stale)));
        }
        for round in 9..=11 {
            let pulse = Recall(round);
            assert!(receipt.arm(pulse));
            assert!(!receipt.retired(AliasSecond));
            assert_eq!(receipt.armed(), Some(pulse));
            assert!(pulse.accepts(Wake.vector(), true));
            assert!(!pulse.accepts(AliasSecond.vector(), true));
            assert!(!pulse.accepts(Wake.vector(), false));
            assert!(!receipt.record_delivery(Wake));
            assert!(!receipt.record_delivery(Recall(round - 1)));
            assert!(!receipt.record_eoi(pulse));
            assert_eq!(receipt.counts(pulse), (0, 0));
            assert!(receipt.record_delivery(pulse));
            assert!(!receipt.record_delivery(pulse));
            assert!(!receipt.record_eoi(Recall(round + 1)));
            assert!(!receipt.record_watchdog());
            assert!(!receipt.retire(pulse));
            assert!(receipt.record_eoi(pulse));
            assert!(!receipt.arm(Recall(round + 1)));
            assert!(!receipt.retire(Recall(round - 1)));
            assert!(receipt.retire(pulse));
            assert!(receipt.retired(pulse));
            assert!(!receipt.arm(pulse));
            assert_eq!(receipt.counts(pulse), (1, 1));
            assert_eq!(receipt.counts(AliasSecond), (1, 1));
            assert_eq!(receipt.counts(Wake), (1, 1));
            assert_eq!(receipt.counts(Recall(round - 1)), (0, 0));
        }
    }

    #[test]
    fn closed_or_expired_recall_cannot_rearm_and_the_last_round_cannot_wrap() {
        use super::Pulse::Recall;
        for watchdog in [true, false] {
            let receipt = after_aliases();
            assert!(receipt.arm(Recall(9)));
            if watchdog {
                assert!(receipt.record_watchdog());
            } else {
                receipt.close();
            }
            assert_eq!(receipt.watchdog_acknowledged(), watchdog);
            assert_eq!(receipt.armed(), None);
            assert!(!receipt.record_delivery(Recall(9)));
            assert!(!receipt.arm(Recall(10)));
        }
        let last = Recall(u32::MAX);
        let receipt = Receipt(super::AtomicU64::new(
            Recall(u32::MAX - 1).complete().unwrap(),
        ));
        assert!(receipt.arm(last));
        assert!(receipt.record_delivery(last));
        assert!(receipt.record_eoi(last));
        assert!(receipt.retire(last));
        assert!(!receipt.arm(Recall(0)));
        assert!(!receipt.arm(Recall(9)));
        assert!(receipt.retired(last));
    }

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
