//! Receipt-driven lifecycle for an authorized, bound package plan.

use core::num::NonZeroU128;

use crate::{catalog_snapshot::BoundPlan, resolver::Action};

mod verified;
pub use verified::{AdmissionError, VerifiedStage, VerifiedTransaction};

/// The authorizing service allocates an ID that it never reuses while any
/// receipt for the original operation could still be delivered.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OperationId(NonZeroU128);

impl OperationId {
    pub const fn new(value: NonZeroU128) -> Self {
        Self(value)
    }

    pub const fn value(self) -> NonZeroU128 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cause {
    StageFailed,
    VerificationFailed,
    CommitNotApplied,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Stage,
    Verify,
    Commit,
    ReconcileCommit,
    Rollback(Cause),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Ticket {
    operation: OperationId,
    phase: Phase,
}

impl Ticket {
    pub const fn operation(self) -> OperationId {
        self.operation
    }

    pub const fn phase(self) -> Phase {
        self.phase
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Commit {
    Durable,
    NotApplied,
    Uncertain,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reconciliation {
    Durable,
    NotApplied,
}

/// Results independently established by the authorized service. For commit
/// receipts, Durable attests that the new state is durably active.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Receipt {
    Staged,
    StageFailed,
    Verified,
    VerificationFailed,
    Commit(Commit),
    Reconciled(Reconciliation),
    RolledBack,
    RollbackFailed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Pending(Ticket),
    Committed,
    RolledBack(Cause),
    RollbackFailed(Cause),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    NoChanges,
    StaleTicket,
    WrongReceipt,
}

/// Tracks one operation without running or authenticating any service work.
pub struct Transaction<'a> {
    plan: BoundPlan<'a>,
    status: Status,
}

impl<'a> Transaction<'a> {
    /// The caller authorizes this exact plan and binds its fresh operation ID.
    pub fn new(plan: BoundPlan<'a>, operation: OperationId) -> Result<Self, Error> {
        if !has_changes(&plan) {
            return Err(Error::NoChanges);
        }
        Ok(Self {
            plan,
            status: pending(operation, Phase::Stage),
        })
    }

    pub const fn plan(&self) -> &BoundPlan<'a> {
        &self.plan
    }

    pub const fn status(&self) -> Status {
        self.status
    }

    /// Pass only authenticated results whose service work has stopped. An
    /// uncertain commit stays behind a reconciliation gate until durable state
    /// or definite non-activation is established by the service.
    pub fn accept(&mut self, ticket: Ticket, receipt: Receipt) -> Result<(), Error> {
        accept_receipt(&mut self.status, ticket, receipt)
    }
}

fn has_changes(plan: &BoundPlan<'_>) -> bool {
    plan.steps()
        .any(|step| matches!(step.action, Action::Install | Action::Upgrade))
}

fn accept_receipt(status: &mut Status, ticket: Ticket, receipt: Receipt) -> Result<(), Error> {
    if *status != Status::Pending(ticket) {
        return Err(Error::StaleTicket);
    }

    let operation = ticket.operation;
    *status = match (ticket.phase, receipt) {
        (Phase::Stage, Receipt::Staged) => pending(operation, Phase::Verify),
        (Phase::Stage, Receipt::StageFailed) => {
            pending(operation, Phase::Rollback(Cause::StageFailed))
        }
        (Phase::Verify, Receipt::Verified) => pending(operation, Phase::Commit),
        (Phase::Verify, Receipt::VerificationFailed) => {
            pending(operation, Phase::Rollback(Cause::VerificationFailed))
        }
        (Phase::Commit, Receipt::Commit(Commit::Durable))
        | (Phase::ReconcileCommit, Receipt::Reconciled(Reconciliation::Durable)) => {
            Status::Committed
        }
        (Phase::Commit, Receipt::Commit(Commit::NotApplied))
        | (Phase::ReconcileCommit, Receipt::Reconciled(Reconciliation::NotApplied)) => {
            pending(operation, Phase::Rollback(Cause::CommitNotApplied))
        }
        (Phase::Commit, Receipt::Commit(Commit::Uncertain)) => {
            pending(operation, Phase::ReconcileCommit)
        }
        (Phase::Rollback(cause), Receipt::RolledBack) => Status::RolledBack(cause),
        (Phase::Rollback(cause), Receipt::RollbackFailed) => Status::RollbackFailed(cause),
        _ => return Err(Error::WrongReceipt),
    };
    Ok(())
}

const fn pending(operation: OperationId, phase: Phase) -> Status {
    Status::Pending(Ticket { operation, phase })
}

#[cfg(test)]
mod tests;
