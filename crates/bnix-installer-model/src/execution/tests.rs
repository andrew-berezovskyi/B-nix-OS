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
        Event::ApproveFixture(fixture),
    ] {
        wizard.apply(event).unwrap();
    }
    wizard
}

fn coordinator() -> Coordinator<'static> {
    Coordinator::begin(approved(fixture(1, 2, 4096)), token(1)).unwrap()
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
        assert_eq!(coordinator.start(), Err(Error::WrongState));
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
        assert_eq!(coordinator.start(), Err(Error::WrongState));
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
    let ticket = coordinator.start().unwrap();
    assert_eq!(ticket.operation(), token(1));
    assert_eq!(ticket.fixture(), coordinator.plan().fixture);
    assert_eq!(ticket.lease(), Some(token(22)));
    assert_eq!(ticket.phase(), Phase::Execute);
    assert_eq!(coordinator.start(), Err(Error::WrongState));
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
        assert_eq!(coordinator.start(), Err(Error::WrongState));
    }
}

#[test]
fn in_flight_cancel_needs_matching_terminal_acknowledgment_and_race_is_final() {
    for completed_first in [false, true] {
        let mut coordinator = coordinator();
        grant(&mut coordinator);
        let execution = coordinator.start().unwrap();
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
fn failed_or_uncertain_execution_does_not_claim_completion_or_safety() {
    for (result, outcome) in [
        (ExecutionResult::Failed, Outcome::ExecutorReportedFailure),
        (ExecutionResult::Uncertain, Outcome::NeedsReview),
    ] {
        let mut coordinator = coordinator();
        grant(&mut coordinator);
        let ticket = coordinator.start().unwrap();
        coordinator.acknowledge_execution(ticket, result).unwrap();
        assert_eq!(coordinator.status(), Status::Finished(outcome));
    }
    let mut coordinator = coordinator();
    grant(&mut coordinator);
    coordinator.start().unwrap();
    let cancel = coordinator.cancel().unwrap().unwrap();
    coordinator
        .acknowledge_cancellation(cancel, CancellationResult::Uncertain)
        .unwrap();
    assert_eq!(coordinator.status(), Status::Finished(Outcome::NeedsReview));
}
