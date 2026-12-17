//! Bounded notification history and presentation rules for one shell session.

use core::num::NonZeroU64;

pub mod admission;

pub const INBOX_CAPACITY: usize = 16;
pub const PER_SOURCE_CAPACITY: usize = 3;
pub const MAX_TITLE_BYTES: usize = 64;
pub const MAX_BODY_BYTES: usize = 240;

/// Identity assigned by the trusted shell adapter after authenticating a source.
/// Retain the same identity for one origin across reconnects while its notices live.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SourceId(NonZeroU64);

impl SourceId {
    pub const fn new(raw: NonZeroU64) -> Self {
        Self(raw)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NoticeId(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Screen {
    Unlocked,
    LockedHidden,
    LockedRedacted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Text,
    SourceQuota,
    Capacity,
    IdentityExhausted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NoticeView<'a> {
    pub id: NoticeId,
    pub source: SourceId,
    pub title: &'a str,
    pub body: &'a str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Row<'a> {
    Notice(NoticeView<'a>),
    /// The shell can draw an anonymous placeholder with no source or content.
    Redacted,
}

#[derive(Clone, Copy)]
struct Text<const N: usize> {
    bytes: [u8; N],
    length: usize,
}

impl<const N: usize> Text<N> {
    fn new(value: &str) -> Result<Self, Error> {
        if value.len() > N
            || value.chars().any(|character| {
                character.is_control()
                    || matches!(character, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            })
        {
            return Err(Error::Text);
        }
        let mut bytes = [0; N];
        bytes[..value.len()].copy_from_slice(value.as_bytes());
        Ok(Self {
            bytes,
            length: value.len(),
        })
    }

    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.length]).expect("copied from a valid UTF-8 string")
    }
}

#[derive(Clone, Copy)]
struct Notice {
    id: NoticeId,
    source: SourceId,
    title: Text<MAX_TITLE_BYTES>,
    body: Text<MAX_BODY_BYTES>,
}

impl Notice {
    fn view(&self) -> NoticeView<'_> {
        NoticeView {
            id: self.id,
            source: self.source,
            title: self.title.as_str(),
            body: self.body.as_str(),
        }
    }
}

/// Trusted shell state. Keep it scoped to one session and derive source
/// identities and screen state outside the inbox.
pub struct Inbox {
    notices: [Option<Notice>; INBOX_CAPACITY],
    count: usize,
    next_id: Option<u64>,
    screen: Screen,
    do_not_disturb: bool,
}

impl Default for Inbox {
    fn default() -> Self {
        Self::new()
    }
}

impl Inbox {
    pub const fn new() -> Self {
        Self {
            notices: [None; INBOX_CAPACITY],
            count: 0,
            next_id: Some(1),
            screen: Screen::LockedHidden,
            do_not_disturb: false,
        }
    }

    /// Retain an owned notice. Quota or capacity failures never evict history.
    pub fn post(&mut self, source: SourceId, title: &str, body: &str) -> Result<NoticeId, Error> {
        let title = Text::new(title)?;
        if title.as_str().trim().is_empty() {
            return Err(Error::Text);
        }
        let body = Text::new(body)?;
        if self.notices[..self.count]
            .iter()
            .flatten()
            .filter(|entry| entry.source == source)
            .count()
            >= PER_SOURCE_CAPACITY
        {
            return Err(Error::SourceQuota);
        }
        if self.count == INBOX_CAPACITY {
            return Err(Error::Capacity);
        }
        let id = self.next_id.ok_or(Error::IdentityExhausted)?;
        self.next_id = id.checked_add(1);
        let id = NoticeId(id);
        self.notices[self.count] = Some(Notice {
            id,
            source,
            title,
            body,
        });
        self.count += 1;
        Ok(id)
    }

    /// Remove exactly one notice selected by the trusted shell.
    pub fn dismiss(&mut self, id: NoticeId) -> bool {
        let Some(index) = self.notices[..self.count]
            .iter()
            .position(|entry| entry.is_some_and(|notice| notice.id == id))
        else {
            return false;
        };
        self.notices.copy_within(index + 1..self.count, index);
        self.count -= 1;
        self.notices[self.count] = None;
        true
    }

    pub fn dismiss_all(&mut self) {
        self.notices[..self.count].fill(None);
        self.count = 0;
    }

    /// Apply the trusted session policy. Lock modes hide all source identity and content.
    pub fn set_screen(&mut self, screen: Screen) {
        self.screen = screen;
    }

    pub fn set_do_not_disturb(&mut self, enabled: bool) {
        self.do_not_disturb = enabled;
    }

    /// Newest-first history. Do Not Disturb suppresses toasts and leaves history available.
    pub fn rows(&self) -> impl Iterator<Item = Row<'_>> {
        self.notices[..self.count]
            .iter()
            .rev()
            .flatten()
            .filter_map(|notice| match self.screen {
                Screen::Unlocked => Some(Row::Notice(notice.view())),
                Screen::LockedRedacted => Some(Row::Redacted),
                Screen::LockedHidden => None,
            })
    }

    /// Query a pending toast immediately before presentation so a later mode
    /// change or dismissal can suppress it. The shell owns toast timing.
    pub fn toast(&self, id: NoticeId) -> Option<NoticeView<'_>> {
        if self.screen != Screen::Unlocked || self.do_not_disturb {
            return None;
        }
        self.notices[..self.count]
            .iter()
            .flatten()
            .find(|notice| notice.id == id)
            .map(Notice::view)
    }
}

#[cfg(test)]
mod tests;
