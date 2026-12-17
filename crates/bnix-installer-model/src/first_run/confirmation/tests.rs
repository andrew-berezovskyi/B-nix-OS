use super::*;
use crate::first_run::{Pending, Preferences};
use core::num::NonZeroU128;

const INSTALLATION: InstallationId = InstallationId::new(NonZeroU128::MIN);
const FOREIGN: InstallationId = InstallationId::new(NonZeroU128::new(2).unwrap());
const SELECTED: Preferences = Preferences {
    locale: Some(Locale::Ukrainian),
    keyboard: Some(Keyboard::Us),
};
const PAIR: SelectedPreferences = SelectedPreferences {
    locale: Locale::Ukrainian,
    keyboard: Keyboard::Us,
};

fn save(installation: InstallationId, previous: Option<Draft>, preferences: Preferences) -> Draft {
    Pending::prepare(installation, previous, preferences)
        .unwrap()
        .persist(|_, _| Ok(()))
        .unwrap()
}

struct MemoryProvider {
    current: [u8; RECORD_BYTES],
    applied: Option<([u8; RECORD_BYTES], SelectedPreferences)>,
    writes: u8,
}

impl MemoryProvider {
    fn record(&mut self, review: &Review) -> Result<(), ConfirmError> {
        let expected = review.expected_draft();
        if self.current != expected {
            return Err(ConfirmError::Stale);
        }
        let candidate = (expected, review.selected());
        if self.applied != Some(candidate) {
            self.applied = Some(candidate);
            self.writes += 1;
        }
        Ok(())
    }
}

#[test]
fn recovered_partial_choices_cannot_be_confirmed() {
    for (preferences, error) in [
        (
            Preferences {
                locale: None,
                ..SELECTED
            },
            ReviewError::MissingLanguage,
        ),
        (
            Preferences {
                keyboard: None,
                ..SELECTED
            },
            ReviewError::MissingKeyboard,
        ),
    ] {
        let bytes = save(INSTALLATION, None, preferences).encode();
        let recovered = Draft::decode(&bytes, INSTALLATION).unwrap();
        assert!(matches!(Review::prepare(recovered), Err(found) if found == error));
    }
}

#[test]
fn applies_only_after_explicit_confirmation_and_rechecks_identical_retry() {
    let bytes = save(INSTALLATION, None, SELECTED).encode();
    let restored = Draft::decode(&bytes, INSTALLATION).unwrap();
    let review = Review::prepare(restored).unwrap();
    let mut provider = MemoryProvider {
        current: bytes,
        applied: None,
        writes: 0,
    };
    assert_eq!(review.selected(), PAIR);
    assert_eq!(provider.writes, 0);
    let receipt = review.confirm(|request| provider.record(request)).unwrap();
    assert_eq!(receipt.selected(), PAIR);
    assert_eq!(receipt.installation(), INSTALLATION);
    assert_eq!(receipt.revision(), NonZeroU64::MIN);

    Review::prepare(restored)
        .unwrap()
        .confirm(|request| provider.record(request))
        .unwrap();
    assert_eq!(provider.writes, 1);
    assert_eq!(provider.applied, Some((bytes, PAIR)));
}

#[test]
fn a_revision_match_alone_cannot_confirm_changed_or_foreign_choices() {
    let restored = save(INSTALLATION, None, SELECTED);
    let same_revision_different_values = save(
        INSTALLATION,
        None,
        Preferences {
            locale: Some(Locale::English),
            ..SELECTED
        },
    );
    for newer in [
        same_revision_different_values,
        save(FOREIGN, None, SELECTED),
        save(INSTALLATION, Some(restored), SELECTED),
    ] {
        let mut provider = MemoryProvider {
            current: newer.encode(),
            applied: None,
            writes: 0,
        };
        let outcome = Review::prepare(restored)
            .unwrap()
            .confirm(|request| provider.record(request));
        assert!(matches!(outcome, Err(ConfirmError::Stale)));
        assert_eq!(provider.applied, None);
        assert_eq!(provider.writes, 0);
    }
}

#[test]
fn positive_acknowledgement_is_required_after_uncertain_publication() {
    let restored = save(INSTALLATION, None, SELECTED);
    let mut provider = MemoryProvider {
        current: restored.encode(),
        applied: None,
        writes: 0,
    };
    let unavailable = Review::prepare(restored)
        .unwrap()
        .confirm(|_| Err(ConfirmError::Unavailable));
    assert!(matches!(unavailable, Err(ConfirmError::Unavailable)));
    assert_eq!(provider.writes, 0);
    let uncertain = Review::prepare(restored).unwrap().confirm(|request| {
        provider.record(request)?;
        Err(ConfirmError::Uncertain)
    });
    assert!(matches!(uncertain, Err(ConfirmError::Uncertain)));
    let reloaded = Draft::decode(&provider.current, INSTALLATION).unwrap();
    let retry = Review::prepare(reloaded)
        .unwrap()
        .confirm(|request| provider.record(request))
        .unwrap();
    assert_eq!(retry.selected(), PAIR);
    assert_eq!(provider.writes, 1);
}
