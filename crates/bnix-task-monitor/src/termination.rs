//! One-shot termination review for the selected process in a trusted view.

use crate::view::{Identity, View};

/// The authorized process service's response for the exact reviewed identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequestOutcome {
    /// The service accepted a termination request. A later trusted observation
    /// must establish whether the reviewed process actually exited.
    Accepted,
    StaleIdentity,
    PermissionDenied,
    Protected,
    Unavailable,
    /// Delivery or application of the request is uncertain.
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReviewError {
    NothingPending,
    SelectionChanged,
}

/// A bounded review with no process authority of its own. Use one review and
/// trusted view within the same live service epoch, canceling on disconnect or
/// restart. Rows and samples provide identity, while the service owns policy.
#[derive(Default)]
pub struct TerminationReview {
    pending: Option<Identity>,
}

impl TerminationReview {
    /// Review the exact selected process, clearing any prior review if the
    /// view has no selection. No request is sent at this stage.
    pub fn stage<const CAPACITY: usize>(&mut self, view: &View<CAPACITY>) -> Option<Identity> {
        self.pending = view.selected();
        self.pending
    }

    pub fn cancel(&mut self) {
        self.pending = None;
    }

    /// Consume the review before submitting it. The current trusted view must
    /// still select the exact reviewed process. The service must revalidate
    /// PID and generation, caller permission, and protected status as part
    /// of the same operation that requests termination.
    ///
    /// An unknown outcome requires trusted follow-up. This review provides no
    /// automatic retry or authority to submit again. The service must guard
    /// against duplicate or still-pending requests even after a new review.
    pub fn confirm<const CAPACITY: usize>(
        &mut self,
        view: &View<CAPACITY>,
        request: impl FnOnce(Identity) -> RequestOutcome,
    ) -> Result<RequestOutcome, ReviewError> {
        let identity = self.pending.take().ok_or(ReviewError::NothingPending)?;
        if view.selected() != Some(identity) {
            return Err(ReviewError::SelectionChanged);
        }
        Ok(request(identity))
    }
}

#[cfg(test)]
mod tests;
