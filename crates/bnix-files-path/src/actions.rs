//! Staging and confirmation for caller-owned Files rename and unlink operations.

use core::num::NonZeroU64;

use crate::MAX_COMPONENT_BYTES;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NameError {
    Length,
    InvalidUtf8,
    SpecialComponent,
    SeparatorOrNul,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EntryName {
    bytes: [u8; MAX_COMPONENT_BYTES],
    length: usize,
}

impl EntryName {
    pub fn parse(input: &[u8]) -> Result<Self, NameError> {
        if input.is_empty() || input.len() > MAX_COMPONENT_BYTES {
            return Err(NameError::Length);
        }
        if matches!(input, b"." | b"..") {
            return Err(NameError::SpecialComponent);
        }
        if input.contains(&0) || input.contains(&b'/') {
            return Err(NameError::SeparatorOrNul);
        }
        core::str::from_utf8(input).map_err(|_| NameError::InvalidUtf8)?;
        let mut bytes = [0; MAX_COMPONENT_BYTES];
        bytes[..input.len()].copy_from_slice(input);
        Ok(Self {
            bytes,
            length: input.len(),
        })
    }

    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.length]).expect("validated entry name")
    }
}

/// Opaque identity provided by the authorized Files backend. A reused entry
/// identifier must have a different generation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Identity {
    pub directory: NonZeroU64,
    pub entry: NonZeroU64,
    pub generation: NonZeroU64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Entry {
    pub identity: Identity,
    pub name: EntryName,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
    /// The backend verifies this identity and current name before mutation.
    pub expected: Entry,
    /// Some supplies a new name for rename; None requests unlink.
    pub rename_to: Option<EntryName>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StageError {
    AwaitingReconciliation,
    NoSelection,
    InvalidName(NameError),
    SameName,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Confirmation {
    NothingPending,
    Applied,
}

/// Result reported by the authorized writer for one exact request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WriteOutcome<E> {
    Applied,
    NotApplied(E),
    Unknown(E),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Dispatch<E> {
    NothingPending,
    AwaitingReconciliation,
    Applied,
    NotApplied(E),
    OutcomeUnknown(E),
}

/// Evidence from an authorized, non-mutating reconciliation for this request.
/// A changed name or the absence of an entry alone does not prove the cause.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Resolution {
    Applied,
    NotApplied,
    StillUnknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reconciliation {
    NothingUnresolved,
    Applied,
    NotApplied,
    RetryPending,
    StillUnknown,
}

struct Unresolved {
    request: Request,
    allow_retry: bool,
}

#[derive(Default)]
pub struct Actions {
    selected: Option<Entry>,
    pending: Option<Request>,
    unresolved: Option<Unresolved>,
}

impl Actions {
    pub const fn selected(&self) -> Option<&Entry> {
        self.selected.as_ref()
    }

    pub const fn pending(&self) -> Option<&Request> {
        self.pending.as_ref()
    }

    /// In-flight or ambiguous work cannot be dispatched again.
    pub const fn unresolved(&self) -> Option<&Request> {
        match &self.unresolved {
            Some(unresolved) => Some(&unresolved.request),
            None => None,
        }
    }

    /// A changed selection invalidates confirmation and retry permission.
    /// Reconciliation remains required for a previously dispatched request.
    pub fn observe_selection(&mut self, entry: Option<Entry>) {
        if self.selected != entry {
            self.cancel();
            self.selected = entry;
        }
    }

    pub fn stage_rename(&mut self, bytes: &[u8]) -> Result<(), StageError> {
        let expected = self.stage_target()?;
        let name = EntryName::parse(bytes).map_err(StageError::InvalidName)?;
        if name == expected.name {
            return Err(StageError::SameName);
        }
        self.pending = Some(Request {
            expected,
            rename_to: Some(name),
        });
        Ok(())
    }

    pub fn stage_unlink(&mut self) -> Result<(), StageError> {
        let expected = self.stage_target()?;
        self.pending = Some(Request {
            expected,
            rename_to: None,
        });
        Ok(())
    }

    fn stage_target(&self) -> Result<Entry, StageError> {
        if self.unresolved.is_some() {
            return Err(StageError::AwaitingReconciliation);
        }
        self.selected.ok_or(StageError::NoSelection)
    }

    /// Withdraw confirmation or retry permission for unresolved work.
    pub fn cancel(&mut self) {
        self.pending = None;
        if let Some(unresolved) = &mut self.unresolved {
            unresolved.allow_retry = false;
        }
    }

    /// Convenience path for writers whose errors prove the request was never
    /// applied. A writer with uncertain outcomes must use confirm_with_outcome.
    /// With an unresolved request, this method returns NothingPending and
    /// leaves the writer untouched. Use unresolved to check reconciliation.
    pub fn confirm<E>(
        &mut self,
        write: impl FnOnce(&Request) -> Result<(), E>,
    ) -> Result<Confirmation, E> {
        match self.confirm_with_outcome(|request| match write(request) {
            Ok(()) => WriteOutcome::Applied,
            Err(error) => WriteOutcome::NotApplied(error),
        }) {
            Dispatch::Applied => Ok(Confirmation::Applied),
            Dispatch::NothingPending | Dispatch::AwaitingReconciliation => {
                Ok(Confirmation::NothingPending)
            }
            Dispatch::NotApplied(error) | Dispatch::OutcomeUnknown(error) => Err(error),
        }
    }

    /// Submit the explicitly confirmed request at most once until the writer's
    /// outcome is known. The writer rechecks the live identity, generation,
    /// and name as part of the operation and owns authority and conflict policy.
    pub fn confirm_with_outcome<E>(
        &mut self,
        write: impl FnOnce(&Request) -> WriteOutcome<E>,
    ) -> Dispatch<E> {
        if self.unresolved.is_some() {
            return Dispatch::AwaitingReconciliation;
        }
        let Some(request) = self.pending.take() else {
            return Dispatch::NothingPending;
        };
        self.unresolved = Some(Unresolved {
            request,
            allow_retry: true,
        });
        match write(&request) {
            WriteOutcome::Applied => {
                self.finish_resolution(Resolution::Applied);
                Dispatch::Applied
            }
            WriteOutcome::NotApplied(error) => {
                self.finish_resolution(Resolution::NotApplied);
                Dispatch::NotApplied(error)
            }
            WriteOutcome::Unknown(error) => Dispatch::OutcomeUnknown(error),
        }
    }

    /// Query trustworthy evidence about the exact unresolved request without
    /// dispatching a mutation. Report StillUnknown when the evidence cannot
    /// distinguish this request from another writer's actions.
    pub fn reconcile(&mut self, observe: impl FnOnce(&Request) -> Resolution) -> Reconciliation {
        let Some(request) = self.unresolved() else {
            return Reconciliation::NothingUnresolved;
        };
        let resolution = observe(request);
        self.finish_resolution(resolution)
    }

    fn finish_resolution(&mut self, resolution: Resolution) -> Reconciliation {
        let applied = match resolution {
            Resolution::Applied => true,
            Resolution::NotApplied => false,
            Resolution::StillUnknown => return Reconciliation::StillUnknown,
        };
        let unresolved = self.unresolved.take().expect("dispatched request");
        let request = unresolved.request;
        let same_selection = self.selected == Some(request.expected);
        if applied {
            if same_selection {
                self.selected = request.rename_to.map(|name| Entry {
                    name,
                    ..request.expected
                });
            }
            Reconciliation::Applied
        } else if unresolved.allow_retry && same_selection {
            self.pending = Some(request);
            Reconciliation::RetryPending
        } else {
            Reconciliation::NotApplied
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, generation: u64) -> Entry {
        Entry {
            identity: Identity {
                directory: NonZeroU64::new(4).unwrap(),
                entry: NonZeroU64::new(12).unwrap(),
                generation: NonZeroU64::new(generation).unwrap(),
            },
            name: EntryName::parse(name.as_bytes()).unwrap(),
        }
    }

    #[test]
    fn sends_real_rename_request_and_updates_only_after_success() {
        let mut actions = Actions::default();
        let selected = entry("old.txt", 1);
        actions.observe_selection(Some(selected));
        actions.stage_rename("new-\u{0416}.txt".as_bytes()).unwrap();
        assert_eq!(actions.selected(), Some(&selected));
        let result: Result<_, ()> = actions.confirm(|request| {
            assert_eq!(request.expected, selected);
            assert_eq!(request.rename_to.unwrap().as_str(), "new-\u{0416}.txt");
            Ok(())
        });
        assert_eq!(result, Ok(Confirmation::Applied));
        assert_eq!(actions.selected(), Some(&entry("new-\u{0416}.txt", 1)));
        assert!(actions.pending().is_none());
    }

    #[test]
    fn retains_refused_unlink_and_retries_same_identity() {
        let mut actions = Actions::default();
        let selected = entry("draft", 2);
        actions.observe_selection(Some(selected));
        actions.stage_unlink().unwrap();
        let original = *actions.pending().unwrap();
        assert_eq!(
            actions.confirm(|_| Err("permission denied")),
            Err("permission denied")
        );
        assert_eq!(actions.pending(), Some(&original));
        assert_eq!(actions.selected(), Some(&selected));
        actions.observe_selection(Some(selected));
        let result: Result<_, ()> = actions.confirm(|request| {
            assert_eq!(request, &original);
            assert!(request.rename_to.is_none());
            Ok(())
        });
        assert_eq!(result, Ok(Confirmation::Applied));
        assert!(actions.selected().is_none());
        assert!(actions.pending().is_none());
    }

    #[test]
    fn changed_selection_or_cancel_invalidates_staged_mutation() {
        let mut actions = Actions::default();
        actions.observe_selection(Some(entry("one", 1)));
        actions.stage_unlink().unwrap();
        actions.observe_selection(Some(entry("one", 2)));
        let result: Result<_, ()> = actions.confirm(|_| panic!("stale destructive action"));
        assert_eq!(result, Ok(Confirmation::NothingPending));
        actions.stage_rename(b"two").unwrap();
        actions.observe_selection(Some(entry("external", 2)));
        assert!(actions.pending().is_none());
        actions.stage_unlink().unwrap();
        actions.cancel();
        assert!(actions.pending().is_none());
        assert_eq!(actions.selected(), Some(&entry("external", 2)));
    }

    #[test]
    fn uncertain_rename_cannot_dispatch_again_and_applied_reconciliation_is_terminal() {
        let mut actions = Actions::default();
        let selected = entry("old", 1);
        actions.observe_selection(Some(selected));
        actions.stage_rename(b"new").unwrap();
        let original = *actions.pending().unwrap();
        assert_eq!(
            actions.confirm_with_outcome(|request| {
                assert_eq!(*request, original);
                WriteOutcome::Unknown("reply lost")
            }),
            Dispatch::OutcomeUnknown("reply lost")
        );
        actions.observe_selection(Some(selected));
        assert_eq!(actions.selected(), Some(&selected));
        assert_eq!(actions.unresolved(), Some(&original));
        assert!(actions.pending().is_none());
        assert_eq!(
            actions.stage_unlink(),
            Err(StageError::AwaitingReconciliation)
        );
        assert_eq!(
            actions.confirm_with_outcome::<()>(|_| panic!("duplicate dispatch")),
            Dispatch::AwaitingReconciliation
        );
        assert_eq!(
            actions.confirm::<()>(|_| panic!("legacy duplicate dispatch")),
            Ok(Confirmation::NothingPending)
        );
        assert_eq!(
            actions.reconcile(|_| Resolution::StillUnknown),
            Reconciliation::StillUnknown
        );
        assert_eq!(actions.unresolved(), Some(&original));
        assert_eq!(
            actions.reconcile(|request| {
                assert_eq!(*request, original);
                Resolution::Applied
            }),
            Reconciliation::Applied
        );
        assert_eq!(actions.selected(), Some(&entry("new", 1)));
        assert!(actions.unresolved().is_none());
        assert_eq!(
            actions.reconcile(|_| panic!("operation already terminal")),
            Reconciliation::NothingUnresolved
        );
        assert_eq!(
            actions.confirm_with_outcome::<()>(|_| panic!("operation already terminal")),
            Dispatch::NothingPending
        );
    }

    #[test]
    fn known_nonapplication_needs_an_explicit_retry_with_the_same_selection() {
        let mut actions = Actions::default();
        let selected = entry("draft", 2);
        actions.observe_selection(Some(selected));
        actions.stage_unlink().unwrap();
        let original = *actions.pending().unwrap();
        assert_eq!(
            actions.confirm_with_outcome(|_| WriteOutcome::NotApplied("permission denied")),
            Dispatch::NotApplied("permission denied")
        );
        assert_eq!(actions.pending(), Some(&original));
        actions.confirm_with_outcome(|_| WriteOutcome::Unknown("reply lost"));
        assert_eq!(
            actions.reconcile(|_| Resolution::NotApplied),
            Reconciliation::RetryPending
        );
        assert_eq!(actions.pending(), Some(&original));
        assert_eq!(actions.selected(), Some(&selected));
        assert_eq!(
            actions.confirm_with_outcome(|request| {
                assert_eq!(*request, original);
                WriteOutcome::<()>::Applied
            }),
            Dispatch::Applied
        );
        assert!(actions.selected().is_none());
    }

    #[test]
    fn cancellation_and_stale_generation_do_not_resurrect_a_retry() {
        for replace_selection in [false, true] {
            for resolution in [Resolution::Applied, Resolution::NotApplied] {
                let mut actions = Actions::default();
                let original = entry("draft", 2);
                let replacement = entry("draft", 3);
                actions.observe_selection(Some(original));
                actions.stage_unlink().unwrap();
                actions.confirm_with_outcome(|_| WriteOutcome::Unknown(()));
                if replace_selection {
                    actions.observe_selection(Some(replacement));
                } else {
                    actions.cancel();
                }
                assert_eq!(
                    actions.reconcile(|request| {
                        assert_eq!(request.expected, original);
                        resolution
                    }),
                    if resolution == Resolution::Applied {
                        Reconciliation::Applied
                    } else {
                        Reconciliation::NotApplied
                    }
                );
                assert!(actions.pending().is_none());
                assert!(actions.unresolved().is_none());
                assert_eq!(
                    actions.selected().copied(),
                    if replace_selection {
                        Some(replacement)
                    } else if resolution == Resolution::Applied {
                        None
                    } else {
                        Some(original)
                    }
                );
            }
        }
    }

    #[test]
    fn unwinding_writer_leaves_request_guarded_for_reconciliation() {
        extern crate std;
        use std::panic::{AssertUnwindSafe, catch_unwind};

        let mut actions = Actions::default();
        let selected = entry("draft", 2);
        actions.observe_selection(Some(selected));
        actions.stage_unlink().unwrap();
        assert!(
            catch_unwind(AssertUnwindSafe(|| {
                actions.confirm_with_outcome::<()>(|_| panic!("writer interrupted"));
            }))
            .is_err()
        );
        assert_eq!(actions.unresolved().unwrap().expected, selected);
        assert_eq!(
            actions.confirm_with_outcome::<()>(|_| panic!("duplicate dispatch after unwind")),
            Dispatch::AwaitingReconciliation
        );
        assert_eq!(
            actions.reconcile(|_| Resolution::NotApplied),
            Reconciliation::RetryPending
        );
    }

    #[test]
    fn rejects_invalid_names_and_same_name_without_mutating_state() {
        let mut actions = Actions::default();
        assert_eq!(actions.stage_unlink(), Err(StageError::NoSelection));
        let selected = entry("same", 1);
        actions.observe_selection(Some(selected));
        assert_eq!(actions.stage_rename(b"same"), Err(StageError::SameName));
        for (bytes, error) in [
            (b"".as_slice(), NameError::Length),
            (b".".as_slice(), NameError::SpecialComponent),
            (b"..".as_slice(), NameError::SpecialComponent),
            (b"dir/file".as_slice(), NameError::SeparatorOrNul),
            (b"file\0hidden".as_slice(), NameError::SeparatorOrNul),
            (b"\xff".as_slice(), NameError::InvalidUtf8),
        ] {
            assert_eq!(
                actions.stage_rename(bytes),
                Err(StageError::InvalidName(error))
            );
        }
        let maximum = [b'a'; MAX_COMPONENT_BYTES];
        assert!(EntryName::parse(&maximum).is_ok());
        let oversized = [b'a'; MAX_COMPONENT_BYTES + 1];
        assert_eq!(
            actions.stage_rename(&oversized),
            Err(StageError::InvalidName(NameError::Length))
        );
        assert_eq!(actions.selected(), Some(&selected));
        assert!(actions.pending().is_none());
    }
}
