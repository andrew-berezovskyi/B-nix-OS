//! Authenticated-caller presentation metadata for a single package release.

use crate::{Manifest, Version, decimal, identifier, label, path, update::Channel};

pub const MAX_PRESENTATION_BYTES: usize = 24 * 1024;
const MAX_NOTES: usize = 24;
const MAX_SCREENSHOTS: usize = 12;
const MAX_SCREENSHOT_BYTES: u64 = 8 * 1024 * 1024;
const MAX_IMAGE_PIXELS: u32 = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Language {
    English,
    Ukrainian,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Key<'a> {
    pub id: &'a str,
    pub version: Version,
    pub channel: Channel,
}

impl<'a> Key<'a> {
    pub fn from_manifest(manifest: &Manifest<'a>, channel: Channel) -> Self {
        Self {
            id: manifest.id,
            version: manifest.version,
            channel,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Note<'a> {
    pub language: Language,
    pub position: u8,
    pub text: &'a str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ImageFormat {
    Png,
    Webp,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Asset<'a> {
    pub path: &'a str,
    pub format: ImageFormat,
    pub width: u16,
    pub height: u16,
    pub bytes: u64,
    pub sha256: [u8; 32],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Screenshot<'a> {
    pub language: Language,
    pub position: u8,
    pub asset: Asset<'a>,
    pub alt: &'a str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Size,
    Text,
    Header,
    Identity,
    Record,
    Order,
    Limit,
    DuplicateAsset,
    ConflictingAsset,
}

#[derive(Debug)]
pub struct Presentation<'a> {
    key: Key<'a>,
    notes: [Option<Note<'a>>; MAX_NOTES],
    screenshots: [Option<Screenshot<'a>>; MAX_SCREENSHOTS],
}

impl<'a> Presentation<'a> {
    /// Check canonical metadata against an expected authenticated package key.
    /// The caller authenticates the original bytes, including asset references.
    pub fn parse(bytes: &'a [u8], expected: Key<'_>) -> Result<Self, Error> {
        if bytes.is_empty() || bytes.len() > MAX_PRESENTATION_BYTES {
            return Err(Error::Size);
        }
        let text = core::str::from_utf8(bytes).map_err(|_| Error::Text)?;
        let mut lines = text.strip_suffix('\n').ok_or(Error::Text)?.split('\n');
        let key = header(lines.next().ok_or(Error::Header)?).ok_or(Error::Header)?;
        if key != expected {
            return Err(Error::Identity);
        }
        let mut result = Self {
            key,
            notes: [None; MAX_NOTES],
            screenshots: [None; MAX_SCREENSHOTS],
        };
        let mut order = None;
        let mut notes = 0;
        let mut screenshots = 0;
        for line in lines {
            let (kind, value) = line.split_once('\t').ok_or(Error::Record)?;
            match kind {
                "note" => {
                    let note = note(value).ok_or(Error::Record)?;
                    advance(&mut order, (Group::Note, note.language), note.position)?;
                    *result.notes.get_mut(notes).ok_or(Error::Limit)? = Some(note);
                    notes += 1;
                }
                "screenshot" => {
                    let screenshot = screenshot(value).ok_or(Error::Record)?;
                    advance(
                        &mut order,
                        (Group::Screenshot, screenshot.language),
                        screenshot.position,
                    )?;
                    for previous in result.screenshots[..screenshots].iter().flatten() {
                        if previous.asset.path == screenshot.asset.path {
                            if previous.language == screenshot.language {
                                return Err(Error::DuplicateAsset);
                            }
                            if previous.asset != screenshot.asset {
                                return Err(Error::ConflictingAsset);
                            }
                        }
                    }
                    *result
                        .screenshots
                        .get_mut(screenshots)
                        .ok_or(Error::Limit)? = Some(screenshot);
                    screenshots += 1;
                }
                _ => return Err(Error::Record),
            }
        }
        if notes == 0 && screenshots == 0 {
            return Err(Error::Record);
        }
        Ok(result)
    }

    pub fn key(&self) -> Key<'a> {
        self.key
    }

    pub fn notes(&self, requested: Language) -> impl Iterator<Item = Note<'a>> + '_ {
        let entries = self.notes.iter().flatten();
        let language = fallback(
            requested,
            entries.clone().any(|entry| entry.language == requested),
        );
        entries
            .copied()
            .filter(move |entry| entry.language == language)
    }

    pub fn screenshots(&self, requested: Language) -> impl Iterator<Item = Screenshot<'a>> + '_ {
        let entries = self.screenshots.iter().flatten();
        let language = fallback(
            requested,
            entries.clone().any(|entry| entry.language == requested),
        );
        entries
            .copied()
            .filter(move |entry| entry.language == language)
    }
}

fn fallback(requested: Language, available: bool) -> Language {
    if available {
        requested
    } else {
        Language::English
    }
}

#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
enum Group {
    Note,
    Screenshot,
}

fn advance(
    previous: &mut Option<((Group, Language), u8)>,
    group: (Group, Language),
    position: u8,
) -> Result<(), Error> {
    let expected = match *previous {
        Some((prior, slot)) if group == prior => slot.checked_add(1).ok_or(Error::Order)?,
        Some((prior, _)) if group < prior => return Err(Error::Order),
        _ => 1,
    };
    if position != expected {
        return Err(Error::Order);
    }
    *previous = Some((group, position));
    Ok(())
}

fn header(line: &str) -> Option<Key<'_>> {
    let [magic, version, id, release, channel] = columns(line)?;
    if magic != "BNIX-PRESENTATION" || version != "1" || !identifier(id) {
        return None;
    }
    let channel = match channel {
        "stable" => Channel::Stable,
        "beta" => Channel::Beta,
        "development" => Channel::Development,
        _ => return None,
    };
    Some(Key {
        id,
        version: Version::parse(release)?,
        channel,
    })
}

fn language(value: &str) -> Option<Language> {
    match value {
        "en" => Some(Language::English),
        "uk" => Some(Language::Ukrainian),
        _ => None,
    }
}

fn note(value: &str) -> Option<Note<'_>> {
    let [locale, position, text] = columns(value)?;
    Some(Note {
        language: language(locale)?,
        position: u8::try_from(decimal(position)?).ok()?,
        text: label(text, 768)?,
    })
}

fn screenshot(value: &str) -> Option<Screenshot<'_>> {
    let [
        locale,
        position,
        format,
        width,
        height,
        bytes,
        digest,
        location,
        alt,
    ] = columns(value)?;
    let format = match format {
        "png" if location.ends_with(".png") => ImageFormat::Png,
        "webp" if location.ends_with(".webp") => ImageFormat::Webp,
        _ => return None,
    };
    let width = dimension(width)?;
    let height = dimension(height)?;
    let bytes = decimal(bytes)?;
    if !path(location)
        || !(1..=MAX_SCREENSHOT_BYTES).contains(&bytes)
        || u32::from(width) * u32::from(height) > MAX_IMAGE_PIXELS
    {
        return None;
    }
    Some(Screenshot {
        language: language(locale)?,
        position: u8::try_from(decimal(position)?).ok()?,
        asset: Asset {
            path: location,
            format,
            width,
            height,
            bytes,
            sha256: digest_bytes(digest)?,
        },
        alt: label(alt, 192)?,
    })
}

fn dimension(value: &str) -> Option<u16> {
    let pixels = u16::try_from(decimal(value)?).ok()?;
    (1..=4096).contains(&pixels).then_some(pixels)
}

fn columns<const N: usize>(value: &str) -> Option<[&str; N]> {
    let mut fields = value.split('\t');
    let mut result = [""; N];
    for field in &mut result {
        *field = fields.next()?;
    }
    fields.next().is_none().then_some(result)
}

fn digest_bytes(value: &str) -> Option<[u8; 32]> {
    if value.len() != 64 {
        return None;
    }
    let digit = |value: u8| match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        _ => None,
    };
    let mut decoded = [0; 32];
    for (pair, result) in value.as_bytes().chunks_exact(2).zip(&mut decoded) {
        *result = digit(pair[0])? << 4 | digit(pair[1])?;
    }
    Some(decoded)
}

#[cfg(test)]
mod tests;
