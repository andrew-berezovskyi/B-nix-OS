use std::{fmt::Write as _, path::Path};

use bnix_package::{
    Dependency, Manifest, Version,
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
    },
}

pub(super) fn report(
    snapshot: &Snapshot<'_>,
    coverage: Coverage,
    release: Dependency<'_>,
    installed: &[Manifest<'_>],
    target: Target,
    channel: Channel,
    mode: Mode<'_>,
) -> Result<String> {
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
        Mode::Verify { archives, openssl } => {
            let files = plan_archives::verify(&session, &plan, archives, openssl)?;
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
    Ok(output)
}
