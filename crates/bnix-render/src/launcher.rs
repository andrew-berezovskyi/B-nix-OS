//! Bounded launcher search over an authenticated shell's supplied catalog.

use core::num::{NonZeroU16, NonZeroU64};

pub const MAX_APPLICATIONS: usize = 64;
pub const MAX_NAME_BYTES: usize = 96;
pub const MAX_QUERY_BYTES: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AppId(NonZeroU64);

impl AppId {
    pub fn new(id: u64) -> Result<Self, Error> {
        NonZeroU64::new(id).map(Self).ok_or(Error::InvalidId)
    }

    pub const fn get(self) -> u64 {
        self.0.get()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CategoryId(NonZeroU16);

impl CategoryId {
    pub fn new(id: u16) -> Result<Self, Error> {
        NonZeroU16::new(id).map(Self).ok_or(Error::InvalidCategory)
    }
}

/// Stable identity and current localized display metadata supplied by the shell.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct App<'a> {
    pub id: AppId,
    pub name: &'a str,
    pub category: Option<CategoryId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidId,
    InvalidCategory,
    DuplicateId(AppId),
    InvalidName(AppId),
    Capacity,
    InvalidQuery,
    NotInResults,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Previous,
    Next,
}

/// A view over one validated catalog. Results preserve supplied catalog order.
/// Selection is an app ID, independent of the order of the current rows.
pub struct Launcher<'a> {
    catalog: &'a [App<'a>],
    query: [u8; MAX_QUERY_BYTES],
    query_len: usize,
    category: Option<CategoryId>,
    indexes: [usize; MAX_APPLICATIONS],
    count: usize,
    selected: Option<AppId>,
}

impl<'a> Launcher<'a> {
    pub fn new(catalog: &'a [App<'a>]) -> Result<Self, Error> {
        validate_catalog(catalog)?;
        let mut launcher = Self {
            catalog,
            query: [0; MAX_QUERY_BYTES],
            query_len: 0,
            category: None,
            indexes: [0; MAX_APPLICATIONS],
            count: 0,
            selected: None,
        };
        launcher.rebuild();
        Ok(launcher)
    }

    /// Adopt another real catalog. Invalid input does not replace the current view.
    pub fn reconcile(&mut self, catalog: &'a [App<'a>]) -> Result<(), Error> {
        validate_catalog(catalog)?;
        self.catalog = catalog;
        self.rebuild();
        Ok(())
    }

    pub fn set_query(&mut self, query: &str) -> Result<(), Error> {
        if query.len() > MAX_QUERY_BYTES || query.chars().any(char::is_control) {
            return Err(Error::InvalidQuery);
        }
        self.query[..query.len()].copy_from_slice(query.as_bytes());
        self.query_len = query.len();
        self.rebuild();
        Ok(())
    }

    pub fn set_category(&mut self, category: Option<CategoryId>) {
        self.category = category;
        self.rebuild();
    }

    pub fn query(&self) -> &str {
        core::str::from_utf8(&self.query[..self.query_len]).expect("query was copied from UTF-8")
    }

    pub fn results(&self) -> impl ExactSizeIterator<Item = &App<'a>> {
        self.indexes[..self.count]
            .iter()
            .map(|&index| &self.catalog[index])
    }

    pub const fn selected(&self) -> Option<AppId> {
        self.selected
    }

    pub fn select(&mut self, id: AppId) -> Result<(), Error> {
        if !self.results().any(|app| app.id == id) {
            return Err(Error::NotInResults);
        }
        self.selected = Some(id);
        Ok(())
    }

    /// Cycle over current visible results. Returns the resulting app ID only.
    pub fn step(&mut self, direction: Direction) -> Option<AppId> {
        let index = self
            .results()
            .position(|app| Some(app.id) == self.selected)?;
        let index = match direction {
            Direction::Previous => (index + self.count - 1) % self.count,
            Direction::Next => (index + 1) % self.count,
        };
        let id = self.catalog[self.indexes[index]].id;
        self.selected = Some(id);
        Some(id)
    }

    fn rebuild(&mut self) {
        let mut count = 0;
        for (index, app) in self.catalog.iter().enumerate() {
            if self
                .category
                .is_none_or(|category| app.category == Some(category))
                && contains_lowercase(app.name, self.query().trim())
            {
                self.indexes[count] = index;
                count += 1;
            }
        }
        self.count = count;
        let selected = self
            .selected
            .filter(|&id| self.results().any(|app| app.id == id))
            .or_else(|| self.results().next().map(|app| app.id));
        self.selected = selected;
    }
}

fn validate_catalog(catalog: &[App<'_>]) -> Result<(), Error> {
    if catalog.len() > MAX_APPLICATIONS {
        return Err(Error::Capacity);
    }
    for (index, app) in catalog.iter().enumerate() {
        if app.name.len() > MAX_NAME_BYTES
            || app.name.trim().is_empty()
            || app.name.chars().any(char::is_control)
        {
            return Err(Error::InvalidName(app.id));
        }
        if catalog[..index].iter().any(|other| other.id == app.id) {
            return Err(Error::DuplicateId(app.id));
        }
    }
    Ok(())
}

// Locale-independent Unicode lowercasing rather than byte-wise ASCII folding.
// No Unicode normalization or locale-specific collation is performed.
fn contains_lowercase(name: &str, query: &str) -> bool {
    query.is_empty()
        || name.char_indices().any(|(start, _)| {
            let mut suffix = name[start..].chars().flat_map(char::to_lowercase);
            query
                .chars()
                .flat_map(char::to_lowercase)
                .all(|letter| suffix.next() == Some(letter))
        })
}

#[cfg(test)]
mod tests;
