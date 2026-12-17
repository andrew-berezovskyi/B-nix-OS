//! Explicit review and confirmation of recovered first-run preferences.
//!
//! A native service needs a trusted installation identity and current durable
//! draft. It also needs crash-safe persistence for the reviewed preference
//! pair and its confirmation identity. The receipt covers those preferences.
//! Account provisioning and onboarding completion use separate evidence.

use core::num::NonZeroU64;

use crate::{Keyboard, Locale};

use super::{Draft, InstallationId, RECORD_BYTES};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SelectedPreferences {
    pub locale: Locale,
    pub keyboard: Keyboard,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReviewError {
    MissingLanguage,
    MissingKeyboard,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConfirmError {
    /// The current draft differs from the complete reviewed record.
    Stale,
    /// The service confirms that it made no change.
    Unavailable,
    /// The change may have been saved. Reload trusted state before retrying.
    Uncertain,
}

/// Binds the explicit review to the installation, revision and selected values.
pub struct Review {
    draft: Draft,
    selected: SelectedPreferences,
}

impl Review {
    pub fn prepare(draft: Draft) -> Result<Self, ReviewError> {
        let preferences = draft.preferences();
        let selected = SelectedPreferences {
            locale: preferences.locale.ok_or(ReviewError::MissingLanguage)?,
            keyboard: preferences.keyboard.ok_or(ReviewError::MissingKeyboard)?,
        };
        Ok(Self { draft, selected })
    }

    pub const fn selected(&self) -> SelectedPreferences {
        self.selected
    }

    pub fn expected_draft(&self) -> [u8; RECORD_BYTES] {
        self.draft.encode()
    }

    /// Call after explicit user confirmation. The provider must atomically
    /// match all expected draft bytes and durably record the selected pair and
    /// its exact review identity under the same serialization. An identical
    /// repeat may acknowledge the existing durable result after rechecking
    /// the current draft. Return an error if that cannot be confirmed.
    pub fn confirm(
        self,
        compare_and_record: impl FnOnce(&Self) -> Result<(), ConfirmError>,
    ) -> Result<Receipt, ConfirmError> {
        compare_and_record(&self)?;
        Ok(Receipt { review: self })
    }
}

/// Evidence that a service durably accepted the language and keyboard pair.
pub struct Receipt {
    review: Review,
}

impl Receipt {
    pub const fn installation(&self) -> InstallationId {
        self.review.draft.installation
    }

    pub const fn revision(&self) -> NonZeroU64 {
        self.review.draft.revision()
    }

    pub const fn selected(&self) -> SelectedPreferences {
        self.review.selected()
    }
}

#[cfg(test)]
mod tests;
