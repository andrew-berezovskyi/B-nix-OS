//! Compare a caller-supplied installed footprint with disposable fixture capacity.

use core::num::NonZeroU64;

use crate::{Components, FIXTURE_SECTOR_BYTES, Fixture, Plan};

/// Occupancy estimates for the selected artifacts on the target. Supply installed
/// bytes rather than download or compressed image lengths. Include format-specific
/// padding, partition tables, metadata and on-target temporary work in the reserve
/// unless the component estimates already account for them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Estimate {
    pub base_bytes: NonZeroU64,
    pub extra_desktop_bytes: Option<NonZeroU64>,
    pub reserved_bytes: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Fit {
    pub required_bytes: u64,
    pub remaining_bytes: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    MissingDesktopEstimate,
    Overflow,
    InsufficientCapacity {
        required_bytes: u64,
        available_bytes: u64,
    },
}

impl Estimate {
    /// A sizing check for the declared fixture. It leaves approval, storage
    /// layout validation and live capacity revalidation to their existing gates.
    pub fn check(self, fixture: Fixture, components: Components) -> Result<Fit, Error> {
        let desktop = match components {
            Components::Base => 0,
            Components::BaseAndDesktop => self
                .extra_desktop_bytes
                .ok_or(Error::MissingDesktopEstimate)?
                .get(),
        };
        let base = aligned_bytes(self.base_bytes.get())?;
        let desktop = aligned_bytes(desktop)?;
        let reserve = aligned_bytes(self.reserved_bytes)?;
        let required_bytes = base
            .checked_add(desktop)
            .and_then(|required| required.checked_add(reserve))
            .ok_or(Error::Overflow)?;
        let available_bytes = fixture.capacity_bytes();
        let remaining_bytes =
            available_bytes
                .checked_sub(required_bytes)
                .ok_or(Error::InsufficientCapacity {
                    required_bytes,
                    available_bytes,
                })?;
        Ok(Fit {
            required_bytes,
            remaining_bytes,
        })
    }
}

impl Plan<'_> {
    pub fn check_capacity(&self, estimate: Estimate) -> Result<Fit, Error> {
        estimate.check(self.fixture, self.components)
    }
}

pub(crate) fn aligned_bytes(bytes: u64) -> Result<u64, Error> {
    bytes
        .checked_next_multiple_of(FIXTURE_SECTOR_BYTES)
        .ok_or(Error::Overflow)
}

#[cfg(test)]
mod tests;
