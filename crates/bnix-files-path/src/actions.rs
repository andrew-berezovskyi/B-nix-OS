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
    NoSelection,
    InvalidName(NameError),
    SameName,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Confirmation {
    NothingPending,
    Applied,
}

#[derive(Default)]
pub struct Actions {
    selected: Option<Entry>,
    pending: Option<Request>,
}

impl Actions {
    pub const fn selected(&self) -> Option<&Entry> {
        self.selected.as_ref()
    }

    pub const fn pending(&self) -> Option<&Request> {
        self.pending.as_ref()
    }

    /// Update the observed selection. Any changed observation invalidates the
    /// pending confirmation, including a generation or name change.
    pub fn observe_selection(&mut self, entry: Option<Entry>) {
        if self.selected != entry {
            self.pending = None;
            self.selected = entry;
        }
    }

    pub fn stage_rename(&mut self, bytes: &[u8]) -> Result<(), StageError> {
        let expected = self.selected.ok_or(StageError::NoSelection)?;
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
        let expected = self.selected.ok_or(StageError::NoSelection)?;
        self.pending = Some(Request {
            expected,
            rename_to: None,
        });
        Ok(())
    }

    pub fn cancel(&mut self) {
        self.pending = None;
    }

    /// Submit only after confirmation. The writer owns authority, rechecks
    /// live identity and name as part of the operation, handles conflict
    /// policy, and reports success only when complete. An error preserves
    /// the request and current selection for an explicit retry.
    pub fn confirm<E>(
        &mut self,
        write: impl FnOnce(&Request) -> Result<(), E>,
    ) -> Result<Confirmation, E> {
        let Some(request) = self.pending.as_ref() else {
            return Ok(Confirmation::NothingPending);
        };
        write(request)?;
        self.selected = request.rename_to.map(|name| Entry {
            name,
            ..request.expected
        });
        self.pending = None;
        Ok(Confirmation::Applied)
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
