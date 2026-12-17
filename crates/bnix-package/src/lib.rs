//! Bounded native package manifest validation.

#![no_std]
#![forbid(unsafe_code)]

pub mod archive;
pub mod catalog_index;
pub mod catalog_signature;
pub mod catalog_snapshot;
pub mod catalog_trust;
pub mod check_schedule;
pub mod installed_graph;
pub mod payload;
pub mod presentation;
pub mod resolver;
pub mod store;
pub mod transaction;
pub mod update;

pub const MAX_BYTES: usize = 64 * 1024;
const MAX_FILES: usize = 128;
const MAX_DEPS: usize = 32;
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_PACKAGE_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Version(pub u32, pub u32, pub u32);

impl Version {
    pub fn parse(value: &str) -> Option<Self> {
        if value.len() > 32 {
            return None;
        }
        let mut segments = value.split('.');
        let mut number = || u32::try_from(decimal(segments.next()?)?).ok();
        let version = Self(number()?, number()?, number()?);
        segments.next().is_none().then_some(version)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Architecture {
    X86_64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    App,
    Service,
    Library,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
    User,
    System,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileKind {
    Data,
    Executable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Size,
    Text,
    Header,
    Field,
    Record,
    Order,
    Limit,
    SelfDependency,
    PathCollision,
    MissingEntry,
    MissingIcon,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Dependency<'a> {
    pub id: &'a str,
    pub version: Version,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct File<'a> {
    pub path: &'a str,
    pub kind: FileKind,
    pub bytes: u64,
    pub sha256: &'a str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Localized<'a> {
    pub locale: &'a str,
    pub title: &'a str,
    pub description: &'a str,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Manifest<'a> {
    pub id: &'a str,
    pub version: Version,
    pub architecture: Architecture,
    pub kind: Kind,
    pub scope: Scope,
    pub min_os: Version,
    pub title: &'a str,
    pub description: &'a str,
    pub publisher: &'a str,
    pub category: &'a str,
    pub license: &'a str,
    pub entry: Option<&'a str>,
    pub icon: Option<&'a str>,
    records: &'a str,
}

impl<'a> Manifest<'a> {
    /// Check syntax, resource limits and internal references. Authenticate the
    /// original bytes separately before relying on package claims.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        if bytes.is_empty() || bytes.len() > MAX_BYTES {
            return Err(Error::Size);
        }
        let text = core::str::from_utf8(bytes).map_err(|_| Error::Text)?;
        let text = text.strip_suffix('\n').ok_or(Error::Text)?;
        let mut lines = text.splitn(15, '\n');
        if lines.next() != Some("BNIX-PACKAGE\t1") {
            return Err(Error::Header);
        }
        let mut field = |key| {
            let (name, value) = lines
                .next()
                .and_then(|line| line.split_once('\t'))
                .ok_or(Error::Field)?;
            if name != key {
                return Err(Error::Field);
            }
            Ok(value)
        };
        let id = field("id")?;
        let version = Version::parse(field("version")?).ok_or(Error::Field)?;
        if !identifier(id) || field("arch")? != "x86_64" {
            return Err(Error::Field);
        }
        let kind = match field("kind")? {
            "app" => Kind::App,
            "service" => Kind::Service,
            "library" => Kind::Library,
            _ => return Err(Error::Field),
        };
        let scope = match field("scope")? {
            "user" => Scope::User,
            "system" => Scope::System,
            _ => return Err(Error::Field),
        };
        let min_os = Version::parse(field("min-os")?).ok_or(Error::Field)?;
        let title = label(field("title")?, 96).ok_or(Error::Field)?;
        let description = label(field("description")?, 512).ok_or(Error::Field)?;
        let publisher = label(field("publisher")?, 96).ok_or(Error::Field)?;
        let category = field("category")?;
        let license = label(field("license")?, 96).ok_or(Error::Field)?;
        let entry = optional_path(field("entry")?).ok_or(Error::Field)?;
        let icon = optional_path(field("icon")?).ok_or(Error::Field)?;
        if !identifier(category) || (kind == Kind::Library) != entry.is_none() {
            return Err(Error::Field);
        }
        let records = lines.next().ok_or(Error::Record)?;
        let manifest = Self {
            id,
            version,
            architecture: Architecture::X86_64,
            kind,
            scope,
            min_os,
            title,
            description,
            publisher,
            category,
            license,
            entry,
            icon,
            records,
        };
        manifest.check_records()?;
        Ok(manifest)
    }

    pub fn dependencies(&self) -> impl Iterator<Item = Dependency<'a>> + '_ {
        self.records
            .lines()
            .filter_map(|line| line.strip_prefix("dep\t").and_then(dependency))
    }

    pub fn files(&self) -> impl Iterator<Item = File<'a>> + '_ {
        self.records
            .lines()
            .filter_map(|line| line.strip_prefix("file\t").and_then(file))
    }

    pub fn localized(&self) -> impl Iterator<Item = Localized<'a>> + '_ {
        self.records
            .lines()
            .filter_map(|line| line.strip_prefix("locale\t").and_then(localized))
    }

    fn check_records(&self) -> Result<(), Error> {
        let mut phase = 0;
        let mut previous_locale = "";
        let mut previous_dep = "";
        let mut paths = [""; MAX_FILES];
        let mut count = 0;
        let mut deps = 0;
        let mut total = 0;
        let mut entry_found = self.entry.is_none();
        let mut icon_found = self.icon.is_none();
        for line in self.records.split('\n') {
            let (key, value) = line.split_once('\t').ok_or(Error::Record)?;
            match key {
                "locale" if phase == 0 => {
                    let local = localized(value).ok_or(Error::Record)?;
                    if local.locale <= previous_locale {
                        return Err(Error::Order);
                    }
                    previous_locale = local.locale;
                }
                "dep" if phase <= 1 => {
                    phase = 1;
                    let dep = dependency(value).ok_or(Error::Record)?;
                    if dep.id == self.id {
                        return Err(Error::SelfDependency);
                    }
                    if dep.id <= previous_dep {
                        return Err(Error::Order);
                    }
                    previous_dep = dep.id;
                    deps += 1;
                    if deps > MAX_DEPS {
                        return Err(Error::Limit);
                    }
                }
                "file" => {
                    phase = 2;
                    let file = file(value).ok_or(Error::Record)?;
                    if count == MAX_FILES || file.bytes > MAX_FILE_BYTES {
                        return Err(Error::Limit);
                    }
                    total += file.bytes;
                    if total > MAX_PACKAGE_BYTES {
                        return Err(Error::Limit);
                    }
                    if count != 0 && file.path <= paths[count - 1] {
                        return Err(Error::Order);
                    }
                    if paths[..count].iter().any(|prefix| {
                        file.path
                            .strip_prefix(*prefix)
                            .is_some_and(|suffix| suffix.starts_with('/'))
                    }) {
                        return Err(Error::PathCollision);
                    }
                    paths[count] = file.path;
                    count += 1;
                    entry_found |= self.entry == Some(file.path)
                        && file.kind == FileKind::Executable
                        && file.bytes != 0;
                    icon_found |= self.icon == Some(file.path)
                        && file.kind == FileKind::Data
                        && file.bytes != 0;
                }
                _ => return Err(Error::Record),
            }
        }
        if !entry_found {
            return Err(Error::MissingEntry);
        }
        if !icon_found {
            return Err(Error::MissingIcon);
        }
        if count == 0 {
            return Err(Error::Record);
        }
        Ok(())
    }
}

fn decimal(value: &str) -> Option<u64> {
    if value.is_empty() || (value.len() > 1 && value.starts_with('0')) {
        return None;
    }
    value.bytes().try_fold(0_u64, |accum, byte| {
        if !byte.is_ascii_digit() {
            return None;
        }
        accum.checked_mul(10)?.checked_add(u64::from(byte - b'0'))
    })
}

fn identifier(value: &str) -> bool {
    value.len() <= 64
        && value.split('.').all(|part| {
            part.starts_with(|ch: char| ch.is_ascii_lowercase())
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
                && !part.ends_with('-')
        })
}

fn label(value: &str, max: usize) -> Option<&str> {
    (!value.is_empty()
        && value.len() <= max
        && value.trim() == value
        && !value.chars().any(char::is_control))
    .then_some(value)
}

fn path(value: &str) -> bool {
    value.len() <= 240
        && value.split('/').all(|part| {
            !part.is_empty()
                && part.len() <= 64
                && !matches!(part, "." | "..")
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        })
}

fn optional_path(value: &str) -> Option<Option<&str>> {
    if value == "-" {
        Some(None)
    } else {
        path(value).then_some(Some(value))
    }
}

fn dependency(value: &str) -> Option<Dependency<'_>> {
    let (id, version) = value.split_once('\t')?;
    identifier(id).then_some(Dependency {
        id,
        version: Version::parse(version)?,
    })
}

fn file(value: &str) -> Option<File<'_>> {
    let mut parts = value.split('\t');
    let path_value = parts.next()?;
    let kind = match parts.next()? {
        "data" => FileKind::Data,
        "exec" => FileKind::Executable,
        _ => return None,
    };
    let bytes = decimal(parts.next()?)?;
    let sha256 = parts.next()?;
    (parts.next().is_none()
        && path(path_value)
        && sha256.len() == 64
        && sha256
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
    .then_some(File {
        path: path_value,
        kind,
        bytes,
        sha256,
    })
}

fn localized(value: &str) -> Option<Localized<'_>> {
    let (locale, rest) = value.split_once('\t')?;
    let (title, description) = rest.split_once('\t')?;
    matches!(locale, "en" | "uk").then_some(Localized {
        locale,
        title: label(title, 96)?,
        description: label(description, 512)?,
    })
}

#[cfg(test)]
mod tests;
