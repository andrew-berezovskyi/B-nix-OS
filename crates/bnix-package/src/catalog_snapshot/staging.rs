//! Conservative staging capacity check over an exact verified package plan.

use core::num::NonZeroU64;

use crate::resolver::Action;

use super::VerifiedPlan;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StagingBudget {
    /// Allocation multiple used to round each individual new payload file.
    pub allocation_unit: NonZeroU64,
    /// Usable bytes reported by the caller's storage provider. Existing active
    /// packages and any externally held reservations must already be excluded.
    pub available_bytes: u64,
    /// Additional occupancy for metadata, journal, temporary work, and other
    /// backend needs. The total is rounded up once to the allocation unit.
    pub reserved_bytes: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StagingFit {
    pub payload_files: usize,
    pub logical_payload_bytes: u64,
    pub allocated_payload_bytes: u64,
    /// Logical lengths of payloads in the older manifests being replaced.
    /// This is accounting evidence. Their space cannot fund this preflight or
    /// justify reclaiming any data before the transaction releases it.
    pub superseded_logical_bytes: u64,
    pub required_bytes: u64,
    pub remaining_bytes: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StagingError {
    Overflow,
    Insufficient {
        required_bytes: u64,
        available_bytes: u64,
    },
}

impl VerifiedPlan<'_> {
    /// Budget space for one new allocation of each verified Install or
    /// Upgrade payload while all existing packages stay intact. A Keep-only
    /// plan charges no payload bytes. Any caller-supplied reserve still applies.
    /// The storage service provides accurate available bytes and reserves and
    /// performs its own atomic reservation before writing.
    pub fn check_staging_capacity(
        &self,
        budget: StagingBudget,
    ) -> Result<StagingFit, StagingError> {
        let unit = budget.allocation_unit.get();
        let (mut files, mut logical, mut allocated) = (0, 0_u64, 0_u64);
        for payload in self.files() {
            // Archive admission proved exact equality of these logical lengths
            // and the checked payload slices.
            let length = payload.file.bytes;
            files += 1;
            logical = logical.checked_add(length).ok_or(StagingError::Overflow)?;
            allocated = allocated
                .checked_add(aligned_bytes(length, unit)?)
                .ok_or(StagingError::Overflow)?;
        }

        let required_bytes = allocated
            .checked_add(aligned_bytes(budget.reserved_bytes, unit)?)
            .ok_or(StagingError::Overflow)?;
        let remaining_bytes = budget.available_bytes.checked_sub(required_bytes).ok_or(
            StagingError::Insufficient {
                required_bytes,
                available_bytes: budget.available_bytes,
            },
        )?;

        let mut superseded = 0_u64;
        let installed = self.plan().installed();
        for step in self
            .plan()
            .steps()
            .filter(|step| step.action == Action::Upgrade)
        {
            // BoundPlan admits upgrades only when their exact installed root
            // exists in this sorted immutable snapshot.
            let index = installed
                .binary_search_by_key(&step.release.id, |package| package.id)
                .expect("validated upgrade has an installed predecessor");
            for file in installed[index].files() {
                superseded = superseded
                    .checked_add(file.bytes)
                    .ok_or(StagingError::Overflow)?;
            }
        }
        Ok(StagingFit {
            payload_files: files,
            logical_payload_bytes: logical,
            allocated_payload_bytes: allocated,
            superseded_logical_bytes: superseded,
            required_bytes,
            remaining_bytes,
        })
    }
}

fn aligned_bytes(bytes: u64, unit: u64) -> Result<u64, StagingError> {
    bytes
        .checked_next_multiple_of(unit)
        .ok_or(StagingError::Overflow)
}
