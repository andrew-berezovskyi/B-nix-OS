//! Exact immutable payloads for a fully verified bound dependency plan.

use crate::{
    Dependency, File,
    archive::{Archive, HEADER_BYTES},
    payload::StagedFile,
    resolver::Action,
    update::Coverage,
};

use super::{ArchiveError, BoundPlan};

pub const MAX_PLAN_ARCHIVES: usize = 16;
pub const MAX_PLAN_ARCHIVE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_PLAN_PAYLOAD_FILES: usize = 128;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlanArchiveError<'a> {
    NoAuthenticatedIndex,
    IncompleteCoverage,
    ArchiveLimit,
    ByteLimit,
    FileLimit,
    Order,
    Missing {
        package: &'a str,
    },
    Version {
        package: &'a str,
    },
    Unexpected,
    Archive {
        package: &'a str,
        error: ArchiveError<'a>,
    },
}

/// Borrows the bound plan and exact checked archive buffers. A service using
/// an active catalogue keeps this inside its guarded snapshot callback.
pub struct VerifiedPlan<'a> {
    plan: &'a BoundPlan<'a>,
    archives: &'a [Archive<'a>],
    order: [usize; MAX_PLAN_ARCHIVES],
}

pub struct PlanFile<'a> {
    pub release: Dependency<'a>,
    pub action: Action,
    pub file: File<'a>,
    bytes: &'a [u8],
}

impl<'a> PlanFile<'a> {
    pub const fn bytes(&self) -> &'a [u8] {
        self.bytes
    }
}

impl<'a> VerifiedPlan<'a> {
    pub const fn plan(&self) -> &'a BoundPlan<'a> {
        self.plan
    }

    /// Enumerates the original checked file bytes in dependency plan order.
    /// Keep steps have no archive payload.
    pub fn files(&self) -> impl Iterator<Item = PlanFile<'a>> + '_ {
        let archives = self.archives;
        self.plan
            .steps()
            .filter(|step| step.action != Action::Keep)
            .zip(self.order)
            .flat_map(move |(step, index)| {
                let archive = &archives[index];
                archive
                    .manifest()
                    .files()
                    .zip(archive.files())
                    .map(move |(file, staged)| PlanFile {
                        release: Dependency {
                            id: step.release.id,
                            version: step.release.version,
                        },
                        action: step.action,
                        file,
                        bytes: staged.bytes,
                    })
            })
    }
}

impl<'a> BoundPlan<'a> {
    /// Admit every required archive before exposing any payload. Supply
    /// archives sorted by unique package ID and a trusted SHA-256 provider.
    /// The result grants no installation or transaction authority.
    ///
    /// Checked payload access stays inside the guarded snapshot callback.
    ///
    /// ```compile_fail
    /// use bnix_package::{
    ///     Dependency, archive::Archive, catalog_trust::{Active, Checkpoint},
    ///     installed_graph::Target,
    /// };
    /// fn escape<'a>(
    ///     active: &mut Active<'a>, checkpoint: Checkpoint, target: Target,
    ///     root: Dependency<'_>, archives: &'a [Archive<'a>],
    /// ) -> &'a [u8] {
    ///     active.with_snapshot(checkpoint.issued_at, Some(checkpoint), |snapshot| {
    ///         let session = snapshot.session(&[], target, checkpoint.scope.channel).unwrap();
    ///         let plan = session.plan(&[root]).unwrap();
    ///         plan.verify_archives(archives, |_| [0; 32]).unwrap()
    ///             .files().next().unwrap().bytes()
    ///     }).unwrap()
    /// }
    /// ```
    pub fn verify_archives<'b>(
        &'b self,
        archives: &'b [Archive<'b>],
        mut sha256: impl FnMut(&[u8]) -> [u8; 32],
    ) -> Result<VerifiedPlan<'b>, PlanArchiveError<'b>>
    where
        'a: 'b,
    {
        let indexed = self
            .session
            .snapshot
            .index
            .as_ref()
            .ok_or(PlanArchiveError::NoAuthenticatedIndex)?;
        if indexed.coverage != Coverage::Complete {
            return Err(PlanArchiveError::IncompleteCoverage);
        }
        check_limits(archives)?;
        if !archives
            .windows(2)
            .all(|pair| pair[0].manifest().id < pair[1].manifest().id)
        {
            return Err(PlanArchiveError::Order);
        }
        let changed = || self.steps().filter(|step| step.action != Action::Keep);
        let mut order = [0; MAX_PLAN_ARCHIVES];
        let mut count = 0;
        for step in changed() {
            let id = step.release.id;
            let index = archives
                .binary_search_by_key(&id, |archive| archive.manifest().id)
                .map_err(|_| PlanArchiveError::Missing { package: id })?;
            if archives[index].manifest().version != step.release.version {
                return Err(PlanArchiveError::Version { package: id });
            }
            *order.get_mut(count).ok_or(PlanArchiveError::ArchiveLimit)? = index;
            count += 1;
        }
        if count != archives.len() {
            return Err(PlanArchiveError::Unexpected);
        }

        let mut scratch = [StagedFile {
            path: "",
            bytes: &[],
        }; MAX_PLAN_PAYLOAD_FILES];
        for (step, index) in changed().zip(order) {
            let release = Dependency {
                id: step.release.id,
                version: step.release.version,
            };
            self.session
                .verify_archive(release, &archives[index], &mut scratch, &mut sha256)
                .map_err(|error| PlanArchiveError::Archive {
                    package: release.id,
                    error,
                })?;
        }
        Ok(VerifiedPlan {
            plan: self,
            archives,
            order,
        })
    }
}

fn check_limits<'a>(archives: &[Archive<'a>]) -> Result<(), PlanArchiveError<'a>> {
    if archives.len() > MAX_PLAN_ARCHIVES {
        return Err(PlanArchiveError::ArchiveLimit);
    }
    let mut remaining_bytes = MAX_PLAN_ARCHIVE_BYTES;
    let mut remaining_files = MAX_PLAN_PAYLOAD_FILES;
    for archive in archives {
        remaining_bytes = remaining_bytes
            .checked_sub(HEADER_BYTES + archive.original_manifest().len())
            .ok_or(PlanArchiveError::ByteLimit)?;
        for file in archive.files() {
            remaining_files = remaining_files
                .checked_sub(1)
                .ok_or(PlanArchiveError::FileLimit)?;
            remaining_bytes = remaining_bytes
                .checked_sub(file.bytes.len())
                .ok_or(PlanArchiveError::ByteLimit)?;
        }
    }
    Ok(())
}
