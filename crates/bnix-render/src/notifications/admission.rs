//! Bounded sliding-window admission for authenticated notification sources.

use core::num::NonZeroU64;

use super::{Error as InboxError, Inbox, NoticeId, SourceId};

pub const MAX_TRACKED_SOURCES: usize = 32;
pub const MAX_BURST: usize = 8;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Policy {
    window_ticks: NonZeroU64,
    burst: usize,
}

impl Policy {
    /// Use one consistent caller-defined tick unit for the whole session.
    pub const fn new(window_ticks: NonZeroU64, burst: usize) -> Option<Self> {
        if burst == 0 || burst > MAX_BURST {
            return None;
        }
        Some(Self {
            window_ticks,
            burst,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    ClockRegression,
    RateLimit,
    SourceCapacity,
    Inbox(InboxError),
}

#[derive(Clone, Copy)]
struct Window {
    source: SourceId,
    ticks: [u64; MAX_BURST],
    len: usize,
}

impl Window {
    fn new(source: SourceId) -> Self {
        Self {
            source,
            ticks: [0; MAX_BURST],
            len: 0,
        }
    }

    fn expired(&self, now: u64, window_ticks: NonZeroU64) -> usize {
        // Valid observations are monotonic, so each stored tick is at most now.
        self.ticks[..self.len].partition_point(|&tick| now - tick >= window_ticks.get())
    }
}

/// Keep one limiter for the authenticated session. Source identity must remain
/// stable across reconnects; discarding or clearing inbox history has no
/// effect on the limiter. Route untrusted posts through this admission API.
pub struct Admission {
    policy: Policy,
    last_tick: Option<u64>,
    sources: [Option<Window>; MAX_TRACKED_SOURCES],
}

impl Admission {
    pub const fn new(policy: Policy) -> Self {
        Self {
            policy,
            last_tick: None,
            sources: [None; MAX_TRACKED_SOURCES],
        }
    }

    /// Check and post a notice in one operation. Rejected inbox posts consume
    /// no quota. Every non-regressing observation advances the clock, even if
    /// its notice is refused. Expired entries can be reused for other sources.
    pub fn post(
        &mut self,
        inbox: &mut Inbox,
        tick: u64,
        source: SourceId,
        title: &str,
        body: &str,
    ) -> Result<NoticeId, Error> {
        if self.last_tick.is_some_and(|previous| tick < previous) {
            return Err(Error::ClockRegression);
        }
        self.last_tick = Some(tick);
        let window_ticks = self.policy.window_ticks;
        let index = self
            .sources
            .iter()
            .position(|entry| entry.as_ref().is_some_and(|window| window.source == source))
            .or_else(|| {
                self.sources.iter().position(|entry| {
                    entry
                        .as_ref()
                        .is_none_or(|window| window.expired(tick, window_ticks) == window.len)
                })
            })
            .ok_or(Error::SourceCapacity)?;
        let mut window = self.sources[index]
            .filter(|window| window.source == source)
            .unwrap_or_else(|| Window::new(source));
        let expired = window.expired(tick, window_ticks);
        let remaining = window.len - expired;
        if remaining == self.policy.burst {
            return Err(Error::RateLimit);
        }
        let id = inbox.post(source, title, body).map_err(Error::Inbox)?;
        window.ticks.copy_within(expired..window.len, 0);
        window.ticks[remaining] = tick;
        window.len = remaining + 1;
        self.sources[index] = Some(window);
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(raw: u64) -> SourceId {
        SourceId::new(NonZeroU64::new(raw).unwrap())
    }

    fn limit(burst: usize) -> Admission {
        Admission::new(Policy::new(NonZeroU64::new(10).unwrap(), burst).unwrap())
    }

    #[test]
    fn rolling_quota_survives_dismiss_and_clear_with_an_exact_expiry_boundary() {
        let mut inbox = Inbox::new();
        let mut admission = limit(2);
        let origin = source(1);
        let first = admission.post(&mut inbox, 0, origin, "First", "").unwrap();
        assert!(inbox.dismiss(first));
        admission.post(&mut inbox, 8, origin, "Second", "").unwrap();
        inbox.dismiss_all();
        assert_eq!(
            admission.post(&mut inbox, 9, origin, "Flood", ""),
            Err(Error::RateLimit)
        );
        admission
            .post(&mut inbox, 9, source(2), "Other source", "")
            .unwrap();
        admission
            .post(&mut inbox, 10, origin, "First tick expired", "")
            .unwrap();
        assert_eq!(
            admission.post(&mut inbox, 10, origin, "No fixed-window burst", ""),
            Err(Error::RateLimit)
        );
        admission
            .post(&mut inbox, 18, origin, "Second tick expired", "")
            .unwrap();
    }

    #[test]
    fn full_source_table_refuses_new_sources_and_reclaims_expired_counters() {
        let mut inbox = Inbox::new();
        let mut admission = limit(2);
        for index in 1..=MAX_TRACKED_SOURCES as u64 {
            admission
                .post(&mut inbox, 5, source(index), "Notice", "")
                .unwrap();
            inbox.dismiss_all();
        }
        let new = source(MAX_TRACKED_SOURCES as u64 + 1);
        assert_eq!(
            admission.post(&mut inbox, 12, new, "Table full", ""),
            Err(Error::SourceCapacity)
        );
        admission
            .post(&mut inbox, 12, source(2), "Existing source", "")
            .unwrap();
        admission
            .post(&mut inbox, 15, new, "Expired entry reused", "")
            .unwrap();
        admission
            .post(&mut inbox, 15, source(2), "Oldest tick expired", "")
            .unwrap();
        assert_eq!(
            admission.post(&mut inbox, 15, source(2), "Live accounting survives", ""),
            Err(Error::RateLimit)
        );
    }

    #[test]
    fn clock_regressions_and_rejected_inbox_posts_do_not_consume_quota() {
        let mut inbox = Inbox::new();
        let mut admission = limit(1);
        let origin = source(1);
        assert_eq!(Policy::new(NonZeroU64::MIN, 0), None);
        assert_eq!(Policy::new(NonZeroU64::MIN, MAX_BURST + 1), None);

        assert_eq!(
            admission.post(&mut inbox, u64::MAX - 10, origin, "", ""),
            Err(Error::Inbox(InboxError::Text))
        );
        assert_eq!(
            admission.post(&mut inbox, u64::MAX - 11, origin, "Backward", ""),
            Err(Error::ClockRegression)
        );
        admission
            .post(&mut inbox, u64::MAX - 10, origin, "Still admitted", "")
            .unwrap();
        assert_eq!(
            admission.post(&mut inbox, u64::MAX - 1, origin, "Before expiry", ""),
            Err(Error::RateLimit)
        );
        admission
            .post(&mut inbox, u64::MAX, origin, "At expiry", "")
            .unwrap();
        assert_eq!(
            admission.post(&mut inbox, u64::MAX, origin, "Same tick", ""),
            Err(Error::RateLimit)
        );
    }
}
