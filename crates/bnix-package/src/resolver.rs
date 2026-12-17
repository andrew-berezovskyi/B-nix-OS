//! Deterministic planning over caller-authenticated manifest metadata.

use crate::{Dependency, Manifest, Version, identifier};

const MAX_CATALOG: usize = 128;
const MAX_ROOTS: usize = 32;
const MAX_DEPTH: usize = 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Limit,
    Order,
    Missing { catalog_parent: Option<usize> },
    Conflict,
    Cycle,
    Downgrade,
    MinimumOs,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Install,
    Keep,
    Upgrade,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Step {
    pub catalog_index: usize,
    pub action: Action,
}

#[derive(Debug)]
pub struct Plan {
    steps: [Step; MAX_CATALOG],
    len: usize,
}

impl Plan {
    pub fn steps(&self) -> &[Step] {
        &self.steps[..self.len]
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum State {
    Unvisited,
    Visiting,
    Done,
}

/// Select exactly one version per ID. Inputs must be ordered by (ID, version)
/// for the catalog and by unique ID for requests and the installed snapshot.
/// Each output step follows the steps for all of its dependencies.
pub fn plan(
    catalog: &[Manifest<'_>],
    roots: &[Dependency<'_>],
    installed: &[Dependency<'_>],
    os: Version,
) -> Result<Plan, Error> {
    if catalog.len() > MAX_CATALOG || installed.len() > MAX_CATALOG || roots.len() > MAX_ROOTS {
        return Err(Error::Limit);
    }
    if !catalog
        .windows(2)
        .all(|pair| (pair[0].id, pair[0].version) < (pair[1].id, pair[1].version))
        || !ordered_ids(roots)
        || !ordered_ids(installed)
    {
        return Err(Error::Order);
    }
    let mut resolver = Resolver {
        catalog,
        installed,
        os,
        state: [State::Unvisited; MAX_CATALOG],
        result: Plan {
            steps: [Step {
                catalog_index: 0,
                action: Action::Keep,
            }; MAX_CATALOG],
            len: 0,
        },
    };
    for &request in roots {
        resolver.visit(request, None, 1)?;
    }
    Ok(resolver.result)
}

fn ordered_ids(values: &[Dependency<'_>]) -> bool {
    values.iter().all(|item| identifier(item.id))
        && values.windows(2).all(|pair| pair[0].id < pair[1].id)
}

struct Resolver<'a, 'm> {
    catalog: &'a [Manifest<'m>],
    installed: &'a [Dependency<'a>],
    os: Version,
    state: [State; MAX_CATALOG],
    result: Plan,
}

impl Resolver<'_, '_> {
    fn visit(
        &mut self,
        request: Dependency<'_>,
        parent: Option<usize>,
        depth: usize,
    ) -> Result<(), Error> {
        let index = self
            .catalog
            .binary_search_by_key(&(request.id, request.version), |manifest| {
                (manifest.id, manifest.version)
            })
            .map_err(|_| Error::Missing {
                catalog_parent: parent,
            })?;
        match self.state[index] {
            State::Visiting => return Err(Error::Cycle),
            State::Done => return Ok(()),
            State::Unvisited => {}
        }
        if depth > MAX_DEPTH {
            return Err(Error::Limit);
        }
        let start = self.catalog.partition_point(|item| item.id < request.id);
        let end = self.catalog.partition_point(|item| item.id <= request.id);
        if self.state[start..end]
            .iter()
            .any(|state| *state != State::Unvisited)
        {
            return Err(Error::Conflict);
        }
        let manifest = &self.catalog[index];
        if manifest.min_os > self.os {
            return Err(Error::MinimumOs);
        }
        let action = match self
            .installed
            .binary_search_by_key(&request.id, |item| item.id)
        {
            Ok(position) => match self.installed[position].version.cmp(&request.version) {
                core::cmp::Ordering::Less => Action::Upgrade,
                core::cmp::Ordering::Equal => Action::Keep,
                core::cmp::Ordering::Greater => return Err(Error::Downgrade),
            },
            Err(_) => Action::Install,
        };
        self.state[index] = State::Visiting;
        for dependency in manifest.dependencies() {
            self.visit(dependency, Some(index), depth + 1)?;
        }
        self.state[index] = State::Done;
        self.result.steps[self.result.len] = Step {
            catalog_index: index,
            action,
        };
        self.result.len += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
