use std::{ffi::OsString, fmt::Write as _, path::Path};

use bnix_package::{
    MAX_BYTES, Manifest, Version,
    catalog_snapshot::{Selection, Snapshot},
    installed_graph::Target,
    update::Channel,
};

use super::{Result, local_input};

pub(super) const MAX_INSTALLED: usize = 128;
const MAX_INSTALLED_BYTES: usize = 2 * 1024 * 1024;

pub(super) fn read(paths: &[OsString]) -> Result<Vec<Vec<u8>>> {
    let mut remaining = MAX_INSTALLED_BYTES;
    let mut manifests = Vec::with_capacity(paths.len());
    for (index, path) in paths.iter().enumerate() {
        let bytes = local_input::read(Path::new(path), MAX_BYTES.min(remaining))
            .map_err(|error| format!("installed manifest {}: {error}", index + 1))?;
        remaining -= bytes.len();
        manifests.push(bytes);
    }
    Ok(manifests)
}

pub(super) fn report(
    snapshot: &Snapshot<'_>,
    installed: &[Manifest<'_>],
    target: Target,
    channel: Channel,
) -> Result<String> {
    let session = snapshot
        .session(installed, target, channel)
        .map_err(|error| format!("invalid installed snapshot: {error:?}"))?;
    let mut output = String::from("update report");
    for manifest in installed {
        let selection = session
            .select(manifest.id)
            .map_err(|error| format!("update selection for {}: {error:?}", manifest.id))?;
        let status = match &selection {
            Selection::Available(_) => "available",
            Selection::Current => "current",
            Selection::Ahead => "ahead",
            Selection::Blocked => "blocked",
            Selection::Unknown => "unknown",
        };
        let Version(major, minor, patch) = manifest.version;
        write!(output, "\n{status} {} {major}.{minor}.{patch}", manifest.id)?;
        if let Selection::Available(candidate) = selection {
            let Version(major, minor, patch) = candidate.release().version;
            write!(output, " -> {major}.{minor}.{patch}")?;
        }
    }
    Ok(output)
}
