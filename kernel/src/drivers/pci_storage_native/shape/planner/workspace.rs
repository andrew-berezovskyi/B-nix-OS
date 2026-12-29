//! Shared, scoped transfer of the enrolled arrays to the mounted planner.

use super::planner::{Banks, Enrollment};
use bnix_gpt::block::BlockDevice;
use bnix_rootfs::file_write::{PlannerRead, PlannerScratch};

type Sizes = [(usize, usize); 4];

// Bind the return fields themselves as well as the four backing allocations.
// The second lookup must not redirect the transfer into other empty Vec slots.
// These address tokens are compared within the exclusive loan only.
fn destination(owner: &Enrollment, banks: &Banks<'_>) -> [usize; 5] {
    [
        core::ptr::from_ref(owner).addr(),
        core::ptr::from_ref(&*banks.nodes).addr(),
        core::ptr::from_ref(&*banks.jobs).addr(),
        core::ptr::from_ref(&*banks.current).addr(),
        core::ptr::from_ref(&*banks.previous).addr(),
    ]
}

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
        let expected = destination(owner, &banks);
        let mut arrays = owner.take(banks)?;
        let identity = arrays.identity();
        let result = run(PlannerRead::new(device), arrays.scratch());
        let same_storage = arrays.identity() == identity;
        let (owner, banks) = locate(device)?;
        if destination(owner, &banks) != expected {
            return None;
        }
        let restored = owner.restore(banks, arrays);
        if !restored || !same_storage {
            return None;
        }
        Some((result, identity.map(|(_, len, capacity)| (len, capacity))))
    }
}
