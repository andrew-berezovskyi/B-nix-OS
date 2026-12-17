//! Portable Hybrid boot/Welcome presentation over the approved leaf contour.
//!
//! The approved leaf path is available as bounded arc-length samples. This
//! module owns no pixels, clock, measurement source, or readiness authority.

use crate::animation::Motion;

pub mod leaf;
pub mod stroke;

pub const CONTOUR_UNITS: u16 = 10_000;
pub const SWEEP_PERIOD_MS: u64 = 2400;
pub const SWEEP_LENGTH: u16 = 1600;
pub const SETTLE_MS: u64 = 160;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Segment {
    /// Inclusive normalized distance from the approved path origin.
    pub start: u16,
    /// Exclusive normalized distance, at most `CONTOUR_UNITS`.
    pub end: u16,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Contour {
    ranges: [Segment; 2],
    count: usize,
}

impl Contour {
    /// Traversal order follows the path, including the closed-path seam.
    pub fn segments(&self) -> &[Segment] {
        &self.ranges[..self.count]
    }

    fn prefix(end: u16) -> Self {
        let mut contour = Self::default();
        if end != 0 {
            contour.push(Segment { start: 0, end });
        }
        contour
    }

    fn sweep(start: u16) -> Self {
        let mut contour = Self::default();
        let end = start + SWEEP_LENGTH;
        contour.push(Segment {
            start,
            end: end.min(CONTOUR_UNITS),
        });
        if end > CONTOUR_UNITS {
            contour.push(Segment {
                start: 0,
                end: end - CONTOUR_UNITS,
            });
        }
        contour
    }

    fn push(&mut self, segment: Segment) {
        self.ranges[self.count] = segment;
        self.count += 1;
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage {
    Waiting,
    Settling,
    Revealed,
    Halted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Frame {
    pub stage: Stage,
    pub contour: Contour,
    pub leaf_opacity: u8,
    pub needs_tick: bool,
}

impl Frame {
    /// Reveal the ready surface immediately. Settling is a visual overlay,
    /// never a wait condition for native input or readiness.
    pub const fn can_reveal(self) -> bool {
        matches!(self.stage, Stage::Settling | Stage::Revealed)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    ClockRegression,
    InvalidMeasurement,
    MeasurementRegression,
    ChangedTotal,
    Terminal,
}

#[derive(Clone, Copy)]
enum State {
    Indeterminate,
    Measured { complete: u64, total: u64 },
    Settling { started_ms: u64, contour: Contour },
    Revealed,
    Halted,
}

pub struct BootContour {
    first_ms: u64,
    last_ms: u64,
    motion: Motion,
    state: State,
}

impl BootContour {
    pub const fn new(started_ms: u64, motion: Motion) -> Self {
        Self {
            first_ms: started_ms,
            last_ms: started_ms,
            motion,
            state: State::Indeterminate,
        }
    }

    /// Report work units from one real operation with a fixed nonzero total.
    /// A completed measurement does not authorize reveal.
    pub fn measure(&mut self, complete: u64, total: u64, now_ms: u64) -> Result<(), Error> {
        self.check_time(now_ms)?;
        if total == 0 || complete > total {
            return Err(Error::InvalidMeasurement);
        }
        match self.state {
            State::Indeterminate => (),
            State::Measured {
                complete: previous,
                total: known,
            } => {
                if total != known {
                    return Err(Error::ChangedTotal);
                }
                if complete < previous {
                    return Err(Error::MeasurementRegression);
                }
            }
            _ => return Err(Error::Terminal),
        }
        self.last_ms = now_ms;
        self.state = State::Measured { complete, total };
        Ok(())
    }

    /// The session declares real readiness. Full Motion freezes the current
    /// contour and briefly fades it without delaying the underlying reveal.
    pub fn ready(&mut self, now_ms: u64) -> Result<(), Error> {
        self.check_time(now_ms)?;
        let (contour, _) = self.waiting_frame(now_ms).ok_or(Error::Terminal)?;
        self.last_ms = now_ms;
        self.state = if self.motion == Motion::Reduced || now_ms.checked_add(SETTLE_MS).is_none() {
            State::Revealed
        } else {
            State::Settling {
                started_ms: now_ms,
                contour,
            }
        };
        Ok(())
    }

    /// Stop motion for cancellation or diagnostics. This signal never reveals
    /// a new surface and discards a running settle overlay.
    pub fn halt(&mut self, now_ms: u64) -> Result<(), Error> {
        self.check_time(now_ms)?;
        if matches!(self.state, State::Halted | State::Revealed) {
            return Err(Error::Terminal);
        }
        self.last_ms = now_ms;
        self.state = State::Halted;
        Ok(())
    }

    pub fn sample(&mut self, now_ms: u64) -> Result<Frame, Error> {
        self.check_time(now_ms)?;
        self.last_ms = now_ms;
        if let Some((contour, needs_tick)) = self.waiting_frame(now_ms) {
            return Ok(Frame {
                stage: Stage::Waiting,
                contour,
                leaf_opacity: 255,
                needs_tick,
            });
        }
        if let State::Settling {
            started_ms,
            contour,
        } = self.state
        {
            let elapsed = now_ms - started_ms;
            if elapsed < SETTLE_MS {
                let leaf_opacity = (255 * (SETTLE_MS - elapsed)).div_ceil(SETTLE_MS) as u8;
                return Ok(Frame {
                    stage: Stage::Settling,
                    contour,
                    leaf_opacity,
                    needs_tick: true,
                });
            }
            self.state = State::Revealed;
        }
        let halted = matches!(self.state, State::Halted);
        Ok(Frame {
            stage: if halted {
                Stage::Halted
            } else {
                Stage::Revealed
            },
            contour: Contour::default(),
            leaf_opacity: if halted { 255 } else { 0 },
            needs_tick: false,
        })
    }

    fn waiting_frame(&self, now_ms: u64) -> Option<(Contour, bool)> {
        match self.state {
            State::Indeterminate if self.motion == Motion::Full => {
                let elapsed = (now_ms - self.first_ms) % SWEEP_PERIOD_MS;
                let start = (elapsed * u64::from(CONTOUR_UNITS) / SWEEP_PERIOD_MS) as u16;
                Some((Contour::sweep(start), true))
            }
            State::Indeterminate => Some((Contour::default(), false)),
            State::Measured { complete, total } => {
                let end =
                    (u128::from(complete) * u128::from(CONTOUR_UNITS) / u128::from(total)) as u16;
                Some((Contour::prefix(end), false))
            }
            _ => None,
        }
    }

    fn check_time(&self, now_ms: u64) -> Result<(), Error> {
        if now_ms < self.last_ms {
            return Err(Error::ClockRegression);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
