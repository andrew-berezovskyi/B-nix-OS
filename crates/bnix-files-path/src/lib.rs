#![no_std]
#![forbid(unsafe_code)]

//! Lexical native absolute paths for Files.
//!
//! Path normalization does not resolve links, mounts or permissions. Path
//! lookup and confinement belong to the eventual VFS and its callers.

pub mod actions;
pub mod listing;
pub mod navigation;

pub const MAX_PATH_BYTES: usize = 4096;
pub const MAX_COMPONENT_BYTES: usize = 255;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    PathLength,
    ComponentLength,
    InvalidUtf8,
    Nul,
    NotAbsolute,
    AboveRoot,
}

pub struct AbsolutePath {
    bytes: [u8; MAX_PATH_BYTES],
    length: usize,
}

impl AbsolutePath {
    /// Validate the complete request and normalize lexically. The total byte
    /// limit includes the leading slash and applies to the original input.
    /// Empty components and dots are dropped. Dot-dot removes the preceding
    /// component, and attempts to move above the root fail.
    ///
    /// ASCII slash is the only separator. All other valid UTF-8 bytes retain
    /// their original spelling and case. The result has no trailing slash
    /// except at root.
    pub fn normalize(input: &[u8]) -> Result<Self, Error> {
        if input.len() > MAX_PATH_BYTES {
            return Err(Error::PathLength);
        }
        if input.first() != Some(&b'/') {
            return Err(Error::NotAbsolute);
        }
        if input.contains(&0) {
            return Err(Error::Nul);
        }
        let text = core::str::from_utf8(input).map_err(|_| Error::InvalidUtf8)?;
        let mut path = Self {
            bytes: [0; MAX_PATH_BYTES],
            length: 1,
        };
        path.bytes[0] = b'/';
        for component in text.split('/') {
            if component.len() > MAX_COMPONENT_BYTES {
                return Err(Error::ComponentLength);
            }
            match component {
                "" | "." => {}
                ".." => path.pop()?,
                value => path.push(value),
            }
        }
        Ok(path)
    }

    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.length]).expect("validated path")
    }

    /// Return the lexical parent for an Up request. The VFS still decides
    /// whether opening that path is allowed and which directory it names.
    pub fn parent(&self) -> Option<&str> {
        let path = self.as_str();
        if path == "/" {
            return None;
        }
        let (parent, _) = path.rsplit_once('/').expect("absolute path");
        Some(if parent.is_empty() { "/" } else { parent })
    }

    fn pop(&mut self) -> Result<(), Error> {
        if self.length == 1 {
            return Err(Error::AboveRoot);
        }
        let last_slash = self.bytes[..self.length]
            .iter()
            .rposition(|&byte| byte == b'/')
            .expect("root slash");
        self.length = last_slash.max(1);
        Ok(())
    }

    fn push(&mut self, component: &str) {
        // Each retained component contributes at most its original bytes and
        // one original separator, so the normalized prefix fits the input cap.
        if self.length != 1 {
            self.bytes[self.length] = b'/';
            self.length += 1;
        }
        let end = self.length + component.len();
        self.bytes[self.length..end].copy_from_slice(component.as_bytes());
        self.length = end;
    }
}

#[cfg(test)]
mod tests;
