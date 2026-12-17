//! Admission of immutable verified payloads before an authorized operation's first stage.

use crate::catalog_snapshot::{
    BoundPlan, PlanFile, StagingBudget, StagingError, StagingFit, VerifiedPlan,
};

use super::{
    Error, OperationId, Phase, Receipt, Status, Ticket, accept_receipt, has_changes, pending,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmissionError {
    NoChanges,
    Capacity(StagingError),
}

/// A caller-authorized model operation over the original verified plan and
/// immutable archive slices. It shares the receipt lifecycle with Transaction.
pub struct VerifiedTransaction<'a> {
    plan: VerifiedPlan<'a>,
    budget: StagingBudget,
    fit: StagingFit,
    status: Status,
}

impl<'a> VerifiedTransaction<'a> {
    /// The service authorizes the exact plan and supplies a fresh operation
    /// ID. This check uses caller-reported capacity. The service still owns
    /// authorization, space reservation, staging and every durable operation.
    pub fn new(
        plan: VerifiedPlan<'a>,
        operation: OperationId,
        budget: StagingBudget,
    ) -> Result<Self, AdmissionError> {
        if !has_changes(plan.plan()) {
            return Err(AdmissionError::NoChanges);
        }
        let fit = plan
            .check_staging_capacity(budget)
            .map_err(AdmissionError::Capacity)?;
        Ok(Self {
            plan,
            budget,
            fit,
            status: pending(operation, Phase::Stage),
        })
    }

    pub const fn plan(&self) -> &BoundPlan<'a> {
        self.plan.plan()
    }

    pub const fn status(&self) -> Status {
        self.status
    }

    /// Borrow the checked bytes for this operation's exact pending Stage
    /// ticket. The borrow ends before the transaction can accept a receipt.
    ///
    /// ```compile_fail
    /// use bnix_package::transaction::{Receipt, Ticket, VerifiedTransaction};
    /// fn use_after_stage(transaction: &mut VerifiedTransaction<'_>, ticket: Ticket) {
    ///     let stage = transaction.stage(ticket).unwrap();
    ///     let file = stage.files().next().unwrap();
    ///     transaction.accept(ticket, Receipt::Staged).unwrap();
    ///     assert!(!file.bytes().is_empty());
    /// }
    /// ```
    pub fn stage(&self, ticket: Ticket) -> Result<VerifiedStage<'_>, Error> {
        if self.status != Status::Pending(ticket) || ticket.phase() != Phase::Stage {
            return Err(Error::StaleTicket);
        }
        Ok(VerifiedStage {
            plan: &self.plan,
            budget: self.budget,
            fit: self.fit,
            ticket,
        })
    }

    /// Accept only authenticated results whose service work has stopped.
    pub fn accept(&mut self, ticket: Ticket, receipt: Receipt) -> Result<(), Error> {
        accept_receipt(&mut self.status, ticket, receipt)
    }
}

/// Borrowed staging input. This contains model evidence, not storage authority.
pub struct VerifiedStage<'a> {
    plan: &'a VerifiedPlan<'a>,
    budget: StagingBudget,
    fit: StagingFit,
    ticket: Ticket,
}

impl VerifiedStage<'_> {
    pub const fn ticket(&self) -> Ticket {
        self.ticket
    }

    pub const fn budget(&self) -> StagingBudget {
        self.budget
    }

    pub const fn fit(&self) -> StagingFit {
        self.fit
    }

    pub fn files(&self) -> impl Iterator<Item = PlanFile<'_>> + '_ {
        self.plan.files()
    }
}
