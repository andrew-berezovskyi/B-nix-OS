//! Staged Settings edits and acknowledgement from a caller-owned backend.

use crate::{Error, Preferences, RECORD_BYTES};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ApplyOutcome {
    Unchanged,
    Applied,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EditSession {
    applied: Preferences,
    draft: Preferences,
}

impl EditSession {
    /// Start from preferences already acknowledged by the caller's backend.
    pub const fn new(applied: Preferences) -> Self {
        Self {
            applied,
            draft: applied,
        }
    }

    pub const fn applied(&self) -> Preferences {
        self.applied
    }

    pub const fn draft(&self) -> Preferences {
        self.draft
    }

    pub fn is_modified(&self) -> bool {
        self.draft != self.applied
    }

    pub fn set_draft(&mut self, draft: Preferences) {
        self.draft = draft;
    }

    /// Observe newer acknowledged settings. Keep fields edited in this draft,
    /// and take the observed value for fields the user has left alone.
    pub fn observe_applied(&mut self, observed: Preferences) {
        let applied = self.applied;
        let draft = self.draft;
        self.draft = Preferences {
            theme: keep_edit(applied.theme, draft.theme, observed.theme),
            locale: keep_edit(applied.locale, draft.locale, observed.locale),
            scale: keep_edit(applied.scale, draft.scale, observed.scale),
            reduced_motion: keep_edit(
                applied.reduced_motion,
                draft.reduced_motion,
                observed.reduced_motion,
            ),
            window_controls: keep_edit(
                applied.window_controls,
                draft.window_controls,
                observed.window_controls,
            ),
        };
        self.applied = observed;
    }

    /// Stage a complete validated import. A malformed import preserves both
    /// the applied value and any outstanding edits.
    pub fn import_draft(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.draft = Preferences::decode(bytes)?;
        Ok(())
    }

    pub fn discard_draft(&mut self) {
        self.draft = self.applied;
    }

    /// Submit canonical encoded preferences. Success advances the local
    /// applied value; a backend error keeps the prior applied value and the
    /// retryable draft. The backend owns atomicity for any external changes
    /// and acknowledges success only after its operation completes.
    pub fn apply<E>(
        &mut self,
        submit: impl FnOnce(&[u8; RECORD_BYTES]) -> Result<(), E>,
    ) -> Result<ApplyOutcome, E> {
        if !self.is_modified() {
            return Ok(ApplyOutcome::Unchanged);
        }
        submit(&self.draft.encode())?;
        self.applied = self.draft;
        Ok(ApplyOutcome::Applied)
    }
}

fn keep_edit<T: Eq>(applied: T, draft: T, observed: T) -> T {
    if draft == applied { observed } else { draft }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Locale, Scale, Theme, WindowControls};

    fn edited() -> Preferences {
        Preferences {
            theme: Theme::Light,
            locale: Locale::Ukrainian,
            scale: Scale::new(5, 4).unwrap(),
            reduced_motion: true,
            window_controls: WindowControls::Left,
        }
    }

    #[test]
    fn skips_backend_for_unchanged_values() {
        let mut session = EditSession::new(Preferences::default());
        let result: Result<_, ()> =
            session.apply(|_| panic!("unchanged draft must not be submitted"));
        assert_eq!(result, Ok(ApplyOutcome::Unchanged));
        assert!(!session.is_modified());
    }

    #[test]
    fn imports_transactionally_and_submits_canonical_wire_bytes() {
        let original = Preferences::default();
        let mut session = EditSession::new(original);
        let expected = *b"BNXP\x02\x00\x10\x00\x00\x01\x01\x01\x05\x00\x04\x00";
        let mut wire = expected;
        wire[12] = 10;
        wire[14] = 8;
        session.import_draft(&wire).unwrap();
        assert_eq!(session.applied(), original);
        assert_eq!(session.draft(), edited());
        assert!(session.is_modified());

        wire[10] = 2;
        assert_eq!(session.import_draft(&wire), Err(Error::Reserved));
        assert_eq!(session.applied(), original);
        assert_eq!(session.draft(), edited());

        let result: Result<_, ()> = session.apply(|sent| {
            assert_eq!(sent, &expected);
            Ok(())
        });
        assert_eq!(result, Ok(ApplyOutcome::Applied));
        assert_eq!(session.applied(), edited());
        assert!(!session.is_modified());
    }

    #[test]
    fn keeps_failed_draft_for_retry_and_discards_relative_to_last_success() {
        let original = Preferences::default();
        let mut session = EditSession::new(original);
        session.set_draft(edited());
        let result = session.apply(|bytes| {
            assert_eq!(Preferences::decode(bytes), Ok(edited()));
            Err("backend unavailable")
        });
        assert_eq!(result, Err("backend unavailable"));
        assert_eq!(session.applied(), original);
        assert_eq!(session.draft(), edited());
        assert!(session.is_modified());

        let result: Result<_, ()> = session.apply(|_| Ok(()));
        assert_eq!(result, Ok(ApplyOutcome::Applied));
        session.set_draft(original);
        session.discard_draft();
        assert_eq!(session.draft(), edited());
        assert_eq!(session.applied(), edited());
        assert!(!session.is_modified());
    }
}
