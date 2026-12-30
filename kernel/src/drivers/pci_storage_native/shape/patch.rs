//! Initial combined publication preflight. Only metadata recovered by the
//! independent scans is checked here; media provenance and transport leases
//! are separate. This helper does not select an endpoint or issue any I/O.

use super::{
    contract::{TreeView, check_views, resources},
    planner::{self, Banks, Enrollment},
};
use bnix_gpt::Geometry;
#[cfg(any(feature = "storage-read-guard", feature = "storage-write-service"))]
use bnix_rootfs::publication_guard::{HeapError, HeapGuard};
use bnix_rootfs::{
    inventory::Summary,
    publication_guard::{Counts, GuardCore, Snapshot},
    space::Extent,
};

/// The protection maps copy the used prefixes. Only after guard construction
/// may the caller reuse the full allocations through the ordered enrollment.
pub(crate) struct Verified<'a> {
    pub(crate) state: Snapshot,
    pub(crate) current: &'a [Extent],
    pub(crate) previous: &'a [Extent],
    pub(crate) enrollment: Enrollment,
}

// Partition-relative allocation order for the five-byte report patch:
// the two replacement payload sectors, inode, first index page, then root.
// The separately checked checkpoint slot never belongs to this list.
pub(crate) const REPORT_STAGES: [u64; 5] = [1105, 1106, 1107, 1108, 1109];

impl Verified<'_> {
    /// Inspect every destination against both protection maps. A free LBA
    /// outside this exact plan is still inadmissible. This observation neither
    /// stages nor acknowledges anything and cannot validate a sector's bytes.
    pub(crate) fn check_stages<B: AsRef<[u64]> + AsMut<[u64]>>(
        &self,
        guard: &GuardCore<B>,
        proposed: &[u64],
    ) -> Result<(), &'static str> {
        if guard.snapshot() != self.state || guard.finish() != Ok(Counts::default()) {
            return Err("combined-stage-state");
        }
        if proposed.len() != REPORT_STAGES.len() {
            return Err("combined-stage-order");
        }
        for (&block, expected) in proposed.iter().zip(REPORT_STAGES) {
            guard
                .check_stage(block)
                .map_err(|_| "combined-stage-unavailable")?;
            if block != expected {
                return Err("combined-stage-order");
            }
        }
        Ok(())
    }
}

/// Measure usable lengths, not spare Vec capacity. The first split index
/// insertion needs room for three more records in both banks, even if the
/// node and lookup tables are independently enlarged. Never grow a buffer
/// to demonstrate refusal of a later operation.
pub(crate) fn mount_budget(
    banks: Banks<'_>,
    lookup: usize,
) -> Result<(usize, usize), &'static str> {
    let patch = resources(9).planner;
    let split = resources(10).planner;
    let current = banks.current.len();
    let previous = banks.previous.len();
    let fits = |need: super::Demand| {
        need.require_capacity(
            banks.nodes.len(),
            banks.jobs.len(),
            current.min(previous),
            lookup,
        )
    };
    fits(patch)?;
    // Refuse the later operation on the live workspace. Check each bank
    // independently too: a short lookup must not mask oversized claim banks.
    if fits(split).is_ok()
        || current != patch.claims
        || previous != patch.claims
        || current.max(previous) >= split.claims
    {
        return Err("combined-split-capacity");
    }
    Ok((current, split.claims))
}

pub(crate) fn validate<'a>(
    observed: Geometry,
    state: Snapshot,
    scans: [(&[u8], &Summary); 2],
    banks: Banks<'a>,
    lookup: usize,
) -> Result<Verified<'a>, &'static str> {
    // resources() takes only trusted phase numbers. Later generations remain
    // valid read-only observations but cannot supply this operation's inputs.
    if state.current.generation.get() != 8 {
        return Err("combined-initial-generation");
    }
    let initial = resources(8);
    let prospective = resources(9);
    if lookup != prospective.lookup {
        return Err("combined-lookup-capacity");
    }
    let demand = planner::publication_demand(
        [initial.planner, initial.planner, prospective.planner],
        lookup,
    )?;
    // Require both full banks before slicing. Both old inventories fit in
    // 1021 records, but the prospective scan consumes 1023 in the same owner.
    let enrollment = Enrollment::bind(
        demand,
        Banks {
            nodes: banks.nodes,
            jobs: banks.jobs,
            current: banks.current,
            previous: banks.previous,
        },
    )
    .ok_or("combined-bank-capacity")?;
    let [(root, selected), (peer, retained)] = scans;
    let current = TreeView::from_scan(state.current, root, selected, banks.current)?;
    let previous = TreeView::from_scan(state.previous, peer, retained, banks.previous)?;
    check_views(observed, state.slot, &current, &previous, &prospective)?;
    Ok(Verified {
        state,
        current: &banks.current[..selected.extent_count],
        previous: &banks.previous[..retained.extent_count],
        enrollment,
    })
}

#[cfg(any(feature = "storage-read-guard", feature = "storage-write-service"))]
impl Verified<'_> {
    pub(crate) fn heap_guard(&self) -> Result<HeapGuard, HeapError> {
        let partition = super::contract::geometry();
        HeapGuard::new_heap(
            partition,
            self.state,
            self.current,
            self.previous,
            partition.block_count(),
        )
    }
}
