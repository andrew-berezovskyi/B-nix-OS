//! Offline handoff from a confirmed installer plan to an authorized service.

use core::num::{NonZeroU64, NonZeroU128};

use crate::{Fixture, Model, Plan, Screen, capacity, inventory};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Revalidate,
    Execute,
    Cancel,
    Reconcile,
}

/// A response key for one operation, approved fixture, phase, and optional lease.
/// The service authenticates the sender independently.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket {
    operation: NonZeroU128,
    fixture: Fixture,
    phase: Phase,
    lease: Option<NonZeroU128>,
}

impl Ticket {
    pub const fn operation(self) -> NonZeroU128 {
        self.operation
    }
    pub const fn fixture(self) -> Fixture {
        self.fixture
    }
    pub const fn phase(self) -> Phase {
        self.phase
    }
    pub const fn lease(self) -> Option<NonZeroU128> {
        self.lease
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Revalidation {
    Denied,
    Granted {
        observed: Fixture,
        lease: NonZeroU128,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExecutionResult {
    ReportedCompletion,
    Failed,
    Uncertain,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CancellationResult {
    StoppedBeforeActivation,
    Uncertain,
}

/// Conclusive service evidence for the original operation. Until the service
/// can attest one of these results, the coordinator remains in reconciliation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReconciliationResult {
    DurablyActivated,
    QuiescentWithoutActivation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    TargetRejected,
    TargetChanged,
    CancelledBeforeDispatch,
    ExecutorReportedCancellation,
    ExecutorReportedCompletion,
    ExecutorReportedFailure,
    ReconciledActivation,
    ReconciledWithoutActivation,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Revalidating,
    Ready { lease: NonZeroU128 },
    Running { lease: NonZeroU128 },
    Cancelling { lease: NonZeroU128 },
    Reconciling { lease: NonZeroU128 },
    Finished(Outcome),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    NoApproval,
    WrongState,
    StaleTicket,
    Capacity(capacity::Error),
    Inventory(inventory::Error),
}

/// The latest measured work counts supplied by the executor for this operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Progress {
    pub completed: u64,
    pub total: NonZeroU64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProgressError {
    StaleTicket,
    AboveTotal,
    TotalChanged,
    NonIncreasing,
}

/// Tracks confirmed planning metadata and service acknowledgements. The caller
/// dispatches each returned ticket once, against its own authorized service.
pub struct Coordinator<'a> {
    operation: NonZeroU128,
    plan: Plan<'a>,
    state: Status,
    progress: Option<Progress>,
}

/// An execution ticket paired with the exact checked inventory byte slices.
pub struct VerifiedExecution<'a> {
    ticket: Ticket,
    inventory: inventory::Inventory<'a>,
    fit: capacity::Fit,
}

impl<'a> VerifiedExecution<'a> {
    pub const fn ticket(&self) -> Ticket {
        self.ticket
    }

    pub const fn fit(&self) -> capacity::Fit {
        self.fit
    }

    pub(crate) const fn reserve(&self) -> u64 {
        self.inventory.reserved_bytes
    }

    pub fn files(&self) -> impl Iterator<Item = (inventory::FileSpec, &'a [u8])> + '_ {
        self.inventory
            .expected
            .iter()
            .copied()
            .zip(self.inventory.staged.iter().map(|file| file.bytes))
    }
}

impl<'a> Coordinator<'a> {
    /// Consume a still-confirmed wizard. The authorized caller allocates an
    /// operation ID never reused while any older receipt may be delivered.
    pub fn begin(wizard: Model<'a>, operation: NonZeroU128) -> Result<Self, Error> {
        if wizard.screen() != Screen::Execution {
            return Err(Error::NoApproval);
        }
        let plan = wizard.plan().ok_or(Error::NoApproval)?;
        Ok(Self {
            operation,
            plan,
            state: Status::Revalidating,
            progress: None,
        })
    }

    pub const fn status(&self) -> Status {
        self.state
    }
    pub const fn plan(&self) -> &Plan<'a> {
        &self.plan
    }

    /// The last accepted observation, retained after cancellation or completion.
    pub const fn progress(&self) -> Option<Progress> {
        self.progress
    }

    pub fn revalidation_ticket(&self) -> Option<Ticket> {
        (self.state == Status::Revalidating).then(|| self.ticket(Phase::Revalidate, None))
    }

    /// Granted attests the exact fixture under a live exclusive service lease.
    pub fn revalidate(&mut self, ticket: Ticket, result: Revalidation) -> Result<(), Error> {
        if self.revalidation_ticket() != Some(ticket) {
            return Err(Error::StaleTicket);
        }
        self.state = match result {
            Revalidation::Granted { observed, lease } if observed == self.plan.fixture => {
                Status::Ready { lease }
            }
            Revalidation::Granted { .. } => Status::Finished(Outcome::TargetChanged),
            Revalidation::Denied => Status::Finished(Outcome::TargetRejected),
        };
        Ok(())
    }

    /// Issue the one execution request after checking the installed footprint
    /// against the approved and revalidated fixture. The authorized caller
    /// supplies estimates for its actual selected artifacts and storage
    /// layout. The service keeps the exact lease alive through execution.
    pub fn start(&mut self, estimate: capacity::Estimate) -> Result<Ticket, Error> {
        let Status::Ready { lease } = self.state else {
            return Err(Error::WrongState);
        };
        self.plan
            .check_capacity(estimate)
            .map_err(Error::Capacity)?;
        Ok(self.dispatch(lease))
    }

    /// Derive the footprint and verify staged content before dispatch. No file
    /// or digest failure issues a ticket or changes the approved ready state.
    pub fn start_with_inventory<'b>(
        &mut self,
        inventory: inventory::Inventory<'b>,
        sha256: impl FnMut(&[u8]) -> [u8; 32],
    ) -> Result<VerifiedExecution<'b>, Error> {
        let Status::Ready { lease } = self.state else {
            return Err(Error::WrongState);
        };
        let fit = inventory
            .verify(&self.plan, sha256)
            .map_err(Error::Inventory)?;
        let ticket = self.dispatch(lease);
        Ok(VerifiedExecution {
            ticket,
            inventory,
            fit,
        })
    }

    fn dispatch(&mut self, lease: NonZeroU128) -> Ticket {
        self.state = Status::Running { lease };
        self.ticket(Phase::Execute, Some(lease))
    }

    /// Accept measured counts from the authorized executor while running. The
    /// first observation fixes the total and unit for the operation. A full
    /// count leaves the operation running until a separate terminal receipt.
    pub fn observe_progress(
        &mut self,
        ticket: Ticket,
        completed: u64,
        total: NonZeroU64,
    ) -> Result<(), ProgressError> {
        let Status::Running { lease } = self.state else {
            return Err(ProgressError::StaleTicket);
        };
        if ticket != self.ticket(Phase::Execute, Some(lease)) {
            return Err(ProgressError::StaleTicket);
        }
        if completed > total.get() {
            return Err(ProgressError::AboveTotal);
        }
        if let Some(previous) = self.progress {
            if total != previous.total {
                return Err(ProgressError::TotalChanged);
            }
            if completed <= previous.completed {
                return Err(ProgressError::NonIncreasing);
            }
        }
        self.progress = Some(Progress { completed, total });
        Ok(())
    }

    /// Cancel locally before dispatch. After dispatch, issue one cancellation
    /// request and await an authenticated terminal receipt.
    pub fn cancel(&mut self) -> Result<Option<Ticket>, Error> {
        match self.state {
            Status::Revalidating | Status::Ready { .. } => {
                self.state = Status::Finished(Outcome::CancelledBeforeDispatch);
                Ok(None)
            }
            Status::Running { lease } => {
                self.state = Status::Cancelling { lease };
                Ok(Some(self.ticket(Phase::Cancel, Some(lease))))
            }
            _ => Err(Error::WrongState),
        }
    }

    pub fn acknowledge_execution(
        &mut self,
        ticket: Ticket,
        result: ExecutionResult,
    ) -> Result<(), Error> {
        let (Status::Running { lease } | Status::Cancelling { lease }) = self.state else {
            return Err(Error::StaleTicket);
        };
        if ticket != self.ticket(Phase::Execute, Some(lease)) {
            return Err(Error::StaleTicket);
        }
        self.state = match result {
            ExecutionResult::ReportedCompletion => {
                Status::Finished(Outcome::ExecutorReportedCompletion)
            }
            ExecutionResult::Failed => Status::Finished(Outcome::ExecutorReportedFailure),
            ExecutionResult::Uncertain => Status::Reconciling { lease },
        };
        Ok(())
    }

    pub fn acknowledge_cancellation(
        &mut self,
        ticket: Ticket,
        result: CancellationResult,
    ) -> Result<(), Error> {
        let Status::Cancelling { lease } = self.state else {
            return Err(Error::StaleTicket);
        };
        if ticket != self.ticket(Phase::Cancel, Some(lease)) {
            return Err(Error::StaleTicket);
        }
        self.state = match result {
            CancellationResult::StoppedBeforeActivation => {
                Status::Finished(Outcome::ExecutorReportedCancellation)
            }
            CancellationResult::Uncertain => Status::Reconciling { lease },
        };
        Ok(())
    }

    /// Identify a read-only status inquiry for the original operation and
    /// lease. Dispatching an inquiry grants no permission to execute again.
    pub fn reconciliation_ticket(&self) -> Option<Ticket> {
        let Status::Reconciling { lease } = self.state else {
            return None;
        };
        Some(self.ticket(Phase::Reconcile, Some(lease)))
    }

    /// The authorized service must attest durable activation or that the
    /// original operation has stopped and can no longer activate. A report
    /// without conclusive evidence leaves the inquiry pending.
    pub fn acknowledge_reconciliation(
        &mut self,
        ticket: Ticket,
        result: ReconciliationResult,
    ) -> Result<(), Error> {
        if self.reconciliation_ticket() != Some(ticket) {
            return Err(Error::StaleTicket);
        }
        self.state = Status::Finished(match result {
            ReconciliationResult::DurablyActivated => Outcome::ReconciledActivation,
            ReconciliationResult::QuiescentWithoutActivation => {
                Outcome::ReconciledWithoutActivation
            }
        });
        Ok(())
    }

    const fn ticket(&self, phase: Phase, lease: Option<NonZeroU128>) -> Ticket {
        Ticket {
            operation: self.operation,
            fixture: self.plan.fixture,
            phase,
            lease,
        }
    }
}

#[cfg(test)]
mod tests;
