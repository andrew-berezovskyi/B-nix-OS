//! Output-local policy for optional decorative rendering effects.

use core::num::NonZeroU64;

use crate::animation::Motion;

pub const MAX_THRESHOLD_MICROS: u32 = 1_000_000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidBudget,
    FrameOrder,
}

/// Supported thresholds and streak lengths for one output. Timings in the
/// gap between the two thresholds neither degrade nor restore effects.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameBudget {
    healthy_micros: u32,
    slow_micros: u32,
    degrade_frames: u8,
    recover_frames: u8,
}

impl FrameBudget {
    pub const fn new(
        healthy_micros: u32,
        slow_micros: u32,
        degrade_frames: u8,
        recover_frames: u8,
    ) -> Result<Self, Error> {
        if healthy_micros == 0
            || healthy_micros >= slow_micros
            || slow_micros > MAX_THRESHOLD_MICROS
            || degrade_frames == 0
            || recover_frames == 0
        {
            return Err(Error::InvalidBudget);
        }
        Ok(Self {
            healthy_micros,
            slow_micros,
            degrade_frames,
            recover_frames,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Preferences {
    pub low_effects: bool,
    pub motion: Motion,
    pub transparency: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Effects {
    pub motion: Motion,
    pub transparency: bool,
    pub blur: bool,
    pub shadows: bool,
}

/// Keep one policy per output lifetime. The presenter owns measurement,
/// frame numbering and pressure signals. These flags cover decoration only;
/// use the same geometry, input targets and functional states at both levels.
pub struct Policy {
    budget: FrameBudget,
    last_sequence: Option<u64>,
    streak: u8,
    constrained: bool,
    memory_pressure: bool,
}

impl Policy {
    pub const fn new(budget: FrameBudget) -> Self {
        Self {
            budget,
            last_sequence: None,
            streak: 0,
            constrained: false,
            memory_pressure: false,
        }
    }

    /// Explicit memory pressure constrains effects immediately. Clearing the
    /// signal only enables recovery after measured healthy presentations.
    pub fn set_memory_pressure(&mut self, pressured: bool) {
        if pressured != self.memory_pressure {
            self.memory_pressure = pressured;
            self.streak = 0;
            if pressured {
                self.constrained = true;
            }
        }
    }

    /// Observe measured render time only for a frame that was presented.
    /// Report unavailable measurements as None. Gaps and missing timing
    /// reset the streak. Stale or repeated sequences change no state, and
    /// sequence wrap requires a new output policy.
    pub fn observe(
        &mut self,
        sequence: u64,
        presented_render_micros: Option<NonZeroU64>,
    ) -> Result<(), Error> {
        if let Some(previous) = self.last_sequence {
            if sequence <= previous {
                return Err(Error::FrameOrder);
            }
            if sequence - previous != 1 {
                self.streak = 0;
            }
        }
        self.last_sequence = Some(sequence);
        let Some(elapsed) = presented_render_micros.filter(|_| !self.memory_pressure) else {
            self.streak = 0;
            return Ok(());
        };

        let (counts, threshold) = if self.constrained {
            (
                elapsed.get() <= u64::from(self.budget.healthy_micros),
                self.budget.recover_frames,
            )
        } else {
            (
                elapsed.get() >= u64::from(self.budget.slow_micros),
                self.budget.degrade_frames,
            )
        };
        if !counts {
            self.streak = 0;
        } else {
            self.streak += 1;
            if self.streak == threshold {
                self.constrained = !self.constrained;
                self.streak = 0;
            }
        }
        Ok(())
    }

    /// User preferences and reported capability can further restrict effects.
    /// A caller with unknown blur support supplies false.
    pub fn effects(&self, preferences: Preferences, blur_supported: bool) -> Effects {
        let low = self.constrained || preferences.low_effects;
        let transparency = !low && preferences.transparency;
        Effects {
            motion: if low {
                Motion::Reduced
            } else {
                preferences.motion
            },
            transparency,
            blur: transparency && blur_supported,
            shadows: !low,
        }
    }
}

#[cfg(test)]
mod tests;
