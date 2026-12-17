use super::*;

type Checks = Scheduler<&'static str, &'static str>;

fn periodic(interval: u64) -> Policy {
    Policy::Periodic {
        interval: NonZeroU64::new(interval).unwrap(),
    }
}

fn scheduler(session: u64, start: Tick, policy: Policy) -> Checks {
    Scheduler::new(NonZeroU64::new(session).unwrap(), start, policy)
}

#[test]
fn automatic_starts_once_at_deadline_and_rearms_from_completion() {
    let mut checks = scheduler(1, 50, periodic(10));
    assert_eq!(checks.status(), &Status::Idle);
    assert_eq!(checks.next_automatic_check(), Some(60));
    assert_eq!(checks.poll(59), Ok(None));
    let first = checks.poll(60).unwrap().unwrap();
    assert_eq!(
        checks.status(),
        &Status::Checking {
            ticket: first,
            at: 60,
            trigger: Trigger::Automatic
        }
    );
    assert_eq!(checks.next_automatic_check(), None);
    assert_eq!(checks.request_manual(61), Err(Error::Busy));
    assert_eq!(checks.poll(70), Ok(None));
    checks
        .complete(80, first, Ok("catalogue missing evidence"))
        .unwrap();
    assert_eq!(
        checks.status(),
        &Status::Checked {
            at: 80,
            result: "catalogue missing evidence"
        }
    );
    assert_eq!(checks.next_automatic_check(), Some(90));
    assert_eq!(checks.poll(89), Ok(None));
    let next = checks.poll(90).unwrap().unwrap();
    assert_ne!(first, next);
}

#[test]
fn manual_policy_still_distinguishes_failure_and_completed_results() {
    let mut checks = scheduler(1, 5, Policy::ManualOnly);
    assert_eq!(checks.poll(100), Ok(None));
    let ticket = checks.request_manual(100).unwrap();
    assert_eq!(
        checks.status(),
        &Status::Checking {
            ticket,
            at: 100,
            trigger: Trigger::Manual
        }
    );
    checks
        .complete(102, ticket, Err("signature refused"))
        .unwrap();
    assert_eq!(
        checks.status(),
        &Status::Failed {
            at: 102,
            error: "signature refused"
        }
    );
    assert_eq!(checks.next_automatic_check(), None);
    let retry = checks.request_manual(103).unwrap();
    checks.complete(105, retry, Ok("current")).unwrap();
    assert_eq!(
        checks.status(),
        &Status::Checked {
            at: 105,
            result: "current"
        }
    );
}

#[test]
fn canceled_duplicate_and_foreign_tickets_cannot_publish_or_move_time() {
    let mut checks = scheduler(1, 0, periodic(10));
    let canceled = checks.request_manual(2).unwrap();
    checks.cancel(4, canceled).unwrap();
    assert_eq!(checks.status(), &Status::Idle);
    assert_eq!(checks.next_automatic_check(), Some(14));
    assert_eq!(
        checks.complete(90, canceled, Ok("late")),
        Err(Error::StaleTicket)
    );

    let active = checks.request_manual(5).unwrap();
    let mut previous_process = scheduler(2, 0, Policy::ManualOnly);
    previous_process.request_manual(0).unwrap();
    let foreign = previous_process.request_manual(1);
    assert_eq!(foreign, Err(Error::Busy));
    let Status::Checking { ticket, .. } = *previous_process.status() else {
        panic!("expected active request")
    };
    previous_process.cancel(1, ticket).unwrap();
    let same_generation = previous_process.request_manual(2).unwrap();
    assert_eq!(active.generation, same_generation.generation);
    assert_eq!(
        checks.complete(80, same_generation, Ok("wrong process")),
        Err(Error::StaleTicket)
    );
    checks.complete(6, active, Ok("new")).unwrap();
    assert_eq!(
        checks.complete(70, active, Err("duplicate")),
        Err(Error::StaleTicket)
    );
    assert_eq!(
        checks.status(),
        &Status::Checked {
            at: 6,
            result: "new"
        }
    );
}

#[test]
fn policy_change_starts_new_interval_and_allows_existing_work_to_finish() {
    let mut checks = scheduler(1, 0, periodic(10));
    checks.set_policy(6, periodic(10)).unwrap();
    assert_eq!(checks.next_automatic_check(), Some(10));
    let active = checks.poll(10).unwrap().unwrap();
    checks.set_policy(12, Policy::ManualOnly).unwrap();
    checks.complete(13, active, Err("unavailable")).unwrap();
    assert_eq!(
        checks.status(),
        &Status::Failed {
            at: 13,
            error: "unavailable"
        }
    );
    assert_eq!(checks.poll(20), Ok(None));
    checks.set_policy(20, periodic(4)).unwrap();
    assert_eq!(checks.next_automatic_check(), Some(24));
    let active = checks.poll(24).unwrap().unwrap();
    checks
        .complete(25, active, Err("still unavailable"))
        .unwrap();
    assert_eq!(checks.next_automatic_check(), Some(29));
}

#[test]
fn rejects_clock_regression_and_counter_overflow_without_state_changes() {
    let mut checks = scheduler(1, u64::MAX - 2, periodic(3));
    assert_eq!(checks.next_automatic_check(), None);
    assert_eq!(checks.poll(u64::MAX), Ok(None));
    assert_eq!(
        checks.request_manual(u64::MAX - 1),
        Err(Error::ClockRegression)
    );
    let ticket = checks.request_manual(u64::MAX).unwrap();
    assert_eq!(
        checks.complete(u64::MAX - 1, ticket, Ok("bad clock")),
        Err(Error::ClockRegression)
    );
    checks.complete(u64::MAX, ticket, Ok("at limit")).unwrap();
    checks.generation = u64::MAX;
    assert_eq!(checks.request_manual(u64::MAX), Err(Error::TicketExhausted));
    assert_eq!(
        checks.status(),
        &Status::Checked {
            at: u64::MAX,
            result: "at limit"
        }
    );
}
