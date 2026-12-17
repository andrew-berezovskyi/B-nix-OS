//! One-shot Live Mode handoff and acknowledgement tracking.

use core::num::NonZeroU128;

use crate::{Final, LivePreferences, Model};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Start,
    Cancel,
}

/// Receipt correlation only. The session service independently authorizes
/// requests, authenticates receipts and deduplicates each dispatched ticket.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket {
    request: NonZeroU128,
    attempt: u64,
    phase: Phase,
}

impl Ticket {
    pub const fn request(self) -> NonZeroU128 {
        self.request
    }
    pub const fn attempt(self) -> u64 {
        self.attempt
    }
    pub const fn phase(self) -> Phase {
        self.phase
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StartRequest {
    pub ticket: Ticket,
    pub preferences: LivePreferences,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StartResult {
    Started {
        session: NonZeroU128,
    },
    /// The service attests that this attempt has stopped and cannot create a session.
    Unavailable,
    Uncertain,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CancellationResult {
    StoppedBeforeStart,
    AlreadyStarted { session: NonZeroU128 },
    Uncertain,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Ready,
    Starting,
    Cancelling,
    Unavailable,
    Uncertain,
    Cancelled,
    Started { session: NonZeroU128 },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    NoLiveRequest,
    WrongState,
    StaleTicket,
    AttemptExhausted,
}

pub struct Coordinator {
    request: NonZeroU128,
    attempt: u64,
    preferences: LivePreferences,
    status: Status,
}

impl Coordinator {
    /// Consume a completed Live wizard. The caller assigns an ID never reused
    /// while an earlier service receipt with that ID can arrive.
    pub fn begin(wizard: Model<'_>, request: NonZeroU128) -> Result<Self, Error> {
        let Some(Final::Live(preferences)) = wizard.final_state() else {
            return Err(Error::NoLiveRequest);
        };
        Ok(Self {
            request,
            attempt: 0,
            preferences,
            status: Status::Ready,
        })
    }

    pub const fn status(&self) -> Status {
        self.status
    }

    pub fn start(&mut self) -> Result<StartRequest, Error> {
        if self.status != Status::Ready {
            return Err(Error::WrongState);
        }
        self.start_attempt()
    }

    /// A retry requires an explicit action after the service proved the earlier
    /// attempt is quiescent with no session. Uncertainty is never retryable.
    pub fn retry(&mut self) -> Result<StartRequest, Error> {
        if self.status != Status::Unavailable {
            return Err(Error::WrongState);
        }
        self.start_attempt()
    }

    pub fn cancel(&mut self) -> Result<Option<Ticket>, Error> {
        match self.status {
            Status::Ready | Status::Unavailable => {
                self.status = Status::Cancelled;
                Ok(None)
            }
            Status::Starting => {
                self.status = Status::Cancelling;
                Ok(Some(self.ticket(Phase::Cancel)))
            }
            _ => Err(Error::WrongState),
        }
    }

    /// Record an authenticated session service response for the current attempt.
    pub fn acknowledge_start(&mut self, ticket: Ticket, result: StartResult) -> Result<(), Error> {
        if !matches!(self.status, Status::Starting | Status::Cancelling)
            || ticket != self.ticket(Phase::Start)
        {
            return Err(Error::StaleTicket);
        }
        self.status = match result {
            StartResult::Started { session } => Status::Started { session },
            StartResult::Unavailable if self.status == Status::Cancelling => Status::Cancelled,
            StartResult::Unavailable => Status::Unavailable,
            StartResult::Uncertain => Status::Uncertain,
        };
        Ok(())
    }

    /// A cancellation after startup reports the real session. An ambiguous
    /// response keeps this handoff closed to retries and further dispatch.
    pub fn acknowledge_cancellation(
        &mut self,
        ticket: Ticket,
        result: CancellationResult,
    ) -> Result<(), Error> {
        if self.status != Status::Cancelling || ticket != self.ticket(Phase::Cancel) {
            return Err(Error::StaleTicket);
        }
        self.status = match result {
            CancellationResult::StoppedBeforeStart => Status::Cancelled,
            CancellationResult::AlreadyStarted { session } => Status::Started { session },
            CancellationResult::Uncertain => Status::Uncertain,
        };
        Ok(())
    }

    fn start_attempt(&mut self) -> Result<StartRequest, Error> {
        self.attempt = self.attempt.checked_add(1).ok_or(Error::AttemptExhausted)?;
        self.status = Status::Starting;
        Ok(StartRequest {
            ticket: self.ticket(Phase::Start),
            preferences: self.preferences,
        })
    }

    const fn ticket(&self, phase: Phase) -> Ticket {
        Ticket {
            request: self.request,
            attempt: self.attempt,
            phase,
        }
    }
}

#[cfg(test)]
mod tests;
