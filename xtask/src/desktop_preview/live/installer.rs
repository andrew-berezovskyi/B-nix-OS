//! Render the disk-free installer state machine with the desktop Toolkit.

use std::{fs, path::Path};

use bnix_installer_model::{
    Components, Event, Final, Fixture, Keyboard, Locale, Mode, Model, Privacy, Profile, Screen,
    Target, Updates,
};
use bnix_ui_theme::{Mode as ColorMode, tokens};

use super::{
    HEIGHT, WIDTH, failure,
    paint::{Renderer, Ui},
};
use crate::desktop_preview::png;

pub(crate) fn capture(output: &Path) -> crate::Result {
    fs::create_dir_all(output)?;
    let fixture = Fixture::new(42, 1, 8 * 1024 * 1024 * 1024).map_err(failure)?;
    let profile = Profile::new("preview", "bnix-fixture").map_err(failure)?;
    let sequence = [
        Event::Continue,
        Event::ChooseLocale(Locale::English),
        Event::ChooseKeyboard(Keyboard::Us),
        Event::ChooseMode(Mode::Install),
        Event::ChooseComponents(Components::BaseAndDesktop),
        Event::ChooseTarget(Target::Disposable(fixture)),
        Event::Continue,
        Event::ChooseProfile(profile),
        Event::ChoosePrivacy(Privacy::LocalOnly),
        Event::ChooseUpdates(Updates::Offline),
    ];
    let mut renderer = Renderer::new()?;
    for (theme, mode) in [("light", ColorMode::Light), ("dark", ColorMode::Dark)] {
        let mut model = Model::new();
        let mut write = |model: &Model<'_>, name: &str, message| {
            let pixels = renderer.installer_panel(mode, |ui| panel(ui, model, message))?;
            png::write(
                &output.join(format!("{theme}-{name}.png")),
                WIDTH,
                HEIGHT,
                pixels,
            )
        };
        write(&model, "welcome", None)?;
        for event in sequence {
            model.apply(event).map_err(failure)?;
            write(&model, page(model.screen()).0, None)?;
        }
        let reviewed = model.review().map_err(failure)?;
        for event in [Event::ApprovePlan(reviewed), Event::FinishPlanning] {
            model.apply(event).map_err(failure)?;
            write(&model, page(model.screen()).0, None)?;
        }
        let mut model = Model::new();
        for event in sequence.iter().take(5).copied() {
            model.apply(event).map_err(failure)?;
        }
        let rejected = model
            .apply(Event::ChooseTarget(Target::ReadOnly))
            .expect_err("read-only targets cannot produce plans");
        if model.plan().is_some() {
            return Err("installer preview rejected a target but retained a plan".into());
        }
        write(&model, "target-error", Some(rejected))?;
        model.apply(Event::Cancel).map_err(failure)?;
        write(&model, "cancelled", None)?;
        let mut model = Model::new();
        for event in sequence.iter().take(3).copied() {
            model.apply(event).map_err(failure)?;
        }
        model
            .apply(Event::ChooseMode(Mode::Live))
            .map_err(failure)?;
        write(&model, "live", None)?;
    }
    println!("Rendered 32 fixture-only B-nix Setup captures.");
    Ok(())
}

fn page(
    screen: Screen,
) -> (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
) {
    match screen {
        Screen::Welcome => (
            "welcome",
            "Welcome to B-nix OS Setup",
            "Preview the setup choices and save a reviewable plan.",
            &["Continue"],
        ),
        Screen::Locale => (
            "language",
            "Choose a language",
            "These choices are carried into the planned local profile.",
            &["English", "Ukrainian"],
        ),
        Screen::Layout => (
            "keyboard",
            "Choose a keyboard layout",
            "Pick the layout you want the new system to use.",
            &["US keyboard", "Ukrainian keyboard"],
        ),
        Screen::Mode => (
            "mode",
            "Choose a setup mode",
            "Live Mode opens a session without producing an installation plan.",
            &[
                "Live Mode",
                "Standard planning",
                "Advanced mode unavailable",
            ],
        ),
        Screen::Components => (
            "components",
            "Choose system components",
            "Select a component set for this fixture plan.",
            &["Base system", "Base system and Desktop"],
        ),
        Screen::Target => (
            "target",
            "Choose a planning target",
            "Only one explicitly selected disposable fixture is available here.",
            &["Disposable fixture · ID 42 · 8 GiB"],
        ),
        Screen::Review => (
            "review",
            "Review the target",
            "Check the fixture identity and revision before configuring the profile.",
            &["Continue to profile"],
        ),
        Screen::Profile => (
            "profile",
            "Configure a local profile",
            "The replay supplies preview as the username and bnix-fixture as the host name.",
            &["Accept fixture profile"],
        ),
        Screen::Privacy => (
            "privacy",
            "Privacy settings",
            "The current model supports a local-only policy.",
            &["Keep data local"],
        ),
        Screen::Updates => (
            "updates",
            "Update policy",
            "The plan keeps updates offline until a package service is available.",
            &["Keep updates offline"],
        ),
        Screen::Confirm => (
            "confirm",
            "Confirm fixture planning",
            "Review the full plan before confirming.",
            &["Approve this plan"],
        ),
        Screen::Execution => (
            "awaiting-executor",
            "Waiting for an installation service",
            "Setup recorded a plan. The native executor is unavailable in this preview.",
            &["Finish planning"],
        ),
        Screen::Final => ("plan-ready", "Setup planning", "", &[]),
    }
}

fn panel(
    ui: &mut Ui<'_, '_>,
    model: &Model<'_>,
    error: Option<bnix_installer_model::Error>,
) -> crate::Result {
    let colors = ui.theme();
    let screen = model.screen();
    let (_, title, summary, choices) = page(screen);
    let (title, summary) = match model.final_state() {
        Some(Final::PlanReady) => (
            "Plan ready for review",
            "The fixture plan is ready. No installation was performed.",
        ),
        Some(Final::Cancelled) => ("Setup cancelled", "The preview discarded the fixture plan."),
        Some(Final::Live(_)) => (
            "Live Mode selected",
            "Live Mode leaves the installation plan empty.",
        ),
        None => (title, summary),
    };
    ui.text(
        "HOST PREVIEW / DISK-FREE FIXTURE",
        0,
        0,
        665,
        tokens::CAPTION,
        colors.secondary_text,
    )?;
    ui.text(title, 0, 37, 665, tokens::HEADING, colors.text)?;
    ui.text(summary, 0, 82, 665, tokens::BODY, colors.secondary_text)?;
    if let Some(target) = model.fixture() {
        ui.text(
            &format!(
                "Fixture {:02} · revision {} · {} GiB",
                target.id(),
                target.revision(),
                target.capacity_bytes() >> 30
            ),
            0,
            121,
            665,
            tokens::BODY,
            colors.text,
        )?;
    }
    let review = model.review().ok();
    if let Some(plan) = review.or(model.plan()) {
        ui.text(
            &format!(
                "Local profile {} on {}",
                plan.profile.user(),
                plan.profile.computer()
            ),
            0,
            147,
            665,
            tokens::BODY,
            colors.text,
        )?;
    } else if screen == Screen::Review {
        let selection = match model.components() {
            Some(Components::BaseAndDesktop) => "Proposed components · Base system and Desktop",
            Some(Components::Base) => "Proposed components · Base system",
            None => "Component choice pending",
        };
        ui.text(selection, 0, 147, 665, tokens::BODY, colors.text)?;
    }
    if let Some(plan) = review {
        let locale = match plan.locale {
            Locale::English => "English",
            Locale::Ukrainian => "Ukrainian",
        };
        let keyboard = match plan.keyboard {
            Keyboard::Us => "US keyboard",
            Keyboard::Ukrainian => "Ukrainian keyboard",
        };
        let components = match plan.components {
            Components::Base => "Base system",
            Components::BaseAndDesktop => "Base system and Desktop",
        };
        ui.text(
            &format!("{locale} · {keyboard} · {components}"),
            0,
            172,
            665,
            tokens::BODY,
            colors.text,
        )?;
        let policy = match (plan.privacy, plan.updates) {
            (Privacy::LocalOnly, Updates::Offline) => "Local data only · Offline updates",
        };
        ui.text(policy, 0, 197, 665, tokens::BODY, colors.text)?;
    }
    if error == Some(bnix_installer_model::Error::ReadOnlyTarget) {
        ui.text(
            "Read-only target refused. Choose the disposable fixture or cancel.",
            0,
            145,
            665,
            tokens::BODY,
            colors.destructive,
        )?;
    }
    for (index, choice) in choices.iter().enumerate() {
        if screen == Screen::Mode && index == 2 {
            ui.text(
                choice,
                0,
                195 + index as u32 * 49,
                665,
                tokens::BODY,
                colors.secondary_text,
            )?;
        } else {
            ui.button(
                choice,
                0,
                if review.is_some() { 230 } else { 187 } + index as u32 * 49,
                450,
                index as u8,
                index == 0,
            )?;
        }
    }
    ui.text(
        "Local fixture data · Native storage and installation services pending",
        0,
        374,
        665,
        tokens::CAPTION,
        colors.secondary_text,
    )
}
