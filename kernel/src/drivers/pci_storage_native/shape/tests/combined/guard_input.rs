//! Host-only preflight for the first combined patch. No device selector,
//! media grant, callback or checkpoint write is reachable here. These checks
//! assume independent, completed scans and cannot certify payload bytes.

use super::super::super::patch;
use super::*;
use bnix_rootfs::publication_guard::Snapshot;
#[cfg(feature = "storage-write-service")]
use bnix_rootfs::publication_guard::{HeapError, HeapGuard};

const EMPTY: Extent = Extent { start: 0, end: 0 };

pub(super) struct Workspace {
    nodes: Vec<inventory::Node>,
    jobs: Vec<inventory::DirectoryJob>,
    lookup: usize,
}

impl Workspace {
    // Both trees initially use 1021 extents. Size for the upcoming tree
    // before reading either prefix, including two independent claim banks.
    pub(super) fn for_patch(current: &mut Tree, previous: &mut Tree) -> Self {
        let prospective = resources(9);
        let capacity = prospective.planner;
        current.claims.resize(capacity.claims, EMPTY);
        previous.claims.resize(capacity.claims, EMPTY);
        Self {
            nodes: filled(capacity.nodes, inventory::Node::default()).unwrap(),
            jobs: filled(capacity.jobs, inventory::DirectoryJob::default()).unwrap(),
            lookup: prospective.lookup,
        }
    }

    pub(super) fn validate<'a>(
        &'a mut self,
        observed: Geometry,
        slot: u8,
        current: &'a mut Tree,
        previous: &'a mut Tree,
    ) -> Result<patch::Verified<'a>, &'static str> {
        let state = Snapshot {
            slot,
            current: current.point,
            previous: previous.point,
        };
        patch::validate(
            observed,
            state,
            [
                (&current.sector, &current.summary),
                (&previous.sector, &previous.summary),
            ],
            planner::Banks {
                nodes: &mut self.nodes,
                jobs: &mut self.jobs,
                current: &mut current.claims,
                previous: &mut previous.claims,
            },
            self.lookup,
        )
    }
}

#[test]
fn first_patch_banks_reject_split_growth_even_with_larger_node_and_lookup_tables() {
    let (_, mut current, mut peer) = observations(8);
    let mut work = Workspace::for_patch(&mut current, &mut peer);
    let check = |work: &mut Workspace, current: &mut Tree, peer: &mut Tree| {
        patch::mount_budget(
            planner::Banks {
                nodes: &mut work.nodes,
                jobs: &mut work.jobs,
                current: &mut current.claims,
                previous: &mut peer.claims,
            },
            work.lookup,
        )
    };
    assert_eq!(check(&mut work, &mut current, &mut peer), Ok((1023, 1026)));
    work.lookup -= 1;
    assert_eq!(
        check(&mut work, &mut current, &mut peer),
        Err("native-inventory-capacity")
    );
    work.lookup += 1;
    // Remove the independent node/lookup bottleneck. Even oversized
    // allocations retaining spare capacity must refuse a short usable slice.
    let split = resources(10).planner;
    work.nodes.resize(split.nodes, inventory::Node::default());
    work.lookup = split.nodes;
    for records in [1026, 1025, 1024, 1023, 1022] {
        for retained in [false, true] {
            let bank = if retained {
                &mut peer.claims
            } else {
                &mut current.claims
            };
            bank.resize(records, EMPTY);
            assert_eq!(
                split
                    .require_capacity(work.nodes.len(), work.jobs.len(), bank.len(), work.lookup)
                    .is_ok(),
                records == 1026
            );
            let expected = match records {
                1022 => Err("native-inventory-capacity"),
                1023 => Ok((1023, 1026)),
                _ => Err("combined-split-capacity"),
            };
            assert_eq!(check(&mut work, &mut current, &mut peer), expected);
            current.claims.resize(1023, EMPTY);
            peer.claims.resize(1023, EMPTY);
        }
    }
}

#[test]
fn initial_patch_requires_full_banks_and_exact_recovered_order() {
    for phase in [9, 10] {
        let (slot, mut current, mut peer) = observations(phase);
        let mut work = Workspace::for_patch(&mut current, &mut peer);
        assert!(
            work.validate(geometry(), slot, &mut current, &mut peer)
                .is_err()
        );
    }
    let (slot, mut current, mut peer) = observations(8);
    let mut work = Workspace::for_patch(&mut current, &mut peer);
    assert!(
        work.validate(geometry(), 0, &mut current, &mut peer)
            .is_err()
    );
    assert!(
        work.validate(geometry(), slot, &mut peer, &mut current)
            .is_err()
    );
    assert!(
        work.validate(
            Geometry::new(512, 143360).unwrap(),
            slot,
            &mut current,
            &mut peer
        )
        .is_err()
    );
    for retained in [false, true] {
        for length in [1021, 1022, 1024] {
            let bank = if retained {
                &mut peer.claims
            } else {
                &mut current.claims
            };
            bank.resize(length, EMPTY);
            assert!(matches!(
                work.validate(geometry(), slot, &mut current, &mut peer),
                Err("combined-bank-capacity")
            ));
            let bank = if retained {
                &mut peer.claims
            } else {
                &mut current.claims
            };
            bank.resize(1023, EMPTY);
        }
        let bank = if retained { &mut peer } else { &mut current };
        bank.claims[0] = extent(5, 6);
        assert!(
            work.validate(geometry(), slot, &mut current, &mut peer)
                .is_err()
        );
        let bank = if retained { &mut peer } else { &mut current };
        bank.claims[0] = extent(2, 3);
    }
    current.summary.extent_count = usize::MAX;
    assert!(matches!(
        work.validate(geometry(), slot, &mut current, &mut peer),
        Err("combined-scratch")
    ));
    current.summary.extent_count = 1021;
    peer.summary.extent_count = 1020;
    assert!(
        work.validate(geometry(), slot, &mut current, &mut peer)
            .is_err()
    );
    peer.summary.extent_count = 1021;
    work.nodes.pop().unwrap();
    assert!(
        work.validate(geometry(), slot, &mut current, &mut peer)
            .is_err()
    );
    work.nodes.push(inventory::Node::default());
    work.jobs.clear();
    assert!(
        work.validate(geometry(), slot, &mut current, &mut peer)
            .is_err()
    );
    work.jobs.push(inventory::DirectoryJob::default());
    work.lookup -= 1;
    assert!(
        work.validate(geometry(), slot, &mut current, &mut peer)
            .is_err()
    );
    work.lookup += 1;
    let valid = work
        .validate(geometry(), slot, &mut current, &mut peer)
        .unwrap();
    assert_eq!((valid.current.len(), valid.previous.len()), (1021, 1021));
    let enrollment = valid.enrollment;
    let arrays = enrollment
        .take(planner::Banks {
            nodes: &mut work.nodes,
            jobs: &mut work.jobs,
            current: &mut current.claims,
            previous: &mut peer.claims,
        })
        .unwrap();
    assert!(enrollment.restore(
        planner::Banks {
            nodes: &mut work.nodes,
            jobs: &mut work.jobs,
            current: &mut current.claims,
            previous: &mut peer.claims,
        },
        arrays
    ));
}

#[cfg(feature = "storage-write-service")]
#[test]
fn bounded_heap_guard_uses_only_selected_and_retained_claim_prefixes() {
    use bnix_rootfs::publication_guard::Error;
    let (slot, mut current, mut peer) = observations(8);
    let mut work = Workspace::for_patch(&mut current, &mut peer);
    // Both spare tails contain a duplicate ownership record; sending the
    // whole bank would invalidate the inventory instead of admitting it.
    current.claims[1021..].fill(extent(2, 3));
    peer.claims[1021..].fill(extent(3, 4));
    let valid = work
        .validate(geometry(), slot, &mut current, &mut peer)
        .unwrap();
    assert!(matches!(
        HeapGuard::new_heap(
            geometry(),
            valid.state,
            valid.current,
            valid.previous,
            131071
        ),
        Err(HeapError::Guard(Error::Geometry))
    ));
    let mut heap = valid.heap_guard().unwrap();
    assert_eq!(heap.snapshot(), valid.state);
    assert_eq!(heap.begin_stage(3), Err(Error::Protected));
    assert_eq!(heap.snapshot(), valid.state);
    drop(heap);
    let mut protected = valid.heap_guard().unwrap();
    assert_eq!(protected.begin_stage(2), Err(Error::Protected));
    assert_eq!(protected.snapshot(), valid.state);
}

#[test]
fn report_preflight_refuses_each_retained_overlap_and_unplanned_free_block_without_staging() {
    #[cfg(not(feature = "storage-write-service"))]
    use bnix_rootfs::publication_guard::Guard;
    use bnix_rootfs::publication_guard::{Counts, Error};
    let (slot, mut current, mut peer) = observations(8);
    let mut work = Workspace::for_patch(&mut current, &mut peer);
    let valid = work
        .validate(geometry(), slot, &mut current, &mut peer)
        .unwrap();
    #[cfg(not(feature = "storage-write-service"))]
    let mut guard =
        Guard::<2048>::new(geometry(), valid.state, valid.current, valid.previous).unwrap();
    #[cfg(feature = "storage-write-service")]
    let mut guard = valid.heap_guard().unwrap();

    const PLAN: [u64; 5] = [1105, 1106, 1107, 1108, 1109];
    assert_eq!(patch::REPORT_STAGES, PLAN);
    assert!(valid.check_stages(&guard, &PLAN[..4]).is_err());
    assert!(
        valid
            .check_stages(&guard, &[1105, 1106, 1107, 1108, 1109, 1110])
            .is_err()
    );
    for i in 0..PLAN.len() {
        // scan reserves the companion root too; the guard removes that pin
        // from each map. Thus roots 2 and 3 independently witness both maps.
        for occupied in [2, 3, 4, 55, 90, 1104, 2000, 34767, 70000, 102767] {
            let mut proposed = PLAN;
            proposed[i] = occupied;
            assert_eq!(guard.check_stage(occupied), Err(Error::Protected));
            assert_eq!(
                valid.check_stages(&guard, &proposed),
                Err("combined-stage-unavailable")
            );
        }
        let mut proposal = PLAN;
        proposal[i] = 1110;
        assert_eq!(guard.check_stage(1110), Ok(()));
        assert_eq!(
            valid.check_stages(&guard, &proposal),
            Err("combined-stage-order")
        );
        let mut proposal = PLAN;
        proposal.swap(i, (i + 1) % PLAN.len());
        assert!(valid.check_stages(&guard, &proposal).is_err());
    }
    assert!(
        valid
            .check_stages(&guard, &[1105, 1106, 1107, 1108, 1108])
            .is_err()
    );
    assert_eq!(guard.snapshot(), valid.state);
    assert_eq!(guard.finish(), Ok(Counts::default()));
    assert_eq!(valid.check_stages(&guard, &PLAN), Ok(()));
    assert_eq!(guard.finish(), Ok(Counts::default()));
    // Only the existing explicit mutating API can create an in-flight stage.
    guard.begin_stage(PLAN[0]).unwrap();
    assert_eq!(
        valid.check_stages(&guard, &PLAN),
        Err("combined-stage-state")
    );
}
