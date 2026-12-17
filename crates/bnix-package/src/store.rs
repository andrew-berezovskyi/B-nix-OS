//! Bounded Store browsing of caller-provided package service snapshots.

use core::cmp::Ordering;

use crate::{Manifest, Version, identifier};

pub const MAX_ENTRIES: usize = 128;
pub const MAX_QUERY_BYTES: usize = 96;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Availability {
    Available,
    Offline,
    Incompatible,
    PolicyBlocked,
}

#[derive(Clone, Copy, Debug)]
pub struct Offer<'a> {
    pub manifest: &'a Manifest<'a>,
    pub availability: Availability,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Section {
    Catalog,
    Installed,
    Updates,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sort {
    Name,
    PackageId,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Language {
    English,
    Ukrainian,
}

impl Language {
    fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Ukrainian => "uk",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Filter<'a> {
    pub section: Section,
    pub query: &'a str,
    pub category: Option<&'a str>,
    pub sort: Sort,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    SourceLimit,
    DuplicatePackage,
    Query,
    Category,
    ResultCapacity,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Candidate {
    pub version: Version,
    pub availability: Availability,
}

#[derive(Clone, Copy, Debug)]
pub struct Row<'a> {
    pub manifest: &'a Manifest<'a>,
    pub installed_version: Option<Version>,
    /// None means the package service supplied no catalog offer.
    pub candidate: Option<Candidate>,
}

impl<'a> Row<'a> {
    pub fn display_text(self, language: Language) -> (&'a str, &'a str) {
        display_text(self.manifest, language)
    }
}

pub struct Results<'a, const CAPACITY: usize> {
    rows: [Option<Row<'a>>; CAPACITY],
    count: usize,
}

impl<'a, const CAPACITY: usize> Results<'a, CAPACITY> {
    pub fn rows(&self) -> impl ExactSizeIterator<Item = Row<'a>> + '_ {
        self.rows[..self.count]
            .iter()
            .map(|entry| entry.expect("populated browse row"))
    }

    fn push(&mut self, row: Row<'a>) -> Result<(), Error> {
        let slot = self.rows.get_mut(self.count).ok_or(Error::ResultCapacity)?;
        *slot = Some(row);
        self.count += 1;
        Ok(())
    }
}

/// The package service supplies at most one selected offer and one installed
/// record per package ID in the caller's current scope. Browsing does not
/// authenticate manifests, select installation versions or perform work.
pub struct Catalog<'a> {
    offers: &'a [Offer<'a>],
    installed: &'a [&'a Manifest<'a>],
}

impl<'a> Catalog<'a> {
    pub fn new(offers: &'a [Offer<'a>], installed: &'a [&'a Manifest<'a>]) -> Result<Self, Error> {
        if offers.len() > MAX_ENTRIES || installed.len() > MAX_ENTRIES {
            return Err(Error::SourceLimit);
        }
        validate_unique(offers.iter().map(|offer| offer.manifest.id))?;
        validate_unique(installed.iter().map(|manifest| manifest.id))?;
        Ok(Self { offers, installed })
    }

    /// Updates lists a strictly newer service-supplied offer for an installed
    /// entry, including temporarily unavailable offers with their exact status.
    /// Search folds ASCII case, preserves non-ASCII spelling and matches ID,
    /// displayed title or publisher. Category uses exact manifest identifiers.
    pub fn browse<const CAPACITY: usize>(
        &self,
        filter: Filter<'_>,
    ) -> Result<Results<'a, CAPACITY>, Error> {
        self.browse_matching(filter, None)
    }

    /// Browsing and the application details page use the same translation.
    /// Missing translations use the manifest's default title and description.
    /// Search and sort use Unicode lowercase, with deterministic ID tie breaks.
    pub fn browse_localized<const CAPACITY: usize>(
        &self,
        filter: Filter<'_>,
        language: Language,
    ) -> Result<Results<'a, CAPACITY>, Error> {
        self.browse_matching(filter, Some(language))
    }

    fn browse_matching<const CAPACITY: usize>(
        &self,
        filter: Filter<'_>,
        language: Option<Language>,
    ) -> Result<Results<'a, CAPACITY>, Error> {
        if filter.query.len() > MAX_QUERY_BYTES || filter.query.chars().any(char::is_control) {
            return Err(Error::Query);
        }
        if filter
            .category
            .is_some_and(|category| !identifier(category))
        {
            return Err(Error::Category);
        }
        let mut result = Results {
            rows: [None; CAPACITY],
            count: 0,
        };
        let query = filter.query.trim();
        match filter.section {
            Section::Catalog => {
                for &offer in self.offers {
                    if matches(offer.manifest, query, filter.category, language) {
                        let installed_version = self
                            .installed
                            .iter()
                            .find(|manifest| manifest.id == offer.manifest.id)
                            .map(|manifest| manifest.version);
                        result.push(Row {
                            manifest: offer.manifest,
                            installed_version,
                            candidate: Some(candidate(offer)),
                        })?;
                    }
                }
            }
            Section::Installed | Section::Updates => {
                for &installed in self.installed {
                    let offer = self
                        .offers
                        .iter()
                        .copied()
                        .find(|offer| offer.manifest.id == installed.id);
                    let displayed = if filter.section == Section::Updates {
                        let Some(newer) =
                            offer.filter(|offer| offer.manifest.version > installed.version)
                        else {
                            continue;
                        };
                        newer.manifest
                    } else {
                        installed
                    };
                    if matches(displayed, query, filter.category, language) {
                        result.push(Row {
                            manifest: displayed,
                            installed_version: Some(installed.version),
                            candidate: offer.map(candidate),
                        })?;
                    }
                }
            }
        }
        result.rows[..result.count].sort_unstable_by(|lhs, rhs| {
            let lhs = lhs.expect("populated browse row").manifest;
            let rhs = rhs.expect("populated browse row").manifest;
            let primary = match filter.sort {
                Sort::Name => match language {
                    Some(language) => lowercase(display_text(lhs, language).0)
                        .cmp(lowercase(display_text(rhs, language).0)),
                    None => title_order(lhs.title, rhs.title),
                },
                Sort::PackageId => Ordering::Equal,
            };
            primary.then_with(|| lhs.id.cmp(rhs.id))
        });
        Ok(result)
    }
}

fn validate_unique<'a>(ids: impl Iterator<Item = &'a str> + Clone) -> Result<(), Error> {
    for (index, id) in ids.clone().enumerate() {
        if ids.clone().take(index).any(|previous| previous == id) {
            return Err(Error::DuplicatePackage);
        }
    }
    Ok(())
}

fn candidate(offer: Offer<'_>) -> Candidate {
    Candidate {
        version: offer.manifest.version,
        availability: offer.availability,
    }
}

fn display_text<'a>(manifest: &Manifest<'a>, language: Language) -> (&'a str, &'a str) {
    manifest
        .localized()
        .find(|item| item.locale == language.code())
        .map_or((manifest.title, manifest.description), |item| {
            (item.title, item.description)
        })
}

fn matches(
    manifest: &Manifest<'_>,
    query: &str,
    category: Option<&str>,
    language: Option<Language>,
) -> bool {
    category.is_none_or(|category| manifest.category == category)
        && (query.is_empty()
            || match language {
                Some(language) => {
                    let (title, description) = display_text(manifest, language);
                    [manifest.id, title, description, manifest.publisher]
                        .into_iter()
                        .any(|field| contains_lowercase(field, query))
                }
                None => [manifest.id, manifest.title, manifest.publisher]
                    .into_iter()
                    .any(|field| {
                        field
                            .as_bytes()
                            .windows(query.len())
                            .any(|item| item.eq_ignore_ascii_case(query.as_bytes()))
                    }),
            })
}

fn lowercase(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().flat_map(char::to_lowercase)
}

fn contains_lowercase(field: &str, query: &str) -> bool {
    field.char_indices().any(|(offset, _)| {
        let mut suffix = lowercase(&field[offset..]);
        lowercase(query).all(|character| suffix.next() == Some(character))
    })
}

fn title_order(lhs: &str, rhs: &str) -> Ordering {
    lhs.bytes()
        .map(|byte| byte.to_ascii_lowercase())
        .cmp(rhs.bytes().map(|byte| byte.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests;
