//! Offline selection and planning over a caller-authenticated update catalogue.

use crate::{Architecture, Dependency, Manifest, Version, identifier, resolver};

const MAX_RELEASES: usize = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq, PartialOrd, Ord)]
pub enum Channel {
    Stable,
    Beta,
    Development,
}

/// Completeness of the caller's authenticated catalogue for the requested
/// update channel. Unavailable or incomplete evidence cannot establish Current.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Coverage {
    Partial,
    Complete,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Environment {
    pub channel: Channel,
    /// None means the target architecture is unsupported by this format.
    pub architecture: Option<Architecture>,
    pub os: Version,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Candidate<'a> {
    id: &'a str,
    from: Version,
    to: Version,
    index: usize,
}

impl Candidate<'_> {
    pub fn version(self) -> Version {
        self.to
    }

    pub fn catalog_index(self) -> usize {
        self.index
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Selection<'a> {
    Available(Candidate<'a>),
    Current,
    Ahead,
    Blocked,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    CatalogLimit,
    CatalogShape,
    CatalogOrder,
    InvalidPackage,
    StaleSelection,
    InstalledSnapshot,
    DisallowedDependency { catalog_index: usize },
    Dependencies(resolver::Error),
}

pub struct Catalog<'a, 'm> {
    manifests: &'a [Manifest<'m>],
    channels: &'a [Channel],
    coverage: Coverage,
}

#[derive(Clone, Copy)]
pub(crate) struct AdmittedRelease {
    pub(crate) index: usize,
    pub(crate) compatible: bool,
}

#[derive(Debug)]
pub struct UpdatePlan<'a> {
    pub candidate: Candidate<'a>,
    pub dependencies: resolver::Plan,
}

impl<'a, 'm> Catalog<'a, 'm> {
    /// The caller must authenticate the original manifests, the channel at
    /// each corresponding index, and the completeness statement as a single
    /// catalogue snapshot. This constructor checks bounded shape and order.
    pub fn new(
        manifests: &'a [Manifest<'m>],
        channels: &'a [Channel],
        coverage: Coverage,
    ) -> Result<Self, Error> {
        if manifests.len() > MAX_RELEASES {
            return Err(Error::CatalogLimit);
        }
        if manifests.len() != channels.len() {
            return Err(Error::CatalogShape);
        }
        if !manifests
            .windows(2)
            .all(|pair| (pair[0].id, pair[0].version) < (pair[1].id, pair[1].version))
        {
            return Err(Error::CatalogOrder);
        }
        Ok(Self {
            manifests,
            channels,
            coverage,
        })
    }

    pub fn select(
        &self,
        installed: Dependency<'_>,
        environment: Environment,
    ) -> Result<Selection<'m>, Error> {
        let mut newer_blocked = false;
        let mut exact = false;
        let mut older = false;
        for AdmittedRelease { index, compatible } in
            self.admitted_releases(installed.id, environment)?
        {
            let manifest = &self.manifests[index];
            if manifest.version > installed.version {
                if compatible {
                    return Ok(Selection::Available(Candidate {
                        id: manifest.id,
                        from: installed.version,
                        to: manifest.version,
                        index,
                    }));
                }
                newer_blocked = true;
            } else if compatible {
                exact |= manifest.version == installed.version;
                older |= manifest.version < installed.version;
            }
        }
        if newer_blocked {
            Ok(Selection::Blocked)
        } else if self.coverage == Coverage::Partial {
            Ok(Selection::Unknown)
        } else if exact {
            Ok(Selection::Current)
        } else if older {
            Ok(Selection::Ahead)
        } else {
            Ok(Selection::Unknown)
        }
    }

    pub(crate) fn browse_release(
        &self,
        id: &str,
        environment: Environment,
    ) -> Result<Option<AdmittedRelease>, Error> {
        let mut releases = self.admitted_releases(id, environment)?;
        let Some(newest) = releases.next() else {
            return Ok(None);
        };
        if newest.compatible {
            return Ok(Some(newest));
        }
        Ok(releases.find(|release| release.compatible).or(Some(newest)))
    }

    /// Revalidate the selection and installed root, then resolve one offline
    /// dependency plan. Dependencies must follow the same channel and target
    /// policy as the requested update. No update is downloaded or applied.
    pub fn plan_update(
        &self,
        candidate: Candidate<'m>,
        environment: Environment,
        installed: &[Dependency<'_>],
    ) -> Result<UpdatePlan<'m>, Error> {
        let previous = Dependency {
            id: candidate.id,
            version: candidate.from,
        };
        if installed.len() > MAX_RELEASES || !installed.contains(&previous) {
            return Err(Error::InstalledSnapshot);
        }
        if self.select(previous, environment)? != Selection::Available(candidate) {
            return Err(Error::StaleSelection);
        }
        let requested = Dependency {
            id: candidate.id,
            version: candidate.to,
        };
        let dependencies = resolver::plan(self.manifests, &[requested], installed, environment.os)
            .map_err(Error::Dependencies)?;
        for step in dependencies.steps() {
            let index = step.catalog_index;
            if !self.is_compatible(index, environment) {
                return Err(Error::DisallowedDependency {
                    catalog_index: index,
                });
            }
        }
        Ok(UpdatePlan {
            candidate,
            dependencies,
        })
    }

    pub(crate) fn is_compatible(&self, index: usize, environment: Environment) -> bool {
        self.admission(index, environment)
            .is_some_and(|release| release.compatible)
    }

    fn admitted_releases(
        &self,
        id: &str,
        environment: Environment,
    ) -> Result<impl Iterator<Item = AdmittedRelease> + '_, Error> {
        if !identifier(id) {
            return Err(Error::InvalidPackage);
        }
        let start = self.manifests.partition_point(|manifest| manifest.id < id);
        let end = self.manifests.partition_point(|manifest| manifest.id <= id);
        Ok((start..end)
            .rev()
            .filter_map(move |index| self.admission(index, environment)))
    }

    fn admission(&self, index: usize, environment: Environment) -> Option<AdmittedRelease> {
        if self.channels[index] > environment.channel {
            return None;
        }
        let manifest = &self.manifests[index];
        Some(AdmittedRelease {
            index,
            compatible: environment.architecture == Some(manifest.architecture)
                && manifest.min_os <= environment.os,
        })
    }
}

#[cfg(test)]
mod tests;
