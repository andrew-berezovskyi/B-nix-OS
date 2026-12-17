use std::{
    env,
    ffi::OsString,
    io::{self, Write as _},
    path::Path,
};

use bnix_package::{
    Architecture, Dependency, MAX_BYTES, Manifest, Scope as InstallScope, Version,
    archive::Archive,
    catalog_index::{self, MAX_INDEX_BYTES, Releases},
    catalog_signature::{self, Algorithm, ENVELOPE_BYTES, Envelope, SignedEvidence},
    catalog_snapshot::{BrowseRelease, Snapshot},
    catalog_trust::{Baseline, Checkpoint, Evidence, Policy, STATEMENT_BYTES, Scope},
    installed_graph::Target,
    update::Channel,
};
use core::num::NonZeroU64;

use super::{Result, archive_check, crypto, plan, plan_archives, provider::Store, updates};

const ACTIVATE_USAGE: &str = "usage: catalog-checkpoint activate FLOCK DIRECTORY OPENSSL REPOSITORY_HEX CHANNEL KEY_ID_HEX PUBLIC_DER UTC MAX_AGE MAX_VALIDITY bootstrap|resume STATEMENT INDEX ENVELOPE [RELEASE_CHANNEL MANIFEST]...";
const OFFER_USAGE: &str = "usage: catalog-checkpoint offer FLOCK DIRECTORY OPENSSL REPOSITORY_HEX CHANNEL KEY_ID_HEX PUBLIC_DER UTC MAX_AGE MAX_VALIDITY STATEMENT INDEX ENVELOPE PACKAGE_ID user|system OS_VERSION [RELEASE_CHANNEL MANIFEST]...";
const ARCHIVE_USAGE: &str = "usage: catalog-checkpoint verify-archive FLOCK DIRECTORY OPENSSL REPOSITORY_HEX CHANNEL KEY_ID_HEX PUBLIC_DER UTC MAX_AGE MAX_VALIDITY STATEMENT INDEX ENVELOPE PACKAGE_ID RELEASE_VERSION user|system OS_VERSION ARCHIVE [RELEASE_CHANNEL MANIFEST]...";
const UPDATES_USAGE: &str = "usage: catalog-checkpoint updates FLOCK DIRECTORY OPENSSL REPOSITORY_HEX CHANNEL KEY_ID_HEX PUBLIC_DER UTC MAX_AGE MAX_VALIDITY STATEMENT INDEX ENVELOPE user|system OS_VERSION INSTALLED_COUNT INSTALLED_MANIFEST... [RELEASE_CHANNEL MANIFEST]...";
const PLAN_USAGE: &str = "usage: catalog-checkpoint plan FLOCK DIRECTORY OPENSSL REPOSITORY_HEX CHANNEL KEY_ID_HEX PUBLIC_DER UTC MAX_AGE MAX_VALIDITY STATEMENT INDEX ENVELOPE PACKAGE_ID RELEASE_VERSION user|system OS_VERSION INSTALLED_COUNT INSTALLED_MANIFEST... [RELEASE_CHANNEL MANIFEST]...";
const VERIFY_PLAN_USAGE: &str = "usage: catalog-checkpoint verify-plan FLOCK DIRECTORY OPENSSL REPOSITORY_HEX CHANNEL KEY_ID_HEX PUBLIC_DER UTC MAX_AGE MAX_VALIDITY STATEMENT INDEX ENVELOPE PACKAGE_ID RELEASE_VERSION user|system OS_VERSION INSTALLED_COUNT ARCHIVE_COUNT INSTALLED_MANIFEST... [ARCHIVE_ID ARCHIVE_VERSION ARCHIVE_PATH]... [RELEASE_CHANNEL MANIFEST]...";
const EXPORT_PLAN_ENTRY_USAGE: &str = "usage: catalog-checkpoint export-plan-entry FLOCK DIRECTORY OPENSSL REPOSITORY_HEX CHANNEL KEY_ID_HEX PUBLIC_DER UTC MAX_AGE MAX_VALIDITY STATEMENT INDEX ENVELOPE PACKAGE_ID RELEASE_VERSION user|system OS_VERSION INSTALLED_COUNT ARCHIVE_COUNT INSTALLED_MANIFEST... [ARCHIVE_ID ARCHIVE_VERSION ARCHIVE_PATH]... [RELEASE_CHANNEL MANIFEST]...";
const MAX_RELEASES: usize = 128;
pub(super) const MAX_ARGUMENTS: usize =
    1 + 19 + updates::MAX_INSTALLED + 3 * plan_archives::MAX_ARCHIVES + 2 * MAX_RELEASES;

#[derive(Clone, Copy)]
pub(super) enum Command {
    Activate,
    ExportPlanEntry,
    Offer,
    Plan,
    Updates,
    VerifyArchive,
    VerifyPlan,
}

enum Operation<'a> {
    Activate(&'a OsString),
    Plan {
        release: Dependency<'a>,
        target: Target,
        installed: &'a [OsString],
        archives: Option<&'a [OsString]>,
    },
    Updates {
        target: Target,
        installed: &'a [OsString],
    },
    Offer {
        id: &'a str,
        target: Target,
    },
    VerifyArchive {
        release: Dependency<'a>,
        target: Target,
        path: &'a Path,
    },
}

pub(super) fn run(args: &[OsString], command: Command) -> Result<()> {
    let usage = match command {
        Command::Activate => ACTIVATE_USAGE,
        Command::ExportPlanEntry => EXPORT_PLAN_ENTRY_USAGE,
        Command::Offer => OFFER_USAGE,
        Command::Plan => PLAN_USAGE,
        Command::Updates => UPDATES_USAGE,
        Command::VerifyArchive => ARCHIVE_USAGE,
        Command::VerifyPlan => VERIFY_PLAN_USAGE,
    };
    let [
        flock,
        directory,
        openssl,
        repository,
        channel,
        key_id,
        public_key,
        now,
        max_age,
        max_validity,
        operation_args @ ..,
    ] = args
    else {
        return Err(usage.into());
    };
    let (operation, statement, index, envelope, release_args) = match (command, operation_args) {
        (Command::Offer, [statement, index, envelope, id, scope, os, release_args @ ..]) => (
            Operation::Offer {
                id: package_id(id)?,
                target: target(scope, os)?,
            },
            statement,
            index,
            envelope,
            release_args,
        ),
        (
            Command::VerifyArchive,
            [
                statement,
                index,
                envelope,
                id,
                version,
                scope,
                os,
                archive,
                release_args @ ..,
            ],
        ) => (
            Operation::VerifyArchive {
                release: release(id, version)?,
                target: target(scope, os)?,
                path: Path::new(archive),
            },
            statement,
            index,
            envelope,
            release_args,
        ),
        (Command::Updates, [statement, index, envelope, scope, os, count, paths @ ..]) => {
            let (installed, release_args) = installed_paths(count, paths, false)?;
            (
                Operation::Updates {
                    target: target(scope, os)?,
                    installed,
                },
                statement,
                index,
                envelope,
                release_args,
            )
        }
        (
            Command::Plan,
            [
                statement,
                index,
                envelope,
                id,
                version,
                scope,
                os,
                count,
                paths @ ..,
            ],
        ) => {
            let (installed, release_args) = installed_paths(count, paths, true)?;
            (
                Operation::Plan {
                    release: release(id, version)?,
                    target: target(scope, os)?,
                    installed,
                    archives: None,
                },
                statement,
                index,
                envelope,
                release_args,
            )
        }
        (
            Command::VerifyPlan | Command::ExportPlanEntry,
            [
                statement,
                index,
                envelope,
                id,
                version,
                scope,
                os,
                count,
                archive_count,
                paths @ ..,
            ],
        ) => {
            let (installed, paths) = installed_paths(count, paths, true)?;
            let (archives, release_args) = plan_archives::paths(archive_count, paths)?;
            (
                Operation::Plan {
                    release: release(id, version)?,
                    target: target(scope, os)?,
                    installed,
                    archives: Some(archives),
                },
                statement,
                index,
                envelope,
                release_args,
            )
        }
        (Command::Activate, [mode, statement, index, envelope, release_args @ ..]) => (
            Operation::Activate(mode),
            statement,
            index,
            envelope,
            release_args,
        ),
        _ => return Err(usage.into()),
    };
    if release_args.len() % 2 != 0 || release_args.len() / 2 > MAX_RELEASES {
        return Err("supply at most 128 release channel and manifest pairs".into());
    }
    let scope = Scope {
        repository: crypto::hex(repository)?,
        channel: crypto::parse_channel(channel)?,
    };
    let policy = Policy {
        scope,
        max_age_seconds: NonZeroU64::new(seconds(max_age)?).ok_or("maximum age must be nonzero")?,
        max_validity_seconds: NonZeroU64::new(seconds(max_validity)?)
            .ok_or("maximum validity must be nonzero")?,
    };
    let now = seconds(now)?;
    let openssl = crypto::openssl_path(Path::new(openssl))?;
    let key_id = crypto::hex(key_id)?;
    let public_key = crypto::read_exact::<{ crypto::PUBLIC_KEY_BYTES }>(Path::new(public_key))?;
    let statement = crypto::read_exact::<STATEMENT_BYTES>(Path::new(statement))?;
    let envelope = crypto::read_exact::<ENVELOPE_BYTES>(Path::new(envelope))?;
    let checkpoint = Checkpoint::decode_statement(&statement)
        .map_err(|error| format!("invalid trust statement {error:?}"))?;
    if checkpoint.scope != scope {
        return Err("statement scope differs from the pinned repository or channel".into());
    }
    let verified_envelope = Envelope::parse(&envelope)
        .map_err(|error| format!("invalid detached envelope {error:?}"))?;
    if verified_envelope.algorithm != Algorithm::Ed25519 || verified_envelope.key_id != &key_id {
        return Err("envelope algorithm or key ID differs from the pinned key".into());
    }
    {
        let scratch = crypto::Scratch::new(&env::temp_dir())?;
        crypto::verify_ed25519(
            openssl,
            &scratch,
            &public_key,
            &statement,
            verified_envelope.signature,
        )?;
    }

    let index = crypto::read_bounded(Path::new(index), MAX_INDEX_BYTES)?;
    let mut channels = Vec::with_capacity(release_args.len() / 2);
    let mut manifest_bytes = Vec::with_capacity(release_args.len() / 2);
    for pair in release_args.chunks_exact(2) {
        channels.push(crypto::parse_channel(&pair[0])?);
        manifest_bytes.push(crypto::read_bounded(Path::new(&pair[1]), MAX_BYTES)?);
    }
    let original: Vec<&[u8]> = manifest_bytes.iter().map(Vec::as_slice).collect();
    let manifests: Vec<_> = original
        .iter()
        .enumerate()
        .map(|(index, bytes)| {
            Manifest::parse(bytes).map_err(|error| format!("release manifest {index}: {error:?}"))
        })
        .collect::<std::result::Result<_, _>>()?;

    let store = Store::open(Path::new(directory), Path::new(flock))?;
    let baseline = match operation {
        Operation::Activate(mode) if mode == "bootstrap" => Baseline::Bootstrap,
        Operation::Activate(mode) if mode == "resume" => {
            Baseline::Resume(store.current(scope)?.ok_or("no checkpoint to resume")?)
        }
        Operation::Activate(_) => return Err("select bootstrap or resume explicitly".into()),
        Operation::Plan { .. }
        | Operation::Updates { .. }
        | Operation::Offer { .. }
        | Operation::VerifyArchive { .. } => Baseline::Resume(checkpoint),
    };

    let mut digest_error = None;
    let prepared = catalog_signature::prepare(
        policy,
        SignedEvidence {
            catalogue: Evidence {
                statement: &statement,
                index: &index,
            },
            envelope: &envelope,
        },
        Releases {
            manifests: &manifests,
            original: &original,
            channels: &channels,
        },
        now,
        baseline,
        // Policy sees the same immutable statement and detached fields just verified above.
        |request| {
            request.scope == scope
                && request.envelope == verified_envelope
                && core::ptr::eq(request.statement, &statement)
        },
        |bytes| match crypto::sha256(openssl, bytes) {
            Ok(digest) => digest,
            Err(error) => {
                // The policy callback is infallible. Discard the prepared
                // result after any provider failure, regardless of this value.
                digest_error = Some(error);
                [0; 32]
            }
        },
    );
    if let Some(error) = digest_error {
        return Err(error);
    }
    let pending = prepared.map_err(|error| format!("catalogue rejected: {error:?}"))?;
    if !matches!(operation, Operation::Activate(_)) {
        let archive_bytes = match operation {
            Operation::VerifyArchive { path, .. } => Some(archive_check::read(path)?),
            _ => None,
        };
        let archive = archive_bytes
            .as_deref()
            .map(Archive::parse)
            .transpose()
            .map_err(|error| format!("invalid package archive: {error:?}"))?;
        let installed_bytes = match operation {
            Operation::Plan { installed, .. } | Operation::Updates { installed, .. } => {
                updates::read(installed)?
            }
            _ => Vec::new(),
        };
        let installed = installed_bytes
            .iter()
            .enumerate()
            .map(|(index, bytes)| {
                Manifest::parse(bytes)
                    .map_err(|error| format!("installed manifest {}: {error:?}", index + 1))
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let archive_inputs = match operation {
            Operation::Plan {
                archives: Some(paths),
                ..
            } => Some(plan_archives::read(paths)?),
            _ => None,
        };
        let plan_archives = archive_inputs
            .as_deref()
            .map(plan_archives::parse)
            .transpose()?;
        let output = store.with_durable_checkpoint(checkpoint, |durable| {
            let mut active = pending
                .activate(now, |previous, candidate| {
                    previous == Some(durable) && candidate == durable
                })
                .map_err(|error| format!("catalogue acknowledgement rejected: {error:?}"))?;
            active
                .with_snapshot(now, Some(durable), |snapshot| match operation {
                    Operation::Plan {
                        release, target, ..
                    } => plan::report(
                        snapshot,
                        catalog_index::coverage(&index)
                            .map_err(|error| format!("invalid catalogue coverage: {error:?}"))?,
                        release,
                        &installed,
                        target,
                        scope.channel,
                        match &plan_archives {
                            Some(archives) => plan::Mode::Verify {
                                archives,
                                openssl,
                                export_entry: matches!(command, Command::ExportPlanEntry),
                            },
                            None => plan::Mode::Metadata,
                        },
                    ),
                    Operation::Updates { target, .. } => {
                        updates::report(snapshot, &installed, target, scope.channel)
                            .map(plan::Output::Report)
                    }
                    Operation::Offer { id, target } => {
                        browse(snapshot, id, target, scope.channel).map(plan::Output::Report)
                    }
                    Operation::VerifyArchive {
                        release, target, ..
                    } => archive_check::verify(
                        snapshot,
                        release,
                        target,
                        scope.channel,
                        archive.as_ref().ok_or("missing archive")?,
                        openssl,
                    )
                    .map(plan::Output::Report),
                    Operation::Activate(_) => unreachable!(),
                })
                .map_err(|error| format!("catalogue query rejected: {error:?}"))?
        })??;
        let mut stdout = io::stdout().lock();
        match output {
            plan::Output::Report(report) => {
                writeln!(
                    stdout,
                    "Catalogue sequence {}: {report}",
                    checkpoint.sequence
                )?;
            }
            plan::Output::Entry(bytes) => stdout.write_all(&bytes)?,
        }
        stdout.flush()?;
        return Ok(());
    }
    let mut persistence = None;
    let active = pending.activate(now, |expected, candidate| {
        let result = store.compare_and_persist(scope, expected, candidate);
        let accepted = matches!(result, Ok(true));
        persistence = Some(result);
        accepted
    });
    match persistence {
        Some(Err(error)) => return Err(error.into()),
        Some(Ok(false)) => return Err("durable checkpoint changed; reload before retrying".into()),
        _ => {}
    }
    let active = active.map_err(|error| format!("catalogue activation rejected: {error:?}"))?;
    println!(
        "Accepted local catalogue sequence {} after durable checkpoint comparison",
        active.checkpoint().sequence
    );
    Ok(())
}

fn browse(snapshot: &Snapshot<'_>, id: &str, target: Target, channel: Channel) -> Result<String> {
    let session = snapshot
        .session(&[], target, channel)
        .map_err(|error| format!("invalid catalogue target: {error:?}"))?;
    let offer = session
        .browse_offer(id)
        .map_err(|error| format!("invalid catalogue query: {error:?}"))?;
    let (status, manifest, channel) = match offer.release {
        BrowseRelease::Available { manifest, channel } => ("available", manifest, channel),
        BrowseRelease::Incompatible { manifest, channel } => ("incompatible", manifest, channel),
        BrowseRelease::Absent => return Ok(format!("absent {id}")),
    };
    let Version(major, minor, patch) = manifest.version;
    let channel = match channel {
        Channel::Stable => "stable",
        Channel::Beta => "beta",
        Channel::Development => "development",
    };
    Ok(format!(
        "{status} {} {major}.{minor}.{patch} ({channel})",
        manifest.id
    ))
}

fn installed_paths<'a>(
    count: &OsString,
    paths: &'a [OsString],
    allow_empty: bool,
) -> Result<(&'a [OsString], &'a [OsString])> {
    let minimum = usize::from(!allow_empty);
    let count = count
        .to_str()
        .filter(|value| value.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|value| value.parse::<usize>().ok())
        .filter(|value| (minimum..=updates::MAX_INSTALLED).contains(value))
        .ok_or_else(|| {
            format!(
                "supply from {minimum} to {} installed manifests",
                updates::MAX_INSTALLED
            )
        })?;
    paths
        .split_at_checked(count)
        .ok_or_else(|| "installed manifest count exceeds supplied paths".into())
}

fn release<'a>(id: &'a OsString, version: &OsString) -> Result<Dependency<'a>> {
    Ok(Dependency {
        id: package_id(id)?,
        version: version
            .to_str()
            .and_then(Version::parse)
            .ok_or("expected release version")?,
    })
}

fn package_id(input: &OsString) -> Result<&str> {
    input
        .to_str()
        .ok_or_else(|| "expected a UTF-8 package ID".into())
}

fn target(scope: &OsString, os: &OsString) -> Result<Target> {
    Ok(Target {
        scope: match scope.to_str() {
            Some("user") => InstallScope::User,
            Some("system") => InstallScope::System,
            _ => return Err("installation scope must be user or system".into()),
        },
        architecture: Architecture::X86_64,
        os: os
            .to_str()
            .and_then(Version::parse)
            .ok_or("expected target OS version")?,
    })
}

fn seconds(input: &OsString) -> Result<u64> {
    input
        .to_str()
        .filter(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| "expected unsigned decimal UTC seconds or duration".into())
}
