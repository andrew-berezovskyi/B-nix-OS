use super::*;
use crate::{
    Snapshot,
    tests::{pid, sample},
    view::Sort,
};

#[test]
fn absent_or_cancelled_review_never_contacts_the_backend() {
    let mut review = TerminationReview::default();
    let mut view = View::<1>::default();
    assert_eq!(review.stage(&view), None);
    assert_eq!(
        review.confirm(&view, |_| panic!("no selected process")),
        Err(ReviewError::NothingPending)
    );
    let wire = sample(10, &[(1, 2, None, None)]);
    let snapshot = Snapshot::decode(&wire).unwrap();
    view.refresh(&snapshot, None, Sort::Pid).unwrap();
    assert_eq!(
        review.stage(&view),
        None,
        "a displayed row is not a selection"
    );
    let identity = Identity::from(snapshot.process(pid(1)).unwrap());
    assert!(view.select(identity));
    assert_eq!(review.stage(&view), Some(identity));
    review.cancel();
    assert_eq!(
        review.confirm(&view, |_| panic!("review cancelled")),
        Err(ReviewError::NothingPending)
    );
}

#[test]
fn changed_selection_disappearance_and_reused_pid_require_new_review() {
    let wire = sample(10, &[(1, 2, None, None), (2, 3, None, None)]);
    let old = Snapshot::decode(&wire).unwrap();
    let original = Identity::from(old.process(pid(1)).unwrap());
    let other = Identity::from(old.process(pid(2)).unwrap());

    for latest in [
        sample(20, &[(1, 2, None, None), (2, 3, None, None)]),
        sample(20, &[(1, 4, None, None)]),
        sample(20, &[]),
    ] {
        let mut view = View::<2>::default();
        view.refresh(&old, None, Sort::Pid).unwrap();
        assert!(view.select(original));
        let mut review = TerminationReview::default();
        assert_eq!(review.stage(&view), Some(original));

        let snapshot = Snapshot::decode(&latest).unwrap();
        view.refresh(&snapshot, Some(&old), Sort::Pid).unwrap();
        if let Some(process) = snapshot.process(pid(1)) {
            let new = Identity::from(process);
            assert!(view.select(if new == original { other } else { new }));
        }
        assert_eq!(
            review.confirm(&view, |_| panic!("selection or generation changed")),
            Err(ReviewError::SelectionChanged)
        );
        assert_eq!(
            review.confirm(&view, |_| panic!("review already consumed")),
            Err(ReviewError::NothingPending)
        );
    }
}

#[test]
fn exact_identity_reaches_the_authorized_service_once_without_inferring_exit() {
    let wire = sample(10, &[(17, 29, None, None)]);
    let snapshot = Snapshot::decode(&wire).unwrap();
    let identity = Identity::from(snapshot.process(pid(17)).unwrap());
    let mut view = View::<1>::default();
    view.refresh(&snapshot, None, Sort::Pid).unwrap();
    assert!(view.select(identity));

    for outcome in [
        RequestOutcome::Accepted,
        RequestOutcome::StaleIdentity,
        RequestOutcome::PermissionDenied,
        RequestOutcome::Protected,
        RequestOutcome::Unavailable,
        RequestOutcome::Unknown,
    ] {
        let mut review = TerminationReview::default();
        assert_eq!(review.stage(&view), Some(identity));
        assert_eq!(
            review.confirm(&view, |expected| {
                assert_eq!(expected, identity);
                outcome
            }),
            Ok(outcome)
        );
        assert_eq!(view.selected(), Some(identity));
        assert_eq!(view.rows().len(), 1);
        assert_eq!(
            review.confirm(&view, |_| panic!("request already consumed")),
            Err(ReviewError::NothingPending)
        );
    }

    let wire = sample(30, &[]);
    let latest = Snapshot::decode(&wire).unwrap();
    view.refresh(&latest, Some(&snapshot), Sort::Pid).unwrap();
    assert_eq!(view.rows().len(), 0);
    assert_eq!(view.selected(), None);
}
