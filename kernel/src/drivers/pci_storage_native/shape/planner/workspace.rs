//! Shared, scoped transfer of the enrolled arrays to the mounted planner.

use super::planner::{Banks, Enrollment};
use bnix_gpt::block::BlockDevice;
use bnix_rootfs::file_write::{PlannerRead, PlannerScratch};

type Sizes = [(usize, usize); 4];

impl Enrollment {
    /// End the field borrow before lending the same device for reads. Neither
    /// the read view nor the scratch slices can escape in R. An ordinary Err
    /// still returns the arrays before the caller receives it. On lost or
    /// changed ownership, withhold the result so the caller can fail closed.
    pub(crate) fn with_scratch<D: BlockDevice, R>(
        device: &mut D,
        locate: impl Fn(&mut D) -> Option<(&Self, Banks<'_>)>,
        run: impl FnOnce(PlannerRead<'_, D>, PlannerScratch<'_>) -> R,
    ) -> Option<(R, Sizes)> {
        let (owner, banks) = locate(device)?;
        let mut arrays = owner.take(banks)?;
        let identity = arrays.identity();
        let result = run(PlannerRead::new(device), arrays.scratch());
        let same_storage = arrays.identity() == identity;
        let (owner, banks) = locate(device)?;
        let restored = owner.restore(banks, arrays);
        if !restored || !same_storage {
            return None;
        }
        Some((result, identity.map(|(_, len, capacity)| (len, capacity))))
    }
}
