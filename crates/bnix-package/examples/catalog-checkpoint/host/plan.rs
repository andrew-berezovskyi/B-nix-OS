use std::{fmt::Write as _, path::Path};

use bnix_package::{
    Dependency, FileKind, Manifest, Version,
    archive::Archive,
    catalog_snapshot::Snapshot,
    installed_graph::Target,
    resolver::Action,
    update::{Channel, Coverage},
};

use super::{Result, plan_archives};

pub(super) enum Mode<'a> {
    Metadata,
    Verify {
        archives: &'a [Archive<'a>],
        openssl: &'a Path,
        export_entry: bool,
    },
}

pub(super) enum Output {
    Report(String),
    Entry(Vec<u8>),
}

pub(super) fn report(
    snapshot: &Snapshot<'_>,
    coverage: Coverage,
    release: Dependency<'_>,
    installed: &[Manifest<'_>],
    target: Target,
    channel: Channel,
    mode: Mode<'_>,
) -> Result<Output> {
    if coverage != Coverage::Complete {
        return Err("dependency planning requires complete signed catalogue coverage".into());
    }
    let session = snapshot
        .session(installed, target, channel)
        .map_err(|error| format!("invalid installed snapshot: {error:?}"))?;
    let plan = session
        .plan(&[release])
        .map_err(|error| format!("dependency plan rejected: {error:?}"))?;
    let mut output = match mode {
        Mode::Metadata => String::from("dependency plan"),
        Mode::Verify {
            archives,
            openssl,
            export_entry,
        } => {
            let verified = plan_archives::verify(&plan, archives, openssl)?;
            if export_entry {
                let entry = archives
                    .iter()
                    .map(Archive::manifest)
                    .find(|manifest| {
                        manifest.id == release.id && manifest.version == release.version
                    })
                    .and_then(|manifest| manifest.entry)
                    .ok_or("verified plan has no new executable entry for its root release")?;
                let file = verified
                    .files()
                    .find(|file| {
                        file.release == release
                            && file.file.path == entry
                            && file.file.kind == FileKind::Executable
                    })
                    .ok_or("verified plan has no payload for its root executable entry")?;
                return Ok(Output::Entry(file.bytes().to_vec()));
            }
            let files = verified.files().count();
            format!(
                "verified dependency plan (archives={}, payload_files={files})",
                archives.len()
            )
        }
    };
    for step in plan.steps() {
        let action = match step.action {
            Action::Install => "install",
            Action::Keep => "keep",
            Action::Upgrade => "upgrade",
        };
        let channel = match step.channel {
            Channel::Stable => "stable",
            Channel::Beta => "beta",
            Channel::Development => "development",
        };
        let Version(major, minor, patch) = step.release.version;
        write!(
            output,
            "\n{action} {} {major}.{minor}.{patch} ({channel})",
            step.release.id
        )?;
    }
    Ok(Output::Report(output))
}
