//! Fixed-capacity command recall for a single Terminal session.

mod line;

pub use line::{CommandLine, InputError};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HistoryError {
    Disabled,
    Length,
    Blank,
    Control,
}

#[derive(Clone, Copy)]
struct Entry<const BYTES: usize> {
    bytes: [u8; BYTES],
    length: usize,
}

impl<const BYTES: usize> Entry<BYTES> {
    const EMPTY: Self = Self {
        bytes: [0; BYTES],
        length: 0,
    };

    fn set(&mut self, command: &str) {
        self.bytes[..command.len()].copy_from_slice(command.as_bytes());
        self.bytes[command.len()..].fill(0);
        self.length = command.len();
    }

    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.length]).expect("validated command history")
    }
}

/// In-memory recall. Callers record only explicitly submitted commands and
/// decide which commands are private. Returned strings are for editing.
pub struct History<const ENTRIES: usize, const BYTES: usize> {
    entries: [Entry<BYTES>; ENTRIES],
    end: usize,
    count: usize,
    recalled_age: Option<usize>,
}

impl<const ENTRIES: usize, const BYTES: usize> Default for History<ENTRIES, BYTES> {
    fn default() -> Self {
        Self {
            entries: [Entry::EMPTY; ENTRIES],
            end: 0,
            count: 0,
            recalled_age: None,
        }
    }
}

impl<const ENTRIES: usize, const BYTES: usize> History<ENTRIES, BYTES> {
    pub const fn len(&self) -> usize {
        self.count
    }

    pub const fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Record an accepted submission. The newest identical command is
    /// deduplicated. At capacity the oldest command is replaced. Invalid
    /// submissions leave both contents and navigation unchanged.
    pub fn record(&mut self, command: &str) -> Result<bool, HistoryError> {
        if ENTRIES == 0 {
            return Err(HistoryError::Disabled);
        }
        if command.len() > BYTES {
            return Err(HistoryError::Length);
        }
        if command.chars().any(char::is_control) {
            return Err(HistoryError::Control);
        }
        if command.trim().is_empty() {
            return Err(HistoryError::Blank);
        }
        self.recalled_age = None;
        if self.count != 0 && self.entry(0) == command {
            return Ok(false);
        }
        self.entries[self.end].set(command);
        self.end = if self.end + 1 == ENTRIES {
            0
        } else {
            self.end + 1
        };
        self.count = self.count.saturating_add(1).min(ENTRIES);
        Ok(true)
    }

    /// Recall an older command. The oldest remains selected at the boundary.
    pub fn previous(&mut self) -> Option<&str> {
        let oldest = self.count.checked_sub(1)?;
        let age = self.recalled_age.map_or(0, |age| (age + 1).min(oldest));
        self.recalled_age = Some(age);
        Some(self.entry(age))
    }

    /// Recall a newer command. None leaves history and returns to the caller's
    /// draft, which the caller owns independently from history.
    pub fn next_newer(&mut self) -> Option<&str> {
        self.recalled_age = self.recalled_age?.checked_sub(1);
        self.recalled_age.map(|age| self.entry(age))
    }

    pub fn clear(&mut self) {
        self.entries.fill(Entry::EMPTY);
        self.end = 0;
        self.count = 0;
        self.recalled_age = None;
    }

    fn entry(&self, age: usize) -> &str {
        let distance = age + 1;
        let index = if distance <= self.end {
            self.end - distance
        } else {
            ENTRIES - (distance - self.end)
        };
        self.entries[index].as_str()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eviction_keeps_most_recent_entries_in_order_across_wrap() {
        let mut history = History::<3, 16>::default();
        for command in ["one", "two", "three", "four", "five"] {
            assert_eq!(history.record(command), Ok(true));
        }
        assert_eq!(history.len(), 3);
        assert_eq!(history.previous(), Some("five"));
        assert_eq!(history.previous(), Some("four"));
        assert_eq!(history.previous(), Some("three"));
        assert_eq!(history.previous(), Some("three"));
        assert_eq!(history.next_newer(), Some("four"));
        assert_eq!(history.next_newer(), Some("five"));
        assert_eq!(history.next_newer(), None);
        assert_eq!(history.next_newer(), None);
        assert_eq!(history.previous(), Some("five"));
    }

    #[test]
    fn deduplication_is_adjacent_and_accepted_submissions_reset_navigation() {
        let mut history = History::<3, 8>::default();
        for command in ["one", "two", "one"] {
            assert_eq!(history.record(command), Ok(true));
        }
        assert_eq!(history.previous(), Some("one"));
        assert_eq!(history.previous(), Some("two"));
        assert_eq!(history.record("one"), Ok(false));
        assert_eq!(history.len(), 3);
        assert_eq!(history.next_newer(), None);
        assert_eq!(history.previous(), Some("one"));
        assert_eq!(history.record("new"), Ok(true));
        assert_eq!(history.previous(), Some("new"));
    }

    #[test]
    fn rejects_untrusted_control_and_preserves_navigation_on_errors() {
        let mut history = History::<2, 8>::default();
        history.record("one").unwrap();
        history.record("two").unwrap();
        assert_eq!(history.previous(), Some("two"));
        for (command, error) in [
            ("", HistoryError::Blank),
            ("  ", HistoryError::Blank),
            ("line\n2", HistoryError::Control),
            ("\x1b[31m", HistoryError::Control),
            ("x\u{0085}", HistoryError::Control),
            ("123456789", HistoryError::Length),
        ] {
            assert_eq!(history.record(command), Err(error));
        }
        assert_eq!(history.previous(), Some("one"));
        assert_eq!(history.len(), 2);
    }

    #[test]
    fn counts_utf8_bytes_and_handles_disabled_or_cleared_history() {
        let mut disabled = History::<0, 16>::default();
        assert_eq!(disabled.record("command"), Err(HistoryError::Disabled));
        assert_eq!(disabled.previous(), None);
        assert_eq!(disabled.next_newer(), None);
        let mut history = History::<1, 4>::default();
        assert_eq!(history.record("\u{1f642}"), Ok(true));
        assert_eq!(history.record("\u{1f642}x"), Err(HistoryError::Length));
        assert_eq!(history.previous(), Some("\u{1f642}"));
        history.clear();
        assert!(history.is_empty());
        assert_eq!(history.previous(), None);
        assert_eq!(history.record("new"), Ok(true));
        assert_eq!(history.previous(), Some("new"));
    }
}
