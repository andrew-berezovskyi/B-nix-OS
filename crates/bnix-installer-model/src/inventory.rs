//! Bounded staged content for an already approved disposable installation.

use core::num::NonZeroU64;

use crate::{Components, FIXTURE_SECTOR_BYTES, Plan, capacity};

const MAX_FILES: usize = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Component {
    Base,
    Desktop,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FileSpec {
    pub id: NonZeroU64,
    pub component: Component,
    pub bytes: u64,
    pub sha256: [u8; 32],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct StagedFile<'a> {
    pub id: NonZeroU64,
    pub bytes: &'a [u8],
}

/// The service authenticates the expected records, owns the staged slices,
/// and supplies extra layout, filesystem, and on-target work space overhead.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Inventory<'a> {
    pub expected: &'a [FileSpec],
    pub staged: &'a [StagedFile<'a>],
    pub reserved_bytes: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Limit,
    Coverage,
    Order,
    FileIdentity { expected: NonZeroU64 },
    Length { file: NonZeroU64 },
    UnexpectedDesktop,
    MissingComponent(Component),
    Capacity(capacity::Error),
    Digest { file: NonZeroU64 },
}

impl Inventory<'_> {
    pub(crate) fn verify(
        self,
        plan: &Plan<'_>,
        mut sha256: impl FnMut(&[u8]) -> [u8; 32],
    ) -> Result<capacity::Fit, Error> {
        if self.expected.len() > MAX_FILES || self.staged.len() > MAX_FILES {
            return Err(Error::Limit);
        }
        if self.expected.len() != self.staged.len() {
            return Err(Error::Coverage);
        }
        if !self.expected.windows(2).all(|pair| pair[0].id < pair[1].id) {
            return Err(Error::Order);
        }

        let (mut base, mut desktop) = (0_u64, 0_u64);
        for (expected, staged) in self.expected.iter().zip(self.staged) {
            if expected.id != staged.id {
                return Err(Error::FileIdentity {
                    expected: expected.id,
                });
            }
            if u64::try_from(staged.bytes.len()).ok() != Some(expected.bytes) {
                return Err(Error::Length { file: expected.id });
            }
            let total = match expected.component {
                Component::Base => &mut base,
                Component::Desktop if plan.components == Components::BaseAndDesktop => &mut desktop,
                Component::Desktop => return Err(Error::UnexpectedDesktop),
            };
            let occupied = expected
                .bytes
                .checked_next_multiple_of(FIXTURE_SECTOR_BYTES)
                .ok_or(Error::Capacity(capacity::Error::Overflow))?;
            *total = total
                .checked_add(occupied)
                .ok_or(Error::Capacity(capacity::Error::Overflow))?;
        }

        let base_bytes = NonZeroU64::new(base).ok_or(Error::MissingComponent(Component::Base))?;
        let extra_desktop_bytes = match plan.components {
            Components::Base => None,
            Components::BaseAndDesktop => {
                Some(NonZeroU64::new(desktop).ok_or(Error::MissingComponent(Component::Desktop))?)
            }
        };
        let estimate = capacity::Estimate {
            base_bytes,
            extra_desktop_bytes,
            reserved_bytes: self.reserved_bytes,
        };
        let fit = plan.check_capacity(estimate).map_err(Error::Capacity)?;

        for (expected, staged) in self.expected.iter().zip(self.staged) {
            if sha256(staged.bytes) != expected.sha256 {
                return Err(Error::Digest { file: expected.id });
            }
        }
        Ok(fit)
    }
}
