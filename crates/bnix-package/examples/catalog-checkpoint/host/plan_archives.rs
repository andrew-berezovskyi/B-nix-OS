use std::{ffi::OsString, path::Path};

use bnix_package::{
    Dependency, Version,
    archive::Archive,
    catalog_snapshot::{BoundPlan, Session},
    resolver::Action,
};

use super::{Result, archive_check, local_input};

pub(super) const MAX_ARCHIVES: usize = 16;
const MAX_ARCHIVE_BYTES: usize = 16 * 1024 * 1024;
const MAX_PAYLOAD_FILES: usize = 128;

pub(super) fn paths<'a>(
    count: &OsString,
    paths: &'a [OsString],
) -> Result<(&'a [OsString], &'a [OsString])> {
    let count = count
        .to_str()
        .filter(|count| count.bytes().all(|byte| byte.is_ascii_digit()))
        .and_then(|count| count.parse::<usize>().ok())
        .filter(|count| *count <= MAX_ARCHIVES)
        .ok_or("supply up to 16 archive tuples")?;
    paths
        .split_at_checked(3 * count)
        .ok_or_else(|| "archive count exceeds supplied tuples".into())
}

pub(super) struct Input<'a> {
    release: Dependency<'a>,
    bytes: Vec<u8>,
}

pub(super) fn read(paths: &[OsString]) -> Result<Vec<Input<'_>>> {
    let mut remaining = MAX_ARCHIVE_BYTES;
    let mut previous = None;
    let mut inputs = Vec::with_capacity(paths.len() / 3);
    for (index, tuple) in paths.chunks_exact(3).enumerate() {
        let id = tuple[0]
            .to_str()
            .ok_or("expected a UTF-8 archive package ID")?;
        if previous.is_some_and(|prior| prior >= id) {
            return Err("archive tuples must be in strictly increasing package ID order".into());
        }
        let version = tuple[1]
            .to_str()
            .and_then(Version::parse)
            .ok_or("expected archive release version")?;
        let bytes = local_input::read(Path::new(&tuple[2]), remaining)
            .map_err(|error| format!("plan archive {}: {error}", index + 1))?;
        remaining -= bytes.len();
        inputs.push(Input {
            release: Dependency { id, version },
            bytes,
        });
        previous = Some(id);
    }
    Ok(inputs)
}

pub(super) fn parse<'a>(inputs: &'a [Input<'_>]) -> Result<Vec<Archive<'a>>> {
    let mut files = 0;
    let mut archives = Vec::with_capacity(inputs.len());
    for (index, input) in inputs.iter().enumerate() {
        let archive = Archive::parse(&input.bytes)
            .map_err(|error| format!("invalid plan archive {}: {error:?}", index + 1))?;
        let manifest = archive.manifest();
        if manifest.id != input.release.id || manifest.version != input.release.version {
            return Err(format!(
                "plan archive {} does not match its declared package and version",
                index + 1
            )
            .into());
        }
        files += archive.files().count();
        if files > MAX_PAYLOAD_FILES {
            return Err("plan archives exceed 128 payload files in total".into());
        }
        archives.push(archive);
    }
    Ok(archives)
}

pub(super) fn verify(
    session: &Session<'_>,
    plan: &BoundPlan<'_>,
    archives: &[Archive<'_>],
    openssl: &Path,
) -> Result<usize> {
    let mut matches = Vec::with_capacity(archives.len());
    for step in plan.steps().filter(|step| step.action != Action::Keep) {
        let release = Dependency {
            id: step.release.id,
            version: step.release.version,
        };
        let index = archives
            .binary_search_by_key(&release.id, |archive| archive.manifest().id)
            .map_err(|_| format!("missing archive for {}", release.id))?;
        if archives[index].manifest().version != release.version {
            return Err(format!("archive version differs from the plan for {}", release.id).into());
        }
        matches.push((release, &archives[index]));
    }
    if matches.len() != archives.len() {
        return Err("archive set contains an entry outside the install and upgrade steps".into());
    }
    let mut files = 0;
    for (release, archive) in matches {
        files += archive_check::verify_payload(session, release, archive, openssl)
            .map_err(|error| format!("archive verification for {}: {error}", release.id))?;
    }
    Ok(files)
}
