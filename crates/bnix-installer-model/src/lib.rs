//! Portable planning state for a disk-free installer preview.

#![no_std]
#![forbid(unsafe_code)]

pub mod boot_media;
pub mod capacity;
pub mod execution;
pub mod first_run;
pub mod inventory;
pub mod layout;
pub mod live;

const FIXTURE_SECTOR_BYTES: u64 = 512;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Screen {
    Welcome,
    Locale,
    Layout,
    Mode,
    Components,
    Target,
    Review,
    Profile,
    Privacy,
    Updates,
    Confirm,
    Execution,
    Final,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Locale {
    English,
    Ukrainian,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Keyboard {
    Us,
    Ukrainian,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Live,
    Install,
    Manual,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Components {
    Base,
    BaseAndDesktop,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Privacy {
    LocalOnly,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Updates {
    Offline,
}

/// Caller-provided identity for a disposable test fixture. These fields are
/// planning metadata. A future storage service verifies actual ownership.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Fixture {
    id: u64,
    revision: u64,
    capacity_bytes: u64,
}

impl Fixture {
    pub fn new(id: u64, revision: u64, capacity_bytes: u64) -> Result<Self, Error> {
        if id == 0
            || revision == 0
            || capacity_bytes == 0
            || capacity_bytes % FIXTURE_SECTOR_BYTES != 0
        {
            return Err(Error::InvalidFixture);
        }
        Ok(Self {
            id,
            revision,
            capacity_bytes,
        })
    }

    pub const fn id(self) -> u64 {
        self.id
    }
    pub const fn revision(self) -> u64 {
        self.revision
    }
    pub const fn capacity_bytes(self) -> u64 {
        self.capacity_bytes
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Target {
    Disposable(Fixture),
    ReadOnly,
    Unsupported,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Profile<'a> {
    user: &'a str,
    computer: &'a str,
}

impl<'a> Profile<'a> {
    pub fn new(user: &'a str, computer: &'a str) -> Result<Self, Error> {
        if !name(user, 32) || !name(computer, 63) {
            return Err(Error::InvalidProfile);
        }
        Ok(Self { user, computer })
    }

    pub const fn user(self) -> &'a str {
        self.user
    }
    pub const fn computer(self) -> &'a str {
        self.computer
    }
}

fn name(value: &str, max: usize) -> bool {
    value.len() <= max
        && value.starts_with(|ch: char| ch.is_ascii_lowercase())
        && !value.ends_with('-')
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// A description for review. It grants no authority to open or modify storage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Plan<'a> {
    pub fixture: Fixture,
    pub locale: Locale,
    pub keyboard: Keyboard,
    pub components: Components,
    pub profile: Profile<'a>,
    pub privacy: Privacy,
    pub updates: Updates,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExecutionStatus {
    AwaitingExecutor,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LivePreferences {
    pub locale: Locale,
    pub keyboard: Keyboard,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Final {
    /// Preferences for a session request. The session service owns startup.
    Live(LivePreferences),
    Cancelled,
    PlanReady,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    WrongScreen,
    InvalidFixture,
    InvalidProfile,
    ManualUnsupported,
    ReadOnlyTarget,
    UnsupportedTarget,
    ConfirmationMismatch,
    IncompletePlan,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event<'a> {
    Continue,
    Back,
    Cancel,
    ChooseLocale(Locale),
    ChooseKeyboard(Keyboard),
    ChooseMode(Mode),
    ChooseComponents(Components),
    ChooseTarget(Target),
    ChooseProfile(Profile<'a>),
    ChoosePrivacy(Privacy),
    ChooseUpdates(Updates),
    ApprovePlan(Plan<'a>),
    FinishPlanning,
}

pub struct Model<'a> {
    screen: Screen,
    fixture: Option<Fixture>,
    locale: Option<Locale>,
    keyboard: Option<Keyboard>,
    components: Option<Components>,
    profile: Option<Profile<'a>>,
    privacy: Option<Privacy>,
    updates: Option<Updates>,
    plan: Option<Plan<'a>>,
    final_state: Option<Final>,
}

impl Default for Model<'_> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a> Model<'a> {
    pub const fn new() -> Self {
        Self {
            screen: Screen::Welcome,
            fixture: None,
            locale: None,
            keyboard: None,
            components: None,
            profile: None,
            privacy: None,
            updates: None,
            plan: None,
            final_state: None,
        }
    }

    pub const fn screen(&self) -> Screen {
        self.screen
    }
    pub const fn fixture(&self) -> Option<Fixture> {
        self.fixture
    }
    pub const fn components(&self) -> Option<Components> {
        self.components
    }
    pub const fn plan(&self) -> Option<Plan<'a>> {
        self.plan
    }

    /// Snapshot the choices shown on the confirmation screen. The caller
    /// returns this exact snapshot only after the user confirms the review.
    pub fn review(&self) -> Result<Plan<'a>, Error> {
        if self.screen != Screen::Confirm {
            return Err(Error::WrongScreen);
        }
        self.draft(self.fixture.ok_or(Error::IncompletePlan)?)
    }
    pub const fn final_state(&self) -> Option<Final> {
        self.final_state
    }

    pub fn execution_status(&self) -> Option<ExecutionStatus> {
        (self.screen == Screen::Execution).then_some(ExecutionStatus::AwaitingExecutor)
    }

    pub fn apply(&mut self, event: Event<'a>) -> Result<(), Error> {
        use Event::*;
        self.screen = match (self.screen, event) {
            (Screen::Final, _) => return Err(Error::WrongScreen),
            (_, Cancel) => {
                *self = Self::new();
                self.final_state = Some(Final::Cancelled);
                Screen::Final
            }
            (Screen::Welcome, Continue) => Screen::Locale,
            (Screen::Locale, ChooseLocale(locale)) => {
                self.locale = Some(locale);
                Screen::Layout
            }
            (Screen::Layout, ChooseKeyboard(layout)) => {
                self.keyboard = Some(layout);
                Screen::Mode
            }
            (Screen::Mode, ChooseMode(Mode::Live)) => {
                let preferences = LivePreferences {
                    locale: self.locale.ok_or(Error::IncompletePlan)?,
                    keyboard: self.keyboard.ok_or(Error::IncompletePlan)?,
                };
                *self = Self::new();
                self.final_state = Some(Final::Live(preferences));
                Screen::Final
            }
            (Screen::Mode, ChooseMode(Mode::Manual)) => return Err(Error::ManualUnsupported),
            (Screen::Mode, ChooseMode(Mode::Install)) => Screen::Components,
            (Screen::Components, ChooseComponents(components)) => {
                self.components = Some(components);
                Screen::Target
            }
            (Screen::Target, ChooseTarget(Target::ReadOnly)) => return Err(Error::ReadOnlyTarget),
            (Screen::Target, ChooseTarget(Target::Unsupported)) => {
                return Err(Error::UnsupportedTarget);
            }
            (Screen::Target, ChooseTarget(Target::Disposable(fixture))) => {
                self.fixture = Some(fixture);
                Screen::Review
            }
            (Screen::Review, Continue) => Screen::Profile,
            (Screen::Profile, ChooseProfile(profile)) => {
                self.profile = Some(profile);
                Screen::Privacy
            }
            (Screen::Privacy, ChoosePrivacy(privacy)) => {
                self.privacy = Some(privacy);
                Screen::Updates
            }
            (Screen::Updates, ChooseUpdates(updates)) => {
                self.updates = Some(updates);
                Screen::Confirm
            }
            (Screen::Confirm, ApprovePlan(reviewed)) => {
                let current = self.review()?;
                if current != reviewed {
                    return Err(Error::ConfirmationMismatch);
                }
                self.plan = Some(current);
                Screen::Execution
            }
            (Screen::Execution, FinishPlanning) => {
                self.final_state = Some(Final::PlanReady);
                Screen::Final
            }
            (Screen::Locale, Back) => Screen::Welcome,
            (Screen::Layout, Back) => Screen::Locale,
            (Screen::Mode, Back) => Screen::Layout,
            (Screen::Components, Back) => Screen::Mode,
            (Screen::Target, Back) => Screen::Components,
            (Screen::Review, Back) => {
                self.fixture = None;
                Screen::Target
            }
            (Screen::Profile, Back) => Screen::Review,
            (Screen::Privacy, Back) => Screen::Profile,
            (Screen::Updates, Back) => Screen::Privacy,
            (Screen::Confirm, Back) => Screen::Updates,
            _ => return Err(Error::WrongScreen),
        };
        Ok(())
    }

    fn draft(&self, fixture: Fixture) -> Result<Plan<'a>, Error> {
        Ok(Plan {
            fixture,
            locale: self.locale.ok_or(Error::IncompletePlan)?,
            keyboard: self.keyboard.ok_or(Error::IncompletePlan)?,
            components: self.components.ok_or(Error::IncompletePlan)?,
            profile: self.profile.ok_or(Error::IncompletePlan)?,
            privacy: self.privacy.ok_or(Error::IncompletePlan)?,
            updates: self.updates.ok_or(Error::IncompletePlan)?,
        })
    }
}

#[cfg(test)]
mod tests;
