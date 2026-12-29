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
