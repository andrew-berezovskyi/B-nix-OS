#![no_std]
#![forbid(unsafe_code)]

//! Portable Settings preference records.
//!
//! The 16-byte record contains the `BNXP` magic, a u16 version and a u16
//! total length, theme and locale bytes, a flags byte, a window control
//! side byte, then the scale numerator and denominator as u16 values.
//! All multibyte fields use little endian. Flag bit 0 means reduced motion.
//! Version 1 reserved the side byte as zero and implied right-side controls.

pub mod edit;
pub mod panel;
pub mod search;

const MAGIC: [u8; 4] = *b"BNXP";
const LEGACY_VERSION: u16 = 1;
const VERSION: u16 = 2;
pub const RECORD_BYTES: usize = 16;
pub const MAX_SCALE_COMPONENT: u16 = 1024;
const REDUCED_MOTION: u8 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Theme {
    Light = 0,
    Dark = 1,
    HighContrast = 2,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Locale {
    English = 0,
    Ukrainian = 1,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum WindowControls {
    Right = 0,
    Left = 1,
}

/// Reduced rational scale from 1/2 through 4/1 inclusive.
/// The domain matches the compositor custom scale contract (D-509).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Scale {
    numerator: u16,
    denominator: u16,
}

impl Scale {
    pub const IDENTITY: Self = Self {
        numerator: 1,
        denominator: 1,
    };

    pub fn new(numerator: u16, denominator: u16) -> Result<Self, Error> {
        let top = u32::from(numerator);
        let bottom = u32::from(denominator);
        if numerator == 0
            || denominator == 0
            || numerator > MAX_SCALE_COMPONENT
            || denominator > MAX_SCALE_COMPONENT
            || top * 2 < bottom
            || top > bottom * 4
        {
            return Err(Error::Scale);
        }
        let divisor = gcd(numerator, denominator);
        Ok(Self {
            numerator: numerator / divisor,
            denominator: denominator / divisor,
        })
    }

    pub const fn ratio(self) -> (u16, u16) {
        (self.numerator, self.denominator)
    }
}

fn gcd(mut left: u16, mut right: u16) -> u16 {
    while right != 0 {
        (left, right) = (right, left % right);
    }
    left
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Length,
    Magic,
    Version,
    Reserved,
    Theme,
    Locale,
    WindowControls,
    Scale,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Preferences {
    pub theme: Theme,
    pub locale: Locale,
    pub scale: Scale,
    pub reduced_motion: bool,
    pub window_controls: WindowControls,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            theme: Theme::Dark,
            locale: Locale::English,
            scale: Scale::IDENTITY,
            reduced_motion: false,
            window_controls: WindowControls::Right,
        }
    }
}

impl Preferences {
    pub fn encode(self) -> [u8; RECORD_BYTES] {
        let mut record = [0; RECORD_BYTES];
        record[..4].copy_from_slice(&MAGIC);
        record[4..6].copy_from_slice(&VERSION.to_le_bytes());
        record[6..8].copy_from_slice(&(RECORD_BYTES as u16).to_le_bytes());
        record[8] = self.theme as u8;
        record[9] = self.locale as u8;
        record[10] = if self.reduced_motion {
            REDUCED_MOTION
        } else {
            0
        };
        record[11] = self.window_controls as u8;
        record[12..14].copy_from_slice(&self.scale.numerator.to_le_bytes());
        record[14..16].copy_from_slice(&self.scale.denominator.to_le_bytes());
        record
    }

    /// Validate the entire record before applying any settings. Policy for
    /// fallback or replacement of existing settings belongs to the caller.
    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let record: &[u8; RECORD_BYTES] = bytes.try_into().map_err(|_| Error::Length)?;
        if record[..4] != MAGIC {
            return Err(Error::Magic);
        }
        let version = field(record, 4);
        if version != LEGACY_VERSION && version != VERSION {
            return Err(Error::Version);
        }
        if usize::from(field(record, 6)) != RECORD_BYTES {
            return Err(Error::Length);
        }
        if record[10] & !REDUCED_MOTION != 0 || (version == LEGACY_VERSION && record[11] != 0) {
            return Err(Error::Reserved);
        }
        let theme = match record[8] {
            0 => Theme::Light,
            1 => Theme::Dark,
            2 => Theme::HighContrast,
            _ => return Err(Error::Theme),
        };
        let locale = match record[9] {
            0 => Locale::English,
            1 => Locale::Ukrainian,
            _ => return Err(Error::Locale),
        };
        let window_controls = match record[11] {
            0 => WindowControls::Right,
            1 => WindowControls::Left,
            _ => return Err(Error::WindowControls),
        };
        Ok(Self {
            theme,
            locale,
            reduced_motion: record[10] == REDUCED_MOTION,
            window_controls,
            scale: Scale::new(field(record, 12), field(record, 14))?,
        })
    }
}

fn field(record: &[u8; RECORD_BYTES], start: usize) -> u16 {
    u16::from_le_bytes([record[start], record[start + 1]])
}

#[cfg(test)]
mod tests;
