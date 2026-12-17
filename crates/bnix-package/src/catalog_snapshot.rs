//! Bind package decisions to their original catalogue and installed snapshot.

use crate::{
    Dependency, Manifest, Version,
    installed_graph::{self, Target},
    resolver::{self, Action},
    update::{self, Channel, Coverage, Environment},
};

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
    coverage_channel: Option<Channel>,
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
            coverage_channel: None,
        })
    }

    pub(crate) fn for_index(
        manifests: &'a [Manifest<'a>],
        channels: &'a [Channel],
        coverage: Coverage,
        coverage_channel: Channel,
    ) -> Result<Self, Error<'a>> {
        let mut snapshot = Self::new(manifests, channels, coverage)?;
        snapshot.coverage_channel = Some(coverage_channel);
        Ok(snapshot)
    }

    pub(crate) const fn index_channel(&self) -> Option<Channel> {
        self.coverage_channel
    }

    /// Use a complete authenticated installed snapshot for one installation scope.
    pub fn session<'s>(
        &'s self,
        installed: &'s [Manifest<'s>],
        target: Target,
        channel: Channel,
    ) -> Result<Session<'s>, Error<'s>> {
        if self
            .coverage_channel
            .is_some_and(|pinned| pinned != channel)
        {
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
    pub fn select(&self, id: &str) -> Result<Selection<'_>, Error<'_>> {
        let index = self
            .installed
            .binary_search_by_key(&id, |manifest| manifest.id)
            .map_err(|_| Error::UnknownInstalled)?;
        let installed = identity(&self.installed[index]);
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
