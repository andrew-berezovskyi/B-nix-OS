//! Offline update-check timing and result ownership.

use core::num::NonZeroU64;

/// Monotonic clock tick. The caller uses the same units for intervals.
pub type Tick = u64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Policy {
    ManualOnly,
    Periodic { interval: NonZeroU64 },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Trigger {
    Manual,
    Automatic,
}

/// Identifies one request within a caller-owned scheduler session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket {
    session: NonZeroU64,
    generation: u64,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Status<T, F> {
    Idle,
    Checking {
        ticket: Ticket,
        at: Tick,
        trigger: Trigger,
    },
    Failed {
        at: Tick,
        error: F,
    },
    Checked {
        at: Tick,
        result: T,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    ClockRegression,
    Busy,
    StaleTicket,
    TicketExhausted,
}

/// Manages one check at a time without dispatching or authenticating it.
/// Each session ID must be unique among schedulers whose tickets can still
/// reach this service, including a scheduler replaced after a restart.
pub struct Scheduler<T, F> {
    session: NonZeroU64,
    generation: u64,
    policy: Policy,
    now: Tick,
    anchor: Tick,
    status: Status<T, F>,
}

impl<T, F> Scheduler<T, F> {
    pub const fn new(session: NonZeroU64, now: Tick, policy: Policy) -> Self {
        Self {
            session,
            generation: 0,
            policy,
            now,
            anchor: now,
            status: Status::Idle,
        }
    }

    pub fn status(&self) -> &Status<T, F> {
        &self.status
    }

    /// Next representable automatic deadline when no request is outstanding.
    pub fn next_automatic_check(&self) -> Option<Tick> {
        if matches!(self.status, Status::Checking { .. }) {
            return None;
        }
        match self.policy {
            Policy::ManualOnly => None,
            Policy::Periodic { interval } => self.anchor.checked_add(interval.get()),
        }
    }

    /// A changed policy resets the waiting interval. In-flight work keeps its
    /// original trigger and may still report a result against its ticket.
    pub fn set_policy(&mut self, now: Tick, policy: Policy) -> Result<(), Error> {
        self.check_clock(now)?;
        if self.policy != policy {
            self.anchor = now;
            self.policy = policy;
        }
        self.now = now;
        Ok(())
    }

    pub fn poll(&mut self, now: Tick) -> Result<Option<Ticket>, Error> {
        self.check_clock(now)?;
        if self.next_automatic_check().is_some_and(|due| now >= due) {
            return self.start(now, Trigger::Automatic).map(Some);
        }
        self.now = now;
        Ok(None)
    }

    pub fn request_manual(&mut self, now: Tick) -> Result<Ticket, Error> {
        self.check_clock(now)?;
        self.start(now, Trigger::Manual)
    }

    /// A successful check records exactly the caller's supplied result.
    /// Consumers should only pass results from validated catalogue processing.
    pub fn complete(
        &mut self,
        now: Tick,
        ticket: Ticket,
        outcome: Result<T, F>,
    ) -> Result<(), Error> {
        self.check_request(now, ticket)?;
        self.status = match outcome {
            Ok(result) => Status::Checked { at: now, result },
            Err(error) => Status::Failed { at: now, error },
        };
        self.record_finish(now);
        Ok(())
    }

    /// Invalidate an outstanding ticket and schedule another interval.
    /// The caller separately stops any actual work associated with the ticket.
    pub fn cancel(&mut self, now: Tick, ticket: Ticket) -> Result<(), Error> {
        self.check_request(now, ticket)?;
        self.status = Status::Idle;
        self.record_finish(now);
        Ok(())
    }

    fn check_clock(&self, now: Tick) -> Result<(), Error> {
        if now < self.now {
            return Err(Error::ClockRegression);
        }
        Ok(())
    }

    fn check_request(&self, now: Tick, ticket: Ticket) -> Result<(), Error> {
        self.check_clock(now)?;
        if !matches!(self.status, Status::Checking { ticket: active, .. } if ticket == active) {
            return Err(Error::StaleTicket);
        }
        Ok(())
    }

    fn record_finish(&mut self, now: Tick) {
        self.now = now;
        self.anchor = now;
    }

    fn start(&mut self, now: Tick, trigger: Trigger) -> Result<Ticket, Error> {
        if matches!(self.status, Status::Checking { .. }) {
            return Err(Error::Busy);
        }
        let generation = self
            .generation
            .checked_add(1)
            .ok_or(Error::TicketExhausted)?;
        let ticket = Ticket {
            session: self.session,
            generation,
        };
        self.generation = generation;
        self.now = now;
        self.status = Status::Checking {
            ticket,
            at: now,
            trigger,
        };
        Ok(ticket)
    }
}

#[cfg(test)]
mod tests;
