//! Bounded visible directory ordering shared by Files list and tile views.

use core::cmp::Ordering;
use core::num::NonZeroU64;

use crate::actions::{Entry, Identity};

pub const MAX_ENTRIES: usize = 256;
pub const MAX_QUERY_BYTES: usize = 96;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Directory,
    File,
    Other,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ListedEntry {
    pub entry: Entry,
    pub kind: Kind,
    /// The directory service reports whether its policy marks this entry hidden.
    pub hidden: bool,
    pub size_bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sort {
    Name,
    Size,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Filter<'a> {
    pub query: &'a str,
    pub show_hidden: bool,
    pub kind: Option<Kind>,
    pub directories_first: bool,
    pub sort: Sort,
}

impl Default for Filter<'_> {
    fn default() -> Self {
        Self {
            query: "",
            show_hidden: false,
            kind: None,
            directories_first: true,
            sort: Sort::Name,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    EntryLimit,
    WrongDirectory,
    DuplicateEntry,
    DuplicateName,
    Query,
    ResultCapacity,
}

/// A complete, bounded directory snapshot supplied by the caller's service.
pub struct DirectorySnapshot<'a> {
    entries: &'a [ListedEntry],
}

impl<'a> DirectorySnapshot<'a> {
    pub fn new(directory: NonZeroU64, entries: &'a [ListedEntry]) -> Result<Self, Error> {
        if entries.len() > MAX_ENTRIES {
            return Err(Error::EntryLimit);
        }
        for (index, listed) in entries.iter().enumerate() {
            if listed.entry.identity.directory != directory {
                return Err(Error::WrongDirectory);
            }
            for prior in &entries[..index] {
                if prior.entry.identity.entry == listed.entry.identity.entry {
                    return Err(Error::DuplicateEntry);
                }
                if prior.entry.name == listed.entry.name {
                    return Err(Error::DuplicateName);
                }
            }
        }
        Ok(Self { entries })
    }

    /// Select and sort borrowed entries. Query and name ordering use Unicode
    /// lowercase conversion. Spelling and normalization remain untouched.
    /// Size order places unknown sizes after reported sizes.
    pub fn browse<const CAPACITY: usize>(
        &self,
        filter: Filter<'_>,
    ) -> Result<Listing<'a, CAPACITY>, Error> {
        if filter.query.len() > MAX_QUERY_BYTES || filter.query.chars().any(char::is_control) {
            return Err(Error::Query);
        }
        let query = filter.query.trim();
        let mut listing = Listing {
            entries: [None; CAPACITY],
            count: 0,
        };
        for listed in self.entries {
            if (!filter.show_hidden && listed.hidden)
                || filter.kind.is_some_and(|kind| listed.kind != kind)
                || !contains_lowercase(listed.entry.name.as_str(), query)
            {
                continue;
            }
            let slot = listing
                .entries
                .get_mut(listing.count)
                .ok_or(Error::ResultCapacity)?;
            *slot = Some(listed);
            listing.count += 1;
        }
        listing.entries[..listing.count].sort_unstable_by(|lhs, rhs| {
            compare(
                lhs.expect("populated listing"),
                rhs.expect("populated listing"),
                filter,
            )
        });
        Ok(listing)
    }
}

pub struct Listing<'a, const CAPACITY: usize> {
    entries: [Option<&'a ListedEntry>; CAPACITY],
    count: usize,
}

impl<'a, const CAPACITY: usize> Listing<'a, CAPACITY> {
    pub fn entries(&self) -> impl ExactSizeIterator<Item = &'a ListedEntry> + '_ {
        self.entries[..self.count]
            .iter()
            .map(|entry| entry.expect("populated listing"))
    }

    /// Recover a selection position after filtering or sorting. A reused
    /// entry with a different generation is a different identity.
    pub fn index_of(&self, identity: Identity) -> Option<usize> {
        self.entries()
            .position(|listed| listed.entry.identity == identity)
    }
}

fn contains_lowercase(name: &str, query: &str) -> bool {
    query.is_empty()
        || name.char_indices().any(|(index, _)| {
            let mut tail = name[index..].chars().flat_map(char::to_lowercase);
            query
                .chars()
                .flat_map(char::to_lowercase)
                .all(|wanted| tail.next() == Some(wanted))
        })
}

fn compare(lhs: &ListedEntry, rhs: &ListedEntry, filter: Filter<'_>) -> Ordering {
    let group = if filter.directories_first {
        (rhs.kind == Kind::Directory).cmp(&(lhs.kind == Kind::Directory))
    } else {
        Ordering::Equal
    };
    group
        .then_with(|| match filter.sort {
            Sort::Name => Ordering::Equal,
            Sort::Size => rhs.size_bytes.cmp(&lhs.size_bytes),
        })
        .then_with(|| {
            let lhs = lhs.entry.name.as_str();
            let rhs = rhs.entry.name.as_str();
            lhs.chars()
                .flat_map(char::to_lowercase)
                .cmp(rhs.chars().flat_map(char::to_lowercase))
                .then_with(|| lhs.cmp(rhs))
        })
}

#[cfg(test)]
mod tests;
