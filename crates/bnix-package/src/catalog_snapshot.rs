//! Bind package decisions to their original catalogue and installed snapshot.

use crate::{
    Dependency, Manifest, Version,
    archive::{self, Archive},
    installed_graph::{self, Target},
    payload::{self, StagedFile, VerifiedPayload},
    resolver::{self, Action},
    store,
    update::{self, Channel, Coverage, Environment},
};

mod planned_payload;
pub use planned_payload::{
    MAX_PLAN_ARCHIVE_BYTES, MAX_PLAN_ARCHIVES, MAX_PLAN_PAYLOAD_FILES, PlanArchiveError, PlanFile,
    VerifiedPlan,
};

mod staging;
pub use staging::{StagingBudget, StagingError, StagingFit};

const MAX_INSTALLED: usize = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error<'a> {
    Update(update::Error),
    Resolve(resolver::Error),
    Graph(installed_graph::Error<'a>),
    InstalledLimit,
    InstalledOrder,
    UnknownInstalled,
    WrongScope { id: &'a str },
    WrongCoverageChannel,
    DisallowedChannel { id: &'a str },
}

pub struct Snapshot<'a> {
    manifests: &'a [Manifest<'a>],
    channels: &'a [Channel],
    updates: update::Catalog<'a, 'a>,
    index: Option<IndexedSource<'a>>,
}

struct IndexedSource<'a> {
    coverage_channel: Channel,
    coverage: Coverage,
    original: &'a [&'a [u8]],
}

impl<'a> Snapshot<'a> {
    /// The provider authenticates the manifests, channels, and coverage
    /// statement together before passing them to this constructor.
    pub fn new(
        manifests: &'a [Manifest<'a>],
        channels: &'a [Channel],
        coverage: Coverage,
    ) -> Result<Self, Error<'a>> {
        let updates = update::Catalog::new(manifests, channels, coverage).map_err(Error::Update)?;
        Ok(Self {
            manifests,
            channels,
            updates,
            index: None,
        })
    }

    pub(crate) fn for_index(
        manifests: &'a [Manifest<'a>],
        original: &'a [&'a [u8]],
        channels: &'a [Channel],
        coverage: Coverage,
        coverage_channel: Channel,
    ) -> Result<Self, Error<'a>> {
        if manifests.len() != original.len() {
            return Err(Error::Update(update::Error::CatalogShape));
        }
        let mut snapshot = Self::new(manifests, channels, coverage)?;
        snapshot.index = Some(IndexedSource {
            coverage_channel,
            coverage,
            original,
        });
        Ok(snapshot)
    }

    pub(crate) const fn index_channel(&self) -> Option<Channel> {
        match &self.index {
            Some(index) => Some(index.coverage_channel),
            None => None,
        }
    }

    /// Use a complete authenticated installed snapshot for one installation scope.
    pub fn session<'s>(
        &'s self,
        installed: &'s [Manifest<'s>],
        target: Target,
        channel: Channel,
    ) -> Result<Session<'s>, Error<'s>> {
        if self.index_channel().is_some_and(|pinned| pinned != channel) {
            return Err(Error::WrongCoverageChannel);
        }
        if installed.len() > MAX_INSTALLED {
            return Err(Error::InstalledLimit);
        }
        if !installed.windows(2).all(|pair| pair[0].id < pair[1].id) {
            return Err(Error::InstalledOrder);
        }
        for manifest in installed.iter().chain(self.manifests) {
            if manifest.scope != target.scope || manifest.architecture != target.architecture {
                return Err(Error::WrongScope { id: manifest.id });
            }
        }

        Ok(Session {
            snapshot: self,
            installed,
            target,
            channel,
        })
    }
}

pub struct Session<'a> {
    snapshot: &'a Snapshot<'a>,
    installed: &'a [Manifest<'a>],
    target: Target,
    channel: Channel,
}

pub enum Selection<'a> {
    Available(Available<'a>),
    Current,
    Ahead,
    Blocked,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArchiveError<'a> {
    NoAuthenticatedIndex,
    UnknownRelease,
    IneligibleRelease,
    ManifestMismatch,
    Scratch(archive::Error),
    Payload(payload::Error<'a>),
}

/// Browsable catalogue evidence for a package ID in this installation scope.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BrowseOffer<'a> {
    pub installed_version: Option<Version>,
    pub release: BrowseRelease<'a>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BrowseRelease<'a> {
    Available {
        manifest: &'a Manifest<'a>,
        channel: Channel,
    },
    Incompatible {
        manifest: &'a Manifest<'a>,
        channel: Channel,
    },
    /// The supplied catalogue has no release in an admitted channel for this ID.
    Absent,
}

impl<'a> BrowseRelease<'a> {
    /// Project the borrowed display metadata into an existing Store browse row.
    pub fn store_offer(self) -> Option<store::Offer<'a>> {
        let (manifest, availability) = match self {
            Self::Available { manifest, .. } => (manifest, store::Availability::Available),
            Self::Incompatible { manifest, .. } => (manifest, store::Availability::Incompatible),
            Self::Absent => return None,
        };
        Some(store::Offer {
            manifest,
            availability,
        })
    }
}

pub struct Available<'a> {
    session: &'a Session<'a>,
    candidate: update::Candidate<'a>,
}

impl<'a> Available<'a> {
    pub fn release(&self) -> &'a Manifest<'a> {
        &self.session.snapshot.manifests[self.candidate.catalog_index()]
    }

    pub fn plan(self) -> Result<BoundPlan<'a>, Error<'a>> {
        let plan = self
            .session
            .snapshot
            .updates
            .plan_update(
                self.candidate,
                self.session.environment(),
                &self.session.identities()[..self.session.installed.len()],
            )
            .map_err(Error::Update)?;
        self.session.validate(plan.dependencies)
    }
}

impl<'a> Session<'a> {
    /// Check an archive against the exact original manifest of an explicitly
    /// requested catalogue release, then verify every staged payload. This
    /// verifies content without granting installation or upgrade authority.
    pub fn verify_archive<'session, 'data: 'session>(
        &'session self,
        release: Dependency<'_>,
        archive: &'session Archive<'data>,
        scratch: &'session mut [StagedFile<'data>],
        sha256: impl FnMut(&[u8]) -> [u8; 32],
    ) -> Result<VerifiedPayload<'session>, ArchiveError<'data>> {
        let source = self
            .snapshot
            .index
            .as_ref()
            .ok_or(ArchiveError::NoAuthenticatedIndex)?;
        let index = self
            .snapshot
            .manifests
            .binary_search_by(|manifest| {
                (manifest.id, manifest.version).cmp(&(release.id, release.version))
            })
            .map_err(|_| ArchiveError::UnknownRelease)?;
        if !self
            .snapshot
            .updates
            .is_compatible(index, self.environment())
        {
            return Err(ArchiveError::IneligibleRelease);
        }
        if archive.original_manifest() != source.original[index] {
            return Err(ArchiveError::ManifestMismatch);
        }
        let staged = archive.stage(scratch).map_err(ArchiveError::Scratch)?;
        payload::verify(archive.manifest(), staged, sha256).map_err(ArchiveError::Payload)
    }

    /// Prefer the newest compatible release among admitted channels. If only
    /// incompatible versions are admitted, report the newest for display.
    /// A display offer may be older than the installed version. Installation
    /// and upgrade planning remain subject to the resolver and installed graph.
    pub fn browse_offer(&self, id: &str) -> Result<BrowseOffer<'_>, Error<'_>> {
        let admitted = self
            .snapshot
            .updates
            .browse_release(id, self.environment())
            .map_err(Error::Update)?;
        let release = if let Some(admitted) = admitted {
            let manifest = &self.snapshot.manifests[admitted.index];
            let channel = self.snapshot.channels[admitted.index];
            if admitted.compatible {
                BrowseRelease::Available { manifest, channel }
            } else {
                BrowseRelease::Incompatible { manifest, channel }
            }
        } else {
            BrowseRelease::Absent
        };
        Ok(BrowseOffer {
            installed_version: self.installed_manifest(id).map(|manifest| manifest.version),
            release,
        })
    }

    pub fn select(&self, id: &str) -> Result<Selection<'_>, Error<'_>> {
        let installed = identity(self.installed_manifest(id).ok_or(Error::UnknownInstalled)?);
        match self
            .snapshot
            .updates
            .select(installed, self.environment())
            .map_err(Error::Update)?
        {
            update::Selection::Available(candidate) => Ok(Selection::Available(Available {
                session: self,
                candidate,
            })),
            update::Selection::Current => Ok(Selection::Current),
            update::Selection::Ahead => Ok(Selection::Ahead),
            update::Selection::Blocked => Ok(Selection::Blocked),
            update::Selection::Unknown => Ok(Selection::Unknown),
        }
    }

    fn installed_manifest(&self, id: &str) -> Option<&Manifest<'a>> {
        let index = self
            .installed
            .binary_search_by_key(&id, |manifest| manifest.id)
            .ok()?;
        Some(&self.installed[index])
    }

    pub fn plan(&self, roots: &[Dependency<'_>]) -> Result<BoundPlan<'_>, Error<'_>> {
        let plan = resolver::plan(
            self.snapshot.manifests,
            roots,
            &self.identities()[..self.installed.len()],
            self.target.os,
        )
        .map_err(Error::Resolve)?;
        self.validate(plan)
    }

    fn environment(&self) -> Environment {
        Environment {
            channel: self.channel,
            architecture: Some(self.target.architecture),
            os: self.target.os,
        }
    }

    fn identities(&self) -> [Dependency<'a>; MAX_INSTALLED] {
        let mut identities = [Dependency {
            id: "",
            version: Version(0, 0, 0),
        }; MAX_INSTALLED];
        for (entry, manifest) in identities.iter_mut().zip(self.installed) {
            *entry = identity(manifest);
        }
        identities
    }

    fn validate(&self, plan: resolver::Plan) -> Result<BoundPlan<'_>, Error<'_>> {
        for step in plan.steps() {
            if self.snapshot.channels[step.catalog_index] > self.channel {
                return Err(Error::DisallowedChannel {
                    id: self.snapshot.manifests[step.catalog_index].id,
                });
            }
        }
        installed_graph::validate(self.snapshot.manifests, &plan, self.installed, self.target)
            .map_err(Error::Graph)?;
        Ok(BoundPlan {
            session: self,
            plan,
        })
    }
}

fn identity<'a>(manifest: &Manifest<'a>) -> Dependency<'a> {
    Dependency {
        id: manifest.id,
        version: manifest.version,
    }
}

/// A validated metadata plan that resolves entries through its original session.
pub struct BoundPlan<'a> {
    session: &'a Session<'a>,
    plan: resolver::Plan,
}

pub struct Step<'a> {
    pub action: Action,
    pub release: &'a Manifest<'a>,
    pub channel: Channel,
}

impl<'a> BoundPlan<'a> {
    pub fn steps(&self) -> impl Iterator<Item = Step<'a>> + '_ {
        self.plan.steps().iter().map(|step| Step {
            action: step.action,
            release: &self.session.snapshot.manifests[step.catalog_index],
            channel: self.session.snapshot.channels[step.catalog_index],
        })
    }

    pub fn installed(&self) -> &'a [Manifest<'a>] {
        self.session.installed
    }

    pub fn target(&self) -> Target {
        self.session.target
    }
}

#[cfg(test)]
mod tests;
