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
use bnix_rootfs::{inventory::Summary, publication_guard::Snapshot, space::Extent};

/// The protection maps copy the used prefixes. Only after guard construction
/// may the caller reuse the full allocations through the ordered enrollment.
pub(crate) struct Verified<'a> {
    pub(crate) state: Snapshot,
    pub(crate) current: &'a [Extent],
    pub(crate) previous: &'a [Extent],
    pub(crate) enrollment: Enrollment,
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
