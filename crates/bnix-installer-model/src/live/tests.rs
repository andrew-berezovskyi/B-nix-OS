use super::*;
use crate::{Event, Keyboard, Locale, Mode};

fn id(value: u128) -> NonZeroU128 {
    NonZeroU128::new(value).unwrap()
}

fn ready(request: u128) -> Coordinator {
    let mut model = Model::new();
    for event in [
        Event::Continue,
        Event::ChooseLocale(Locale::Ukrainian),
        Event::ChooseKeyboard(Keyboard::Us),
        Event::ChooseMode(Mode::Live),
    ] {
        model.apply(event).unwrap();
    }
    assert_eq!(model.plan(), None);
    Coordinator::begin(model, id(request)).unwrap()
}

#[test]
fn dispatches_chosen_preferences_once_and_waits_for_the_session_id() {
    let mut unfinished = Model::new();
    assert_eq!(
        Coordinator::begin(Model::new(), id(1)).err(),
        Some(Error::NoLiveRequest)
    );
    unfinished.apply(Event::Cancel).unwrap();
    assert_eq!(
        Coordinator::begin(unfinished, id(1)).err(),
        Some(Error::NoLiveRequest)
    );

    let mut live = ready(1);
    let handoff = live.start().unwrap();
    assert_eq!(
        handoff.preferences,
        LivePreferences {
            locale: Locale::Ukrainian,
            keyboard: Keyboard::Us
        }
    );
    assert_eq!(
        (
            handoff.ticket.request(),
            handoff.ticket.attempt(),
            handoff.ticket.phase()
        ),
        (id(1), 1, Phase::Start)
    );
    assert_eq!(live.status(), Status::Starting);
    assert_eq!(live.start(), Err(Error::WrongState));
    assert_eq!(live.retry(), Err(Error::WrongState));
    let receipt = StartResult::Started { session: id(8) };
    live.acknowledge_start(handoff.ticket, receipt).unwrap();
    assert_eq!(live.status(), Status::Started { session: id(8) });
    assert_eq!(
        live.acknowledge_start(handoff.ticket, receipt),
        Err(Error::StaleTicket)
    );
}

#[test]
fn retry_uses_a_fresh_attempt_and_rejects_previous_or_foreign_receipts() {
    let mut live = ready(1);
    let first = live.start().unwrap();
    live.acknowledge_start(first.ticket, StartResult::Unavailable)
        .unwrap();
    assert_eq!(live.status(), Status::Unavailable);
    assert_eq!(live.start(), Err(Error::WrongState));
    let retry = live.retry().unwrap();
    assert_eq!(retry.preferences, first.preferences);
    assert_eq!(retry.ticket.attempt(), first.ticket.attempt() + 1);
    for stale in [
        first.ticket,
        Ticket {
            request: id(2),
            ..retry.ticket
        },
        Ticket {
            phase: Phase::Cancel,
            ..retry.ticket
        },
    ] {
        assert_eq!(
            live.acknowledge_start(stale, StartResult::Started { session: id(8) }),
            Err(Error::StaleTicket)
        );
    }
    assert_eq!(live.status(), Status::Starting);
    live.acknowledge_start(retry.ticket, StartResult::Started { session: id(9) })
        .unwrap();
    assert_eq!(live.status(), Status::Started { session: id(9) });
}

#[test]
fn cancellation_before_dispatch_or_after_definite_unavailability_is_local() {
    for attempted in [false, true] {
        let mut live = ready(1);
        if attempted {
            let request = live.start().unwrap();
            live.acknowledge_start(request.ticket, StartResult::Unavailable)
                .unwrap();
        }
        assert_eq!(live.cancel(), Ok(None));
        assert_eq!(live.status(), Status::Cancelled);
        assert_eq!(live.start(), Err(Error::WrongState));
        assert_eq!(live.retry(), Err(Error::WrongState));
    }
}

#[test]
fn in_flight_cancellation_reports_the_first_conclusive_service_outcome() {
    for start_wins in [false, true] {
        let mut live = ready(1);
        let start = live.start().unwrap();
        let cancel = live.cancel().unwrap().unwrap();
        assert_eq!(cancel.phase(), Phase::Cancel);
        assert_eq!(cancel.attempt(), start.ticket.attempt());
        assert_eq!(live.status(), Status::Cancelling);
        assert_eq!(live.cancel(), Err(Error::WrongState));
        assert_eq!(
            live.acknowledge_cancellation(start.ticket, CancellationResult::StoppedBeforeStart),
            Err(Error::StaleTicket)
        );
        if start_wins {
            live.acknowledge_start(start.ticket, StartResult::Started { session: id(8) })
                .unwrap();
            assert_eq!(
                live.acknowledge_cancellation(cancel, CancellationResult::StoppedBeforeStart),
                Err(Error::StaleTicket)
            );
            assert_eq!(live.status(), Status::Started { session: id(8) });
        } else {
            live.acknowledge_cancellation(cancel, CancellationResult::StoppedBeforeStart)
                .unwrap();
            assert_eq!(
                live.acknowledge_start(start.ticket, StartResult::Started { session: id(8) }),
                Err(Error::StaleTicket)
            );
            assert_eq!(live.status(), Status::Cancelled);
        }
    }
    let mut live = ready(1);
    live.start().unwrap();
    let cancel = live.cancel().unwrap().unwrap();
    live.acknowledge_cancellation(
        cancel,
        CancellationResult::AlreadyStarted { session: id(8) },
    )
    .unwrap();
    assert_eq!(live.status(), Status::Started { session: id(8) });
}

#[test]
fn ambiguity_or_attempt_exhaustion_cannot_dispatch_again() {
    for cancelling in [false, true] {
        let mut live = ready(1);
        let start = live.start().unwrap();
        if cancelling {
            let cancel = live.cancel().unwrap().unwrap();
            live.acknowledge_cancellation(cancel, CancellationResult::Uncertain)
                .unwrap();
        } else {
            live.acknowledge_start(start.ticket, StartResult::Uncertain)
                .unwrap();
        }
        assert_eq!(live.status(), Status::Uncertain);
        assert_eq!(live.start(), Err(Error::WrongState));
        assert_eq!(live.retry(), Err(Error::WrongState));
    }
    let mut exhausted = ready(2);
    exhausted.attempt = u64::MAX;
    exhausted.status = Status::Unavailable;
    assert_eq!(exhausted.retry(), Err(Error::AttemptExhausted));
    assert_eq!(exhausted.status(), Status::Unavailable);
}
