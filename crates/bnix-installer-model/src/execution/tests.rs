use super::*;
use crate::{Components, Event, Keyboard, Locale, Mode, Privacy, Profile, Target, Updates};

fn token(value: u128) -> NonZeroU128 {
    NonZeroU128::new(value).unwrap()
}

fn fixture(id: u64, revision: u64, capacity: u64) -> Fixture {
    Fixture::new(id, revision, capacity).unwrap()
}

fn approved(fixture: Fixture) -> Model<'static> {
    let mut wizard = Model::new();
    for event in [
        Event::Continue,
        Event::ChooseLocale(Locale::English),
        Event::ChooseKeyboard(Keyboard::Us),
        Event::ChooseMode(Mode::Install),
        Event::ChooseComponents(Components::Base),
        Event::ChooseTarget(Target::Disposable(fixture)),
        Event::Continue,
        Event::ChooseProfile(Profile::new("owner", "bnix-test").unwrap()),
        Event::ChoosePrivacy(Privacy::LocalOnly),
        Event::ChooseUpdates(Updates::Offline),
    ] {
        wizard.apply(event).unwrap();
    }
    let review = wizard.review().unwrap();
    wizard.apply(Event::ApprovePlan(review)).unwrap();
    wizard
}

fn coordinator() -> Coordinator<'static> {
    Coordinator::begin(approved(fixture(1, 2, 4096)), token(1)).unwrap()
}

fn test_estimate() -> capacity::Estimate {
    capacity::Estimate {
        base_bytes: NonZeroU64::new(512).unwrap(),
        extra_desktop_bytes: None,
        reserved_bytes: 3584,
    }
}

#[test]
fn oversized_plan_cannot_issue_a_write_ticket_and_exact_fit_can_retry() {
    let mut coordinator = coordinator();
    grant(&mut coordinator);
    assert_eq!(
        coordinator.start(capacity::Estimate {
            reserved_bytes: 3585,
            ..test_estimate()
        }),
        Err(Error::Capacity(capacity::Error::InsufficientCapacity {
            required_bytes: 4608,
            available_bytes: 4096,
        }))
    );
    assert_eq!(coordinator.status(), Status::Ready { lease: token(22) });
    let dispatch = coordinator.start(test_estimate()).unwrap();
    assert_eq!(dispatch.phase(), Phase::Execute);
    assert_eq!(dispatch.lease(), Some(token(22)));
    assert_eq!(coordinator.start(test_estimate()), Err(Error::WrongState));
}

fn grant(coordinator: &mut Coordinator<'_>) {
    let check = coordinator.revalidation_ticket().unwrap();
    coordinator
        .revalidate(
            check,
            Revalidation::Granted {
                observed: check.fixture(),
                lease: token(22),
            },
        )
        .unwrap();
}

#[test]
fn denies_unconfirmed_live_cancelled_or_finished_preview() {
    let mut live = Model::new();
    for event in [
        Event::Continue,
        Event::ChooseLocale(Locale::English),
        Event::ChooseKeyboard(Keyboard::Us),
        Event::ChooseMode(Mode::Live),
    ] {
        live.apply(event).unwrap();
    }
    let mut cancelled = approved(fixture(1, 2, 4096));
    cancelled.apply(Event::Cancel).unwrap();
    let mut finished = approved(fixture(1, 2, 4096));
    finished.apply(Event::FinishPlanning).unwrap();
    for wizard in [Model::new(), live, cancelled, finished] {
        assert_eq!(
            Coordinator::begin(wizard, token(1)).err(),
            Some(Error::NoApproval)
        );
    }
}

#[test]
fn revalidation_requires_exact_target_even_with_matching_ticket() {
    for observed in [
        fixture(3, 2, 4096),
        fixture(1, 3, 4096),
        fixture(1, 2, 8192),
    ] {
        let mut coordinator = coordinator();
        assert_eq!(coordinator.start(test_estimate()), Err(Error::WrongState));
        let ticket = coordinator.revalidation_ticket().unwrap();
        coordinator
            .revalidate(
                ticket,
                Revalidation::Granted {
                    observed,
                    lease: token(22),
                },
            )
            .unwrap();
        assert_eq!(
            coordinator.status(),
            Status::Finished(Outcome::TargetChanged)
        );
        assert_eq!(coordinator.start(test_estimate()), Err(Error::WrongState));
        assert_eq!(
            coordinator.revalidate(ticket, Revalidation::Denied),
            Err(Error::StaleTicket)
        );
    }
    let mut coordinator = coordinator();
    coordinator
        .revalidate(
            coordinator.revalidation_ticket().unwrap(),
            Revalidation::Denied,
        )
        .unwrap();
    assert_eq!(
        coordinator.status(),
        Status::Finished(Outcome::TargetRejected)
    );
}

#[test]
fn rejects_foreign_operation_fixture_phase_and_lease_before_reporting_completion() {
    let mut coordinator = coordinator();
    grant(&mut coordinator);
    let ticket = coordinator.start(test_estimate()).unwrap();
    assert_eq!(ticket.operation(), token(1));
    assert_eq!(ticket.fixture(), coordinator.plan().fixture);
    assert_eq!(ticket.lease(), Some(token(22)));
    assert_eq!(ticket.phase(), Phase::Execute);
    assert_eq!(coordinator.start(test_estimate()), Err(Error::WrongState));
    for foreign in [
        Ticket {
            operation: token(2),
            ..ticket
        },
        Ticket {
            fixture: fixture(3, 2, 4096),
            ..ticket
        },
        Ticket {
            phase: Phase::Cancel,
            ..ticket
        },
        Ticket {
            lease: Some(token(23)),
            ..ticket
        },
    ] {
        assert_eq!(
            coordinator.acknowledge_execution(foreign, ExecutionResult::ReportedCompletion),
            Err(Error::StaleTicket)
        );
        assert_eq!(coordinator.status(), Status::Running { lease: token(22) });
    }
    coordinator
        .acknowledge_execution(ticket, ExecutionResult::ReportedCompletion)
        .unwrap();
    assert_eq!(
        coordinator.status(),
        Status::Finished(Outcome::ExecutorReportedCompletion)
    );
    assert_eq!(
        coordinator.acknowledge_execution(ticket, ExecutionResult::ReportedCompletion),
        Err(Error::StaleTicket)
    );
}

#[test]
fn cancels_before_dispatch_and_invalidates_late_revalidation() {
    for validated in [false, true] {
        let mut coordinator = coordinator();
        let ticket = coordinator.revalidation_ticket().unwrap();
        if validated {
            grant(&mut coordinator);
        }
        assert_eq!(coordinator.cancel(), Ok(None));
        assert_eq!(
            coordinator.status(),
            Status::Finished(Outcome::CancelledBeforeDispatch)
        );
        assert_eq!(
            coordinator.revalidate(
                ticket,
                Revalidation::Granted {
                    observed: ticket.fixture(),
                    lease: token(22),
                }
            ),
            Err(Error::StaleTicket)
        );
        assert_eq!(coordinator.start(test_estimate()), Err(Error::WrongState));
    }
}

#[test]
fn in_flight_cancel_needs_matching_terminal_acknowledgment_and_race_is_final() {
    for completed_first in [false, true] {
        let mut coordinator = coordinator();
        grant(&mut coordinator);
        let execution = coordinator.start(test_estimate()).unwrap();
        let cancellation = coordinator.cancel().unwrap().unwrap();
        assert_eq!(
            coordinator.status(),
            Status::Cancelling { lease: token(22) }
        );
        assert_eq!(coordinator.cancel(), Err(Error::WrongState));
        assert_eq!(
            coordinator
                .acknowledge_cancellation(execution, CancellationResult::StoppedBeforeActivation),
            Err(Error::StaleTicket)
        );
        if completed_first {
            coordinator
                .acknowledge_execution(execution, ExecutionResult::ReportedCompletion)
                .unwrap();
            assert_eq!(
                coordinator.acknowledge_cancellation(
                    cancellation,
                    CancellationResult::StoppedBeforeActivation
                ),
                Err(Error::StaleTicket)
            );
            assert_eq!(
                coordinator.status(),
                Status::Finished(Outcome::ExecutorReportedCompletion)
            );
        } else {
            coordinator
                .acknowledge_cancellation(cancellation, CancellationResult::StoppedBeforeActivation)
                .unwrap();
            assert_eq!(
                coordinator.acknowledge_execution(execution, ExecutionResult::ReportedCompletion),
                Err(Error::StaleTicket)
            );
            assert_eq!(
                coordinator.status(),
                Status::Finished(Outcome::ExecutorReportedCancellation)
            );
        }
    }
}

#[test]
fn definite_execution_failure_conveys_no_reconciliation_or_success() {
    let mut coordinator = coordinator();
    grant(&mut coordinator);
    let execution = coordinator.start(test_estimate()).unwrap();
    coordinator
        .acknowledge_execution(execution, ExecutionResult::Failed)
        .unwrap();
    assert_eq!(
        coordinator.status(),
        Status::Finished(Outcome::ExecutorReportedFailure)
    );
    assert_eq!(coordinator.reconciliation_ticket(), None);
}

#[test]
fn accepts_measured_progress_monotonically_without_inferring_completion() {
    let mut coordinator = coordinator();
    assert_eq!(coordinator.progress(), None);
    grant(&mut coordinator);
    let execution = coordinator.start(test_estimate()).unwrap();
    let total = NonZeroU64::new(u64::MAX).unwrap();
    for completed in [0, 3, u64::MAX] {
        coordinator
            .observe_progress(execution, completed, total)
            .unwrap();
        assert_eq!(coordinator.progress(), Some(Progress { completed, total }));
        assert_eq!(coordinator.status(), Status::Running { lease: token(22) });
    }
    coordinator
        .acknowledge_execution(execution, ExecutionResult::Failed)
        .unwrap();
    assert_eq!(
        coordinator.status(),
        Status::Finished(Outcome::ExecutorReportedFailure)
    );
    assert_eq!(
        coordinator.progress(),
        Some(Progress {
            completed: u64::MAX,
            total
        })
    );
    assert_eq!(
        coordinator.observe_progress(execution, u64::MAX, total),
        Err(ProgressError::StaleTicket)
    );
}

#[test]
fn fails_closed_on_foreign_tickets_and_invalid_counts() {
    let mut coordinator = coordinator();
    let total = NonZeroU64::new(5).unwrap();
    assert_eq!(
        coordinator.observe_progress(coordinator.revalidation_ticket().unwrap(), 0, total),
        Err(ProgressError::StaleTicket),
    );
    grant(&mut coordinator);
    let execution = coordinator.start(test_estimate()).unwrap();
    for invalid in [
        Ticket {
            operation: token(3),
            ..execution
        },
        Ticket {
            fixture: fixture(2, 2, 4096),
            ..execution
        },
        Ticket {
            lease: Some(token(23)),
            ..execution
        },
        Ticket {
            phase: Phase::Cancel,
            ..execution
        },
    ] {
        assert_eq!(
            coordinator.observe_progress(invalid, 1, total),
            Err(ProgressError::StaleTicket)
        );
    }
    assert_eq!(coordinator.progress(), None);
    coordinator.observe_progress(execution, 2, total).unwrap();
    for completed in [0, 1, 2] {
        assert_eq!(
            coordinator.observe_progress(execution, completed, total),
            Err(ProgressError::NonIncreasing)
        );
    }
    assert_eq!(
        coordinator.observe_progress(execution, 6, total),
        Err(ProgressError::AboveTotal)
    );
    assert_eq!(
        coordinator.observe_progress(execution, 3, NonZeroU64::new(6).unwrap()),
        Err(ProgressError::TotalChanged),
    );
    assert_eq!(
        coordinator.progress(),
        Some(Progress {
            completed: 2,
            total
        })
    );
    coordinator.observe_progress(execution, 3, total).unwrap();
}

#[test]
fn cancellation_freezes_last_progress_and_late_reports_remain_stale() {
    let mut coordinator = coordinator();
    grant(&mut coordinator);
    let execution = coordinator.start(test_estimate()).unwrap();
    let total = NonZeroU64::new(5).unwrap();
    coordinator.observe_progress(execution, 1, total).unwrap();
    let cancel = coordinator.cancel().unwrap().unwrap();
    for ticket in [execution, cancel] {
        assert_eq!(
            coordinator.observe_progress(ticket, 2, total),
            Err(ProgressError::StaleTicket)
        );
    }
    coordinator
        .acknowledge_cancellation(cancel, CancellationResult::StoppedBeforeActivation)
        .unwrap();
    assert_eq!(
        coordinator.observe_progress(execution, 3, total),
        Err(ProgressError::StaleTicket)
    );
    assert_eq!(
        coordinator.progress(),
        Some(Progress {
            completed: 1,
            total
        })
    );
}

#[test]
fn reconciles_original_operation_and_lease_only_on_conclusive_evidence() {
    for (cancel_first, result, outcome) in [
        (
            false,
            ReconciliationResult::DurablyActivated,
            Outcome::ReconciledActivation,
        ),
        (
            true,
            ReconciliationResult::QuiescentWithoutActivation,
            Outcome::ReconciledWithoutActivation,
        ),
    ] {
        let mut coordinator = coordinator();
        assert!(coordinator.reconciliation_ticket().is_none());
        grant(&mut coordinator);
        let execution = coordinator.start(test_estimate()).unwrap();
        let cancel = if cancel_first {
            let cancel = coordinator.cancel().unwrap().unwrap();
            coordinator
                .acknowledge_cancellation(cancel, CancellationResult::Uncertain)
                .unwrap();
            Some(cancel)
        } else {
            coordinator
                .acknowledge_execution(execution, ExecutionResult::Uncertain)
                .unwrap();
            None
        };

        let inquiry = coordinator.reconciliation_ticket().unwrap();
        assert_eq!(inquiry.operation(), execution.operation());
        assert_eq!(inquiry.fixture(), execution.fixture());
        assert_eq!(inquiry.lease(), execution.lease());
        assert_eq!(inquiry.phase(), Phase::Reconcile);
        assert_eq!(coordinator.start(test_estimate()), Err(Error::WrongState));
        assert_eq!(coordinator.cancel(), Err(Error::WrongState));
        assert_eq!(
            coordinator.observe_progress(execution, 1, NonZeroU64::MIN),
            Err(ProgressError::StaleTicket)
        );
        assert_eq!(
            coordinator.acknowledge_execution(execution, ExecutionResult::ReportedCompletion),
            Err(Error::StaleTicket)
        );
        if let Some(cancel) = cancel {
            assert_eq!(
                coordinator
                    .acknowledge_cancellation(cancel, CancellationResult::StoppedBeforeActivation),
                Err(Error::StaleTicket)
            );
        }
        assert_eq!(coordinator.reconciliation_ticket(), Some(inquiry));
        coordinator
            .acknowledge_reconciliation(inquiry, result)
            .unwrap();
        assert_eq!(coordinator.status(), Status::Finished(outcome));
        assert_eq!(coordinator.reconciliation_ticket(), None);
        assert_eq!(
            coordinator.acknowledge_reconciliation(inquiry, result),
            Err(Error::StaleTicket)
        );
        assert_eq!(coordinator.start(test_estimate()), Err(Error::WrongState));
    }
}

#[test]
fn wrong_reconciliation_phase_operation_fixture_or_lease_leaves_inquiry_pending() {
    let mut coordinator = coordinator();
    grant(&mut coordinator);
    let execution = coordinator.start(test_estimate()).unwrap();
    coordinator
        .acknowledge_execution(execution, ExecutionResult::Uncertain)
        .unwrap();
    let inquiry = coordinator.reconciliation_ticket().unwrap();
    for foreign in [
        execution,
        Ticket {
            operation: token(99),
            ..inquiry
        },
        Ticket {
            fixture: fixture(1, 3, 4096),
            ..inquiry
        },
        Ticket {
            lease: Some(token(23)),
            ..inquiry
        },
    ] {
        assert_eq!(
            coordinator.acknowledge_reconciliation(foreign, ReconciliationResult::DurablyActivated),
            Err(Error::StaleTicket)
        );
        assert_eq!(
            coordinator.status(),
            Status::Reconciling { lease: token(22) }
        );
        assert_eq!(coordinator.reconciliation_ticket(), Some(inquiry));
    }
}
