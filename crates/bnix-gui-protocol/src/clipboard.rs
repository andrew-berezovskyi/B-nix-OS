//! Bounded, session-local UTF-8 text storage for the trusted compositor.

use crate::input_router::Receiver;

pub const MAX_TEXT_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Locked,
    NotFocused,
    ResyncRequired,
    Empty,
    TooLong,
    InvalidText,
}

pub(crate) struct Clipboard {
    bytes: [u8; MAX_TEXT_BYTES],
    length: usize,
    source: Option<Receiver>,
    locked: bool,
}

impl Clipboard {
    pub(crate) const fn new() -> Self {
        Self {
            bytes: [0; MAX_TEXT_BYTES],
            length: 0,
            source: None,
            locked: false,
        }
    }

    pub(crate) const fn locked(&self) -> bool {
        self.locked
    }

    pub(crate) fn set_locked(&mut self, locked: bool) {
        self.locked = locked;
        if locked {
            self.clear();
        }
    }

    pub(crate) fn detach(&mut self, receiver: Receiver) {
        if self.source == Some(receiver) {
            self.clear();
        }
    }

    pub(crate) fn copy(&mut self, source: Receiver, bytes: &[u8]) -> Result<(), Error> {
        if bytes.is_empty() {
            return Err(Error::Empty);
        }
        if bytes.len() > MAX_TEXT_BYTES {
            return Err(Error::TooLong);
        }
        let text = core::str::from_utf8(bytes).map_err(|_| Error::InvalidText)?;
        if text
            .chars()
            .any(|character| character.is_control() && !matches!(character, '\t' | '\r' | '\n'))
        {
            return Err(Error::InvalidText);
        }
        self.clear();
        self.bytes[..bytes.len()].copy_from_slice(bytes);
        self.length = bytes.len();
        self.source = Some(source);
        Ok(())
    }

    pub(crate) fn paste<T>(&self, deliver: impl FnOnce(&str) -> T) -> Result<T, Error> {
        if self.length == 0 {
            return Err(Error::Empty);
        }
        let text =
            core::str::from_utf8(&self.bytes[..self.length]).map_err(|_| Error::InvalidText)?;
        Ok(deliver(text))
    }

    fn clear(&mut self) {
        self.bytes[..self.length].fill(0);
        self.length = 0;
        self.source = None;
    }
}
