use super::super::{SINGLE_PAGE, filled};
use super::*;

const EMPTY: Extent = Extent { start: 0, end: 0 };

fn banks(limits: Demand) -> Arrays {
    Arrays {
        nodes: filled(limits.nodes, inventory::Node::default()).unwrap(),
        jobs: filled(limits.jobs, inventory::DirectoryJob::default()).unwrap(),
        current: filled(limits.claims, EMPTY).unwrap(),
        previous: filled(limits.claims, EMPTY).unwrap(),
    }
}

struct Probe {
    owner: Enrollment,
    slots: Arrays,
    alternate: Option<(Enrollment, Vec<Extent>)>,
    reads: usize,
}

impl Probe {
    fn new(limits: Demand) -> Self {
        let mut slots = banks(limits);
        let owner = Enrollment::bind(limits, slots.banks()).unwrap();
        Self {
            owner,
            slots,
            alternate: None,
            reads: 0,
        }
    }

    fn locate(&mut self) -> Option<(&Enrollment, Banks<'_>)> {
        Some((&self.owner, self.slots.banks()))
    }
}

impl bnix_gpt::block::BlockDevice for Probe {
    type Error = ();

    fn geometry(&self) -> bnix_gpt::Geometry {
        super::super::contract::geometry()
    }

    fn read_blocks(&mut self, _: core::ops::Range<u64>, _: &mut [u8]) -> Result<usize, ()> {
        assert!(
            self.slots
                .identity()
                .iter()
                .all(|&(_, len, cap)| (len, cap) == (0, 0))
        );
        self.reads += 1;
        Err(())
    }
}

#[test]
fn scoped_read_error_restores_the_same_complete_workspace_before_reuse() {
    use bnix_gpt::block::BlockDevice;
    for limits in [SINGLE_PAGE, super::super::contract::resources(9).planner] {
        let mut device = Probe::new(limits);
        let identity = device.slots.identity();
        let sizes = identity.map(|(_, len, capacity)| (len, capacity));
        let outcome =
            Enrollment::with_scratch(&mut device, Probe::locate, |mut reader, scratch| {
                scratch.current_claims[0] = Extent { start: 11, end: 12 };
                scratch.previous_claims[0] = Extent { start: 7, end: 8 };
                reader.read_blocks(0..1, &mut [0; 512])
            });
        assert_eq!(outcome, Some((Err(()), sizes)));
        assert_eq!(device.reads, 1);
        assert_eq!(device.slots.identity(), identity);
        let next = Enrollment::with_scratch(&mut device, Probe::locate, |_, scratch| {
            (
                scratch.current_claims[0].start,
                scratch.previous_claims[0].start,
            )
        });
        assert_eq!(next, Some(((11, 7), sizes)));
        assert_eq!(device.slots.identity(), identity);
    }
}

#[test]
fn scoped_loan_rejects_a_second_location_even_with_the_same_enrollment() {
    use core::cell::Cell;

    for redirect_owner in [false, true] {
        let mut device = Probe::new(SINGLE_PAGE);
        let alias = Enrollment::bind(SINGLE_PAGE, device.slots.banks()).unwrap();
        device.alternate = Some((alias, Vec::new()));
        let returning = Cell::new(false);
        let result = Enrollment::with_scratch(
            &mut device,
            |probe| {
                if !returning.replace(true) {
                    return probe.locate();
                }
                let (other_owner, other_slot) = probe.alternate.as_mut()?;
                if redirect_owner {
                    Some((other_owner, probe.slots.banks()))
                } else {
                    let mut slots = probe.slots.banks();
                    slots.previous = other_slot;
                    Some((&probe.owner, slots))
                }
            },
            |_, _| 42,
        );
        assert_eq!(result, None);
        assert!(returning.get());
        assert!(device.slots.identity().iter().all(|&(_, _, cap)| cap == 0));
        assert_eq!(device.alternate.unwrap().1.capacity(), 0);
    }
}

#[test]
fn scoped_loan_withholds_the_result_on_missing_or_occupied_return_slots() {
    use core::cell::Cell;
    for missing in [true, false] {
        let mut device = Probe::new(SINGLE_PAGE);
        let returning = Cell::new(false);
        let result = Enrollment::with_scratch(
            &mut device,
            |device| {
                if returning.replace(true) {
                    if missing {
                        return None;
                    }
                    device.slots.previous = Vec::with_capacity(1);
                }
                device.locate()
            },
            |_, _| 42,
        );
        assert_eq!(result, None);
        assert!(returning.get());
        assert_eq!(device.slots.previous.capacity(), usize::from(!missing));
        assert_eq!(device.slots.current.capacity(), 0);
    }
    let mut device = Probe::new(SINGLE_PAGE);
    mem::swap(&mut device.slots.current, &mut device.slots.previous);
    let swapped = device.slots.identity();
    assert_eq!(
        Enrollment::with_scratch(&mut device, Probe::locate, |_, _| unreachable!()),
        None::<((), _)>
    );
    assert_eq!(device.slots.identity(), swapped);
}

#[test]
fn slices_return_to_the_ordered_owner_even_after_an_ordinary_planner_error() {
    assert_eq!(
        SINGLE_PAGE,
        Demand {
            nodes: 29,
            jobs: 29,
            claims: 845
        }
    );
    let mut owner = banks(SINGLE_PAGE);
    let identity = owner.identity();
    let key = Enrollment::bind(SINGLE_PAGE, owner.banks()).unwrap();
    fn plan(scratch: PlannerScratch<'_>, refuse: bool) -> Result<(), &'static str> {
        assert_eq!((scratch.nodes.len(), scratch.jobs.len()), (29, 29));
        scratch.current_claims[0] = Extent { start: 11, end: 12 };
        scratch.previous_claims[0] = Extent { start: 7, end: 8 };
        if refuse { Err("planner-error") } else { Ok(()) }
    }
    for ordinary in [Ok(()), Err("planner-error")] {
        let mut loan = key.take(owner.banks()).unwrap();
        assert_eq!(loan.identity(), identity);
        assert!(
            owner
                .identity()
                .iter()
                .all(|&(_, len, cap)| (len, cap) == (0, 0))
        );
        assert!(key.take(owner.banks()).is_none());
        let result = plan(loan.scratch(), ordinary.is_err());
        assert!(key.restore(owner.banks(), loan));
        assert_eq!(owner.identity(), identity);
        assert_eq!(owner.current[0].start, 11);
        assert_eq!(owner.previous[0].start, 7);
        assert_eq!(result, ordinary);
    }
}

#[test]
fn malformed_lengths_are_refused_before_any_bank_moves() {
    for index in 0..4 {
        for extra in [false, true] {
            let mut owner = banks(SINGLE_PAGE);
            let key = Enrollment::bind(SINGLE_PAGE, owner.banks()).unwrap();
            // Replace only the logical length when short; preserve all four
            // capacities and allocations to exercise the length check itself.
            fn resize<T: Default>(v: &mut Vec<T>, extra: bool) {
                if extra {
                    v.push(T::default());
                } else {
                    v.pop().unwrap();
                }
            }
            match index {
                0 => resize(&mut owner.nodes, extra),
                1 => resize(&mut owner.jobs, extra),
                2 | 3 => {
                    let v = if index == 2 {
                        &mut owner.current
                    } else {
                        &mut owner.previous
                    };
                    if extra {
                        v.push(EMPTY);
                    } else {
                        v.pop().unwrap();
                    }
                }
                _ => unreachable!(),
            }
            let before = owner.identity();
            assert!(Enrollment::bind(SINGLE_PAGE, owner.banks()).is_none());
            assert!(key.take(owner.banks()).is_none());
            assert_eq!(owner.identity(), before);
        }
    }
}

#[test]
fn equal_sized_peer_swap_and_foreign_owner_are_refused_before_transfer() {
    let mut owner = banks(SINGLE_PAGE);
    let mut other = banks(SINGLE_PAGE);
    let key = Enrollment::bind(SINGLE_PAGE, owner.banks()).unwrap();
    let other_before = other.identity();
    assert!(key.take(other.banks()).is_none());
    assert_eq!(other.identity(), other_before);
    mem::swap(&mut owner.current, &mut owner.previous);
    let swapped = owner.identity();
    assert!(key.take(owner.banks()).is_none());
    assert_eq!(owner.identity(), swapped);
    mem::swap(&mut owner.current, &mut owner.previous);
    let mut loan = key.take(owner.banks()).unwrap();
    mem::swap(&mut loan.current, &mut loan.previous);
    assert!(!key.restore(owner.banks(), loan));
    assert!(owner.identity().iter().all(|&(_, _, cap)| cap == 0));
}

#[test]
fn a_replaced_vacant_slot_cannot_be_overwritten_on_return() {
    let mut owner = banks(SINGLE_PAGE);
    let key = Enrollment::bind(SINGLE_PAGE, owner.banks()).unwrap();
    let loan = key.take(owner.banks()).unwrap();
    owner.previous = Vec::with_capacity(1);
    let changed = owner.identity();
    assert!(!key.restore(owner.banks(), loan));
    assert_eq!(owner.identity(), changed);
}

#[test]
fn publication_bounds_are_independent_per_bank_and_phase() {
    assert_eq!(
        publication_demand([SINGLE_PAGE; 3], SINGLE_PAGE.nodes),
        Ok(SINGLE_PAGE)
    );
    let phases = [
        Demand {
            nodes: 9,
            jobs: 1,
            claims: 13,
        },
        Demand {
            nodes: 8,
            jobs: 2,
            claims: 14,
        },
        Demand {
            nodes: 7,
            jobs: 1,
            claims: 15,
        },
    ];
    for at in 0..3 {
        let mut rotated = phases;
        rotated.rotate_left(at);
        assert_eq!(
            publication_demand(rotated, 9),
            Ok(Demand {
                nodes: 9,
                jobs: 2,
                claims: 15
            })
        );
        assert!(publication_demand(rotated, 8).is_err());
        for invalid in [
            Demand {
                nodes: 0,
                ..phases[at]
            },
            Demand {
                jobs: 0,
                ..phases[at]
            },
            Demand {
                claims: 0,
                ..phases[at]
            },
        ] {
            let mut malformed = phases;
            malformed[at] = invalid;
            assert!(publication_demand(malformed, 9).is_err());
        }
    }
}

#[test]
fn fixed_length_patch_reserves_prospective_capacity_before_the_first_loan() {
    use super::super::contract::resources;

    // Host-only bound for the existing paired wire oracle. Both initially
    // retained trees have the same demand. Their reports start in two data
    // ranges. Patching the boundary adds a third range and splits the index
    // map even though the file count and index page count remain unchanged.
    let mounted = resources(8);
    let patched = resources(9);
    assert_eq!(mounted.previous_claims, mounted.planner.claims);
    let phases = [mounted.planner, mounted.planner, patched.planner];
    let limits = publication_demand(phases, mounted.lookup).unwrap();
    assert_eq!(limits, patched.planner);
    assert_eq!(
        publication_demand(phases, mounted.lookup - 1),
        Err("native-planner-capacity")
    );
    assert_eq!(
        limits,
        Demand {
            nodes: 1015,
            jobs: 1,
            claims: 1023
        }
    );
    assert_eq!(mounted.planner.claims, 1021);
    assert_eq!(patched.previous_claims, limits.claims);
    assert_eq!((patched.lookup, patched.scan), (1015, 86));
    assert_eq!(
        (
            patched.path.directory_blocks.get(),
            patched.path.index_blocks.get()
        ),
        (51, 35)
    );
    assert_eq!(patched.path.data_transfer.get(), 1);

    for claims in [mounted.planner.claims, limits.claims - 1] {
        let mut owner = banks(Demand { claims, ..limits });
        let before = owner.identity();
        assert!(Enrollment::bind(limits, owner.banks()).is_none());
        assert_eq!(owner.identity(), before);
    }
    for peer in [false, true] {
        let mut owner = banks(limits);
        if peer {
            owner.previous.pop().unwrap();
        } else {
            owner.current.pop().unwrap();
        }
        let before = owner.identity();
        assert!(Enrollment::bind(limits, owner.banks()).is_none());
        assert_eq!(owner.identity(), before);
    }

    let mut owner = banks(limits);
    let before = owner.identity();
    let enrollment = Enrollment::bind(limits, owner.banks()).unwrap();
    // Independent prospective validation, retained scans and lookup must all
    // be possible with these existing allocations. The next namespace growth
    // requires a different reservation and is outside this patch.
    for demand in [mounted.planner, patched.planner] {
        let mut loan = enrollment.take(owner.banks()).unwrap();
        let scratch = loan.scratch();
        demand
            .require_capacity(
                scratch.nodes.len(),
                scratch.jobs.len(),
                scratch
                    .current_claims
                    .len()
                    .min(scratch.previous_claims.len()),
                patched.lookup,
            )
            .unwrap();
        assert!(enrollment.restore(owner.banks(), loan));
        assert_eq!(owner.identity(), before);
    }
    assert!(
        limits
            .require_capacity(limits.nodes, limits.jobs, limits.claims, patched.lookup - 1)
            .is_err()
    );
    assert!(
        resources(10)
            .planner
            .require_capacity(limits.nodes, limits.jobs, limits.claims, patched.lookup)
            .is_err()
    );
    assert_eq!(owner.identity(), before);
}
