//! Output-local integer-time visual transitions for the desktop shell.

use crate::{Coverage, Rect, scale::Extent};

pub const MAX_DURATION_MS: u32 = 1000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Motion {
    Full,
    Reduced,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Duration,
    ClockRange,
}

/// A sample in one output coordinate space. Opacity 0 is invisible.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Visual {
    pub bounds: Rect,
    pub opacity: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Sample {
    pub visual: Visual,
    pub damage: Option<Coverage>,
    pub needs_tick: bool,
}

/// A single bounded transition. The caller supplies monotonic milliseconds
/// and retains damage until the changed visual has been presented.
pub struct Transition {
    source: Visual,
    target: Visual,
    current: Visual,
    started_ms: u64,
    duration_ms: u32,
    elapsed_ms: u32,
    motion: Motion,
}

impl Transition {
    pub fn new(
        source: Visual,
        target: Visual,
        started_ms: u64,
        duration_ms: u32,
        motion: Motion,
    ) -> Result<Self, Error> {
        if !(1..=MAX_DURATION_MS).contains(&duration_ms) {
            return Err(Error::Duration);
        }
        if motion == Motion::Full && started_ms.checked_add(u64::from(duration_ms)).is_none() {
            return Err(Error::ClockRange);
        }
        Ok(Self {
            source,
            target,
            current: source,
            started_ms,
            duration_ms,
            elapsed_ms: 0,
            motion,
        })
    }

    /// Rebase on the last sampled visual, rather than jumping to an old
    /// target. A rejected replacement leaves the running transition intact.
    pub fn retarget(
        &mut self,
        target: Visual,
        started_ms: u64,
        duration_ms: u32,
        motion: Motion,
    ) -> Result<(), Error> {
        *self = Self::new(self.current, target, started_ms, duration_ms, motion)?;
        Ok(())
    }

    pub fn sample(&mut self, now_ms: u64, output: Extent) -> Sample {
        self.elapsed_ms = if self.motion == Motion::Reduced || self.source == self.target {
            self.duration_ms
        } else {
            let elapsed = now_ms
                .saturating_sub(self.started_ms)
                .min(u64::from(self.duration_ms)) as u32;
            self.elapsed_ms.max(elapsed)
        };
        let previous = self.current;
        self.current = if self.elapsed_ms == self.duration_ms {
            self.target
        } else {
            smooth_sample(self.source, self.target, self.elapsed_ms, self.duration_ms)
        };
        let damage = if previous == self.current {
            None
        } else {
            union(visible(previous, output), visible(self.current, output))
        };
        Sample {
            visual: self.current,
            damage,
            needs_tick: self.elapsed_ms < self.duration_ms,
        }
    }
}

fn smooth_sample(source: Visual, target: Visual, elapsed: u32, duration: u32) -> Visual {
    // Integer smoothstep: t²(3 - 2t). duration³ is at most 10^9.
    // A coordinate difference is at most u32::MAX, so the i64 product fits.
    let t = i64::from(elapsed);
    let d = i64::from(duration);
    let numerator = t * t * (3 * d - 2 * t);
    let denominator = d * d * d;
    let blend = |a: i64, b: i64| a + (b - a) * numerator / denominator;
    let a = source.bounds;
    let b = target.bounds;
    Visual {
        bounds: Rect {
            x: blend(i64::from(a.x), i64::from(b.x)) as i32,
            y: blend(i64::from(a.y), i64::from(b.y)) as i32,
            width: blend(i64::from(a.width), i64::from(b.width)) as u32,
            height: blend(i64::from(a.height), i64::from(b.height)) as u32,
        },
        opacity: blend(i64::from(source.opacity), i64::from(target.opacity)) as u8,
    }
}

fn visible(visual: Visual, output: Extent) -> Option<Coverage> {
    if visual.opacity == 0 {
        return None;
    }
    let r = visual.bounds;
    let left = i64::from(r.x).max(0);
    let top = i64::from(r.y).max(0);
    let right = (i64::from(r.x) + i64::from(r.width)).min(i64::from(output.width));
    let bottom = (i64::from(r.y) + i64::from(r.height)).min(i64::from(output.height));
    (left < right && top < bottom).then(|| Coverage {
        x: left as u32,
        y: top as u32,
        width: (right - left) as u32,
        height: (bottom - top) as u32,
    })
}

fn union(a: Option<Coverage>, b: Option<Coverage>) -> Option<Coverage> {
    match (a, b) {
        (Some(a), Some(b)) => {
            let x = a.x.min(b.x);
            let y = a.y.min(b.y);
            let right = (a.x + a.width).max(b.x + b.width);
            let bottom = (a.y + a.height).max(b.y + b.height);
            Some(Coverage {
                x,
                y,
                width: right - x,
                height: bottom - y,
            })
        }
        _ => a.or(b),
    }
}

#[cfg(test)]
mod tests;
