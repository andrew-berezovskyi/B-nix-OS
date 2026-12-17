use super::*;

fn fixture() -> Fixture {
    Fixture::new(2, 1, 64 * 1024 * 1024).unwrap()
}

fn to_mode(model: &mut Model<'static>) {
    for event in [
        Event::Continue,
        Event::ChooseLocale(Locale::English),
        Event::ChooseKeyboard(Keyboard::Us),
    ] {
        model.apply(event).unwrap();
    }
}

fn to_target(model: &mut Model<'static>) {
    to_mode(model);
    model.apply(Event::ChooseMode(Mode::Install)).unwrap();
    model
        .apply(Event::ChooseComponents(Components::BaseAndDesktop))
        .unwrap();
}

fn to_confirm(model: &mut Model<'static>, selected: Fixture) {
    for event in [
        Event::ChooseTarget(Target::Disposable(selected)),
        Event::Continue,
        Event::ChooseProfile(Profile::new("owner", "bnix-test").unwrap()),
        Event::ChoosePrivacy(Privacy::LocalOnly),
        Event::ChooseUpdates(Updates::Offline),
    ] {
        model.apply(event).unwrap();
        assert!(model.plan().is_none());
    }
    assert_eq!(model.screen(), Screen::Confirm);
}

#[test]
fn plans_only_after_explicit_confirmation_and_reports_planning_outcome() {
    let mut model = Model::new();
    to_target(&mut model);
    to_confirm(&mut model, fixture());
    assert_eq!(model.apply(Event::FinishPlanning), Err(Error::WrongScreen));
    let reviewed = model.review().unwrap();
    model.apply(Event::ApprovePlan(reviewed)).unwrap();
    assert_eq!(
        model.execution_status(),
        Some(ExecutionStatus::AwaitingExecutor)
    );
    let plan = model.plan().unwrap();
    assert_eq!(plan.fixture, fixture());
    assert_eq!(
        (plan.locale, plan.keyboard),
        (Locale::English, Keyboard::Us)
    );
    assert_eq!(plan.components, Components::BaseAndDesktop);
    assert_eq!(plan.profile.user(), "owner");
    assert_eq!(plan.profile.computer(), "bnix-test");
    assert_eq!(model.final_state(), None);
    model.apply(Event::FinishPlanning).unwrap();
    assert_eq!(model.final_state(), Some(Final::PlanReady));
    assert_eq!(model.execution_status(), None);
    assert_eq!(model.plan(), Some(plan));
}

#[test]
fn read_only_and_unsupported_targets_are_rejected_at_selection() {
    let mut model = Model::new();
    to_target(&mut model);
    for (target, expected) in [
        (Target::ReadOnly, Error::ReadOnlyTarget),
        (Target::Unsupported, Error::UnsupportedTarget),
    ] {
        assert_eq!(model.apply(Event::ChooseTarget(target)), Err(expected));
        assert_eq!(model.screen(), Screen::Target);
        assert_eq!(model.fixture(), None);
        assert_eq!(model.plan(), None);
    }
}

#[test]
fn confirms_identity_revision_and_capacity_and_rejects_stale_target_after_back() {
    let mut model = Model::new();
    to_target(&mut model);
    let original = fixture();
    to_confirm(&mut model, original);
    let reviewed = model.review().unwrap();
    for mismatched in [
        Fixture::new(
            original.id() + 1,
            original.revision(),
            original.capacity_bytes(),
        )
        .unwrap(),
        Fixture::new(
            original.id(),
            original.revision() + 1,
            original.capacity_bytes(),
        )
        .unwrap(),
        Fixture::new(
            original.id(),
            original.revision(),
            original.capacity_bytes() + 512,
        )
        .unwrap(),
    ] {
        assert_eq!(
            model.apply(Event::ApprovePlan(Plan {
                fixture: mismatched,
                ..reviewed
            })),
            Err(Error::ConfirmationMismatch)
        );
        assert_eq!(model.screen(), Screen::Confirm);
        assert!(model.plan().is_none());
    }
    for _ in 0..5 {
        model.apply(Event::Back).unwrap();
    }
    assert_eq!(model.screen(), Screen::Target);
    assert_eq!(model.fixture(), None);
    let current = Fixture::new(
        original.id(),
        original.revision() + 1,
        original.capacity_bytes(),
    )
    .unwrap();
    to_confirm(&mut model, current);
    assert_eq!(
        model.apply(Event::ApprovePlan(reviewed)),
        Err(Error::ConfirmationMismatch)
    );
    let refreshed = model.review().unwrap();
    model.apply(Event::ApprovePlan(refreshed)).unwrap();
    assert_eq!(model.plan().unwrap().fixture, current);
}

#[test]
fn changed_profile_requires_a_new_review_even_when_the_fixture_matches() {
    let mut model = Model::new();
    to_target(&mut model);
    to_confirm(&mut model, fixture());
    let previous = model.review().unwrap();
    for _ in 0..3 {
        model.apply(Event::Back).unwrap();
    }
    assert_eq!(model.review(), Err(Error::WrongScreen));
    for event in [
        Event::ChooseProfile(Profile::new("owner", "new-host").unwrap()),
        Event::ChoosePrivacy(Privacy::LocalOnly),
        Event::ChooseUpdates(Updates::Offline),
    ] {
        model.apply(event).unwrap();
    }
    let current = model.review().unwrap();
    assert_eq!(current.fixture, previous.fixture);
    assert_eq!(
        model.apply(Event::ApprovePlan(previous)),
        Err(Error::ConfirmationMismatch)
    );
    assert_eq!(model.execution_status(), None);
    assert_eq!(model.plan(), None);
    model.apply(Event::ApprovePlan(current)).unwrap();
    assert_eq!(model.plan(), Some(current));
}

#[test]
fn live_from_a_previous_target_path_never_has_a_plan() {
    let mut model = Model::new();
    to_target(&mut model);
    model
        .apply(Event::ChooseTarget(Target::Disposable(fixture())))
        .unwrap();
    for _ in 0..3 {
        model.apply(Event::Back).unwrap();
    }
    assert_eq!(
        model.apply(Event::ChooseMode(Mode::Manual)),
        Err(Error::ManualUnsupported)
    );
    model.apply(Event::ChooseMode(Mode::Live)).unwrap();
    assert_eq!(
        model.final_state(),
        Some(Final::Live(LivePreferences {
            locale: Locale::English,
            keyboard: Keyboard::Us,
        }))
    );
    assert_eq!(model.fixture(), None);
    assert_eq!(model.components(), None);
    assert_eq!(model.plan(), None);
    assert_eq!(model.review(), Err(Error::WrongScreen));
}

#[test]
fn live_request_uses_the_latest_language_and_keyboard_choices() {
    let mut model = Model::new();
    to_mode(&mut model);
    for event in [
        Event::Back,
        Event::Back,
        Event::ChooseLocale(Locale::Ukrainian),
        Event::ChooseKeyboard(Keyboard::Ukrainian),
        Event::ChooseMode(Mode::Live),
    ] {
        model.apply(event).unwrap();
    }
    assert_eq!(
        model.final_state(),
        Some(Final::Live(LivePreferences {
            locale: Locale::Ukrainian,
            keyboard: Keyboard::Ukrainian,
        }))
    );
    assert_eq!(model.execution_status(), None);
    assert_eq!(
        execution::Coordinator::begin(model, core::num::NonZeroU128::MIN).err(),
        Some(execution::Error::NoApproval)
    );
}

#[test]
fn cancellation_before_approval_or_while_waiting_revokes_pending_plan() {
    for approved in [false, true] {
        let mut model = Model::new();
        to_target(&mut model);
        to_confirm(&mut model, fixture());
        if approved {
            let reviewed = model.review().unwrap();
            model.apply(Event::ApprovePlan(reviewed)).unwrap();
        }
        model.apply(Event::Cancel).unwrap();
        assert_eq!(model.final_state(), Some(Final::Cancelled));
        assert_eq!(model.fixture(), None);
        assert_eq!(model.plan(), None);
        assert_eq!(model.execution_status(), None);
        assert_eq!(model.apply(Event::FinishPlanning), Err(Error::WrongScreen));
    }
}

#[test]
fn fixture_geometry_and_profile_names_are_bounded() {
    for (id, generation, capacity) in [(0, 1, 512), (1, 0, 512), (1, 1, 0), (1, 1, 513)] {
        assert_eq!(
            Fixture::new(id, generation, capacity),
            Err(Error::InvalidFixture)
        );
    }
    for (user, computer) in [
        ("", "bnix"),
        ("Owner", "bnix"),
        ("owner", ".."),
        ("owner", "not local"),
        ("owner", "host-"),
        ("abcdefghijklmnopqrstuvwxyzaaaaaaa", "bnix"),
    ] {
        assert_eq!(Profile::new(user, computer), Err(Error::InvalidProfile));
    }
}
