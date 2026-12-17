//! Offline validation of the full package graph after applying a resolver plan.

use crate::{
    Architecture, Manifest, Scope, Version,
    resolver::{Action, Plan},
};

const MAX_PACKAGES: usize = 128;
const MAX_PATHS: usize = 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Target {
    pub scope: Scope,
    pub architecture: Architecture,
    pub os: Version,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error<'a> {
    PackageLimit,
    PathLimit,
    SnapshotOrder,
    WrongTarget {
        package: &'a str,
    },
    Plan,
    ChangedKeep {
        package: &'a str,
    },
    Missing {
        consumer: &'a str,
        dependency: &'a str,
    },
    Version {
        consumer: &'a str,
        dependency: &'a str,
        required: Version,
        found: Version,
    },
    Cycle,
    PathCollision {
        path: &'a str,
        first: &'a str,
        second: &'a str,
    },
}

/// Validate one closed installation scope. Supply complete authenticated installed
/// manifests sorted by unique ID and the same catalogue used to produce the plan.
/// Keep steps retain the installed metadata; upgrades replace only their own ID.
pub fn validate<'a>(
    catalog: &'a [Manifest<'a>],
    plan: &Plan,
    installed: &'a [Manifest<'a>],
    target: Target,
) -> Result<(), Error<'a>> {
    if catalog.len() > MAX_PACKAGES || installed.len() > MAX_PACKAGES {
        return Err(Error::PackageLimit);
    }
    if !installed.windows(2).all(|pair| pair[0].id < pair[1].id) {
        return Err(Error::SnapshotOrder);
    }

    let mut final_packages = [None; MAX_PACKAGES];
    let mut count = installed.len();
    for (entry, manifest) in final_packages.iter_mut().zip(installed) {
        *entry = Some(manifest);
    }
    let mut selected = [false; MAX_PACKAGES];
    for step in plan.steps() {
        let planned = catalog.get(step.catalog_index).ok_or(Error::Plan)?;
        check_target(planned, target)?;
        let existing = search(&final_packages[..count], planned.id);
        if let Some(index) = existing {
            if selected[index] {
                return Err(Error::Plan);
            }
            selected[index] = true;
            let current = final_packages[index].expect("occupied manifest slot");
            match step.action {
                Action::Keep if current.version == planned.version => {
                    if current.scope != planned.scope
                        || current.architecture != planned.architecture
                        || current.min_os != planned.min_os
                        || current.kind != planned.kind
                        || current.entry != planned.entry
                        || current.icon != planned.icon
                        || !current.dependencies().eq(planned.dependencies())
                        || !current.files().eq(planned.files())
                    {
                        return Err(Error::ChangedKeep {
                            package: current.id,
                        });
                    }
                }
                Action::Upgrade if index < installed.len() && current.version < planned.version => {
                    check_scope(current, target)?;
                    final_packages[index] = Some(planned);
                }
                _ => return Err(Error::Plan),
            }
        } else if step.action == Action::Install {
            *final_packages.get_mut(count).ok_or(Error::PackageLimit)? = Some(planned);
            selected[count] = true;
            count += 1;
        } else {
            return Err(Error::Plan);
        }
    }

    let manifests = &mut final_packages[..count];
    manifests.sort_unstable_by_key(|entry| entry.expect("occupied manifest slot").id);
    for manifest in manifests.iter().flatten() {
        check_target(manifest, target)?;
    }
    check_dependencies(manifests)?;
    check_paths(manifests)
}

fn search(manifests: &[Option<&Manifest<'_>>], id: &str) -> Option<usize> {
    manifests
        .iter()
        .position(|entry| entry.is_some_and(|manifest| manifest.id == id))
}

fn check_scope<'a>(manifest: &Manifest<'a>, target: Target) -> Result<(), Error<'a>> {
    if manifest.scope != target.scope || manifest.architecture != target.architecture {
        return Err(Error::WrongTarget {
            package: manifest.id,
        });
    }
    Ok(())
}

fn check_target<'a>(manifest: &Manifest<'a>, target: Target) -> Result<(), Error<'a>> {
    check_scope(manifest, target)?;
    if manifest.min_os > target.os {
        return Err(Error::WrongTarget {
            package: manifest.id,
        });
    }
    Ok(())
}

fn check_dependencies<'a>(manifests: &[Option<&Manifest<'a>>]) -> Result<(), Error<'a>> {
    let mut pending = [0_u128; MAX_PACKAGES];
    for (index, consumer) in manifests.iter().flatten().enumerate() {
        for dependency in consumer.dependencies() {
            let provider = manifests
                .binary_search_by_key(&dependency.id, |entry| {
                    entry.expect("occupied manifest slot").id
                })
                .map_err(|_| Error::Missing {
                    consumer: consumer.id,
                    dependency: dependency.id,
                })?;
            let found = manifests[provider].expect("occupied manifest slot").version;
            if found != dependency.version {
                return Err(Error::Version {
                    consumer: consumer.id,
                    dependency: dependency.id,
                    required: dependency.version,
                    found,
                });
            }
            pending[index] |= 1_u128 << provider;
        }
    }

    let mut remaining = match manifests.len() {
        MAX_PACKAGES => u128::MAX,
        count => (1_u128 << count) - 1,
    };
    while remaining != 0 {
        let source = pending[..manifests.len()]
            .iter()
            .enumerate()
            .position(|(index, &deps)| remaining & (1_u128 << index) != 0 && deps == 0)
            .ok_or(Error::Cycle)?;
        let clear = !(1_u128 << source);
        remaining &= clear;
        for dependencies in &mut pending[..manifests.len()] {
            *dependencies &= clear;
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Owner<'a> {
    path: &'a str,
    package: &'a str,
}

fn check_paths<'a>(manifests: &[Option<&Manifest<'a>>]) -> Result<(), Error<'a>> {
    let mut owners = [Owner {
        path: "",
        package: "",
    }; MAX_PATHS];
    let mut count = 0;
    for manifest in manifests.iter().flatten() {
        for file in manifest.files() {
            *owners.get_mut(count).ok_or(Error::PathLimit)? = Owner {
                path: file.path,
                package: manifest.id,
            };
            count += 1;
        }
    }
    let owners = &mut owners[..count];
    owners.sort_unstable_by_key(|owner| (owner.path, owner.package));
    for pair in owners.windows(2) {
        if pair[0].path == pair[1].path {
            return Err(collision(pair[0], pair[1]));
        }
    }
    for &child in owners.iter() {
        for (separator, _) in child.path.match_indices('/') {
            let prefix = &child.path[..separator];
            if let Ok(index) = owners.binary_search_by_key(&prefix, |owner| owner.path) {
                return Err(collision(owners[index], child));
            }
        }
    }
    Ok(())
}

fn collision<'a>(first: Owner<'a>, second: Owner<'a>) -> Error<'a> {
    Error::PathCollision {
        path: first.path,
        first: first.package,
        second: second.package,
    }
}

#[cfg(test)]
mod tests;
