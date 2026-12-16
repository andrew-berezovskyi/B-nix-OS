use super::*;
use crate::tests::{pid, sample};

fn pids<const CAPACITY: usize>(view: &View<CAPACITY>) -> impl Iterator<Item = u32> + '_ {
    view.rows().map(|row| row.process.pid.get())
}

#[test]
fn sorts_available_metrics_first_and_breaks_ties_by_pid() {
    let prior = sample(
        100,
        &[
            (1, 1, Some(0), None),
            (2, 1, Some(0), None),
            (3, 1, Some(3), None),
            (4, 1, Some(0), None),
        ],
    );
    let now = sample(
        110,
        &[
            (1, 1, Some(3), None),
            (2, 1, Some(3), Some(0)),
            (3, 1, Some(3), Some(4096)),
            (4, 1, None, Some(4096)),
        ],
    );
    let mut view = View::<4>::default();
    view.refresh(
        &Snapshot::decode(&now).unwrap(),
        Some(&Snapshot::decode(&prior).unwrap()),
        Sort::CpuUsage,
    )
    .unwrap();
    assert!(pids(&view).eq([1, 2, 3, 4]));
    assert!(view.rows().map(|row| row.cpu_basis_points).eq([
        Some(3000),
        Some(3000),
        Some(0),
        None
    ]));
    view.sort(Sort::ResidentBytes);
    assert!(pids(&view).eq([3, 4, 2, 1]));
    view.sort(Sort::Pid);
    assert!(pids(&view).eq([1, 2, 3, 4]));
}

#[test]
fn preserves_selection_across_reordering_but_clears_reused_or_missing_pids() {
    let wire = sample(100, &[(1, 1, None, None), (2, 1, None, Some(4096))]);
    let original = Snapshot::decode(&wire).unwrap();
    let mut view = View::<2>::default();
    view.refresh(&original, None, Sort::ResidentBytes).unwrap();
    let selected = Identity::from(original.process(pid(2)).unwrap());
    assert!(view.select(selected));

    let wire = sample(110, &[(1, 1, None, Some(4096)), (2, 1, None, None)]);
    let current = Snapshot::decode(&wire).unwrap();
    view.refresh(&current, Some(&original), Sort::ResidentBytes)
        .unwrap();
    assert!(pids(&view).eq([1, 2]));
    assert_eq!(view.selected(), Some(selected));
    let missing = Identity {
        pid: pid(3),
        generation: selected.generation,
    };
    assert!(!view.select(missing));
    assert_eq!(view.selected(), Some(selected));

    let wire = sample(120, &[(2, 2, None, None)]);
    let replaced = Snapshot::decode(&wire).unwrap();
    view.refresh(&replaced, Some(&current), Sort::Pid).unwrap();
    assert_eq!(view.selected(), None);
    assert!(!view.select(selected));
    assert!(view.select(Identity::from(replaced.process(pid(2)).unwrap())));
    let empty = sample(130, &[]);
    view.refresh(
        &Snapshot::decode(&empty).unwrap(),
        Some(&replaced),
        Sort::Pid,
    )
    .unwrap();
    assert_eq!(view.selected(), None);
    assert_eq!(view.rows().len(), 0);
}

#[test]
fn capacity_failure_preserves_previous_rows_and_selection() {
    let wire = sample(100, &[(1, 1, None, None)]);
    let first = Snapshot::decode(&wire).unwrap();
    let mut view = View::<1>::default();
    view.refresh(&first, None, Sort::Pid).unwrap();
    let selected = Identity::from(first.process(pid(1)).unwrap());
    assert!(view.select(selected));
    let wire = sample(110, &[(1, 1, None, None), (2, 1, None, None)]);
    let oversized = Snapshot::decode(&wire).unwrap();
    assert_eq!(
        view.refresh(&oversized, Some(&first), Sort::ResidentBytes),
        Err(ViewCapacity)
    );
    assert!(pids(&view).eq([1]));
    assert_eq!(view.selected(), Some(selected));

    let empty = sample(120, &[]);
    let mut empty_view = View::<0>::default();
    assert_eq!(
        empty_view.refresh(&first, None, Sort::Pid),
        Err(ViewCapacity)
    );
    empty_view
        .refresh(&Snapshot::decode(&empty).unwrap(), None, Sort::Pid)
        .unwrap();
    assert_eq!(empty_view.rows().len(), 0);
}
