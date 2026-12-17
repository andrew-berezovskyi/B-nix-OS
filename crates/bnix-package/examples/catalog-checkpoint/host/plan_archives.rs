use std::{ffi::OsString, path::Path};

use bnix_package::{
    Dependency, Version,
    archive::Archive,
    catalog_snapshot::{BoundPlan, MAX_PLAN_ARCHIVE_BYTES, PlanArchiveError, VerifiedPlan},
};

use super::{Result, crypto, local_input};

pub(super) use bnix_package::catalog_snapshot::MAX_PLAN_ARCHIVES as MAX_ARCHIVES;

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
    let mut remaining = MAX_PLAN_ARCHIVE_BYTES;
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
        archives.push(archive);
    }
    Ok(archives)
}

pub(super) fn verify<'a>(
    plan: &'a BoundPlan<'a>,
    archives: &'a [Archive<'a>],
    openssl: &Path,
) -> Result<VerifiedPlan<'a>> {
    let mut digest_error = None;
    let verified = plan.verify_archives(archives, |bytes| match crypto::sha256(openssl, bytes) {
        Ok(digest) => digest,
        Err(error) => {
            digest_error = Some(error);
            [0; 32]
        }
    });
    if let Some(error) = digest_error {
        return Err(error);
    }
    let verified = verified.map_err(|error| match error {
        PlanArchiveError::Missing { package } => format!("missing archive for {package}"),
        PlanArchiveError::Version { package } => {
            format!("archive version differs from the plan for {package}")
        }
        PlanArchiveError::Unexpected => {
            "archive set contains an entry outside the install and upgrade steps".into()
        }
        PlanArchiveError::FileLimit => "plan archives exceed 128 payload files in total".into(),
        PlanArchiveError::Archive { package, error } => {
            format!("archive verification for {package}: package archive rejected: {error:?}")
        }
        _ => format!("plan archives rejected: {error:?}"),
    })?;
    Ok(verified)
}
