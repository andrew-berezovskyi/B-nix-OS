extern crate std;

use super::*;
use std::{format, string::String};

const V1: Version = Version(1, 0, 0);
const V2: Version = Version(2, 0, 0);
const V3: Version = Version(3, 0, 0);
const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn source(id: &str, version: u32, required_os: u32, dependencies: &str) -> String {
    format!(
        "BNIX-PACKAGE\t1\nid\t{id}\nversion\t{version}.0.0\narch\tx86_64\nkind\tlibrary\nscope\tuser\nmin-os\t{required_os}.0.0\ntitle\tSample\ndescription\tSample library\npublisher\tB-nix\ncategory\tutilities\nlicense\tExample\nentry\t-\nicon\t-\n{dependencies}file\tlib/sample\tdata\t12\t{SHA}\n"
    )
}

fn env(channel: Channel, os: Version) -> Environment {
    Environment {
        channel,
        architecture: Some(Architecture::X86_64),
        os,
    }
}

fn installed(id: &str, version: Version) -> Dependency<'_> {
    Dependency { id, version }
}

fn pick<'a>(selection: Selection<'a>) -> Candidate<'a> {
    match selection {
        Selection::Available(candidate) => candidate,
        _ => panic!("expected available update"),
    }
}

#[test]
fn channels_select_only_their_allowed_newest_compatible_release() {
    let inputs = [
        source("app", 1, 1, ""),
        source("app", 2, 1, ""),
        source("app", 3, 1, ""),
        source("app", 4, 4, ""),
    ];
    let manifests = inputs
        .each_ref()
        .map(|input| Manifest::parse(input.as_bytes()).unwrap());
    let channels = [
        Channel::Stable,
        Channel::Stable,
        Channel::Beta,
        Channel::Development,
    ];
    let catalog = Catalog::new(&manifests, &channels, Coverage::Complete).unwrap();
    let current = installed("app", V1);
    assert_eq!(
        pick(catalog.select(current, env(Channel::Stable, V3)).unwrap()).version(),
        V2
    );
    assert_eq!(
        pick(catalog.select(current, env(Channel::Beta, V3)).unwrap()).version(),
        V3
    );
    assert_eq!(
        pick(
            catalog
                .select(current, env(Channel::Development, Version(4, 0, 0)))
                .unwrap()
        )
        .version(),
        Version(4, 0, 0)
    );
    assert_eq!(
        pick(
            catalog
                .select(current, env(Channel::Development, V3))
                .unwrap()
        )
        .version(),
        V3
    );
}

#[test]
fn absent_partial_incompatible_and_ahead_are_distinct_from_current() {
    let inputs = [source("app", 1, 1, ""), source("app", 2, 2, "")];
    let manifests = inputs
        .each_ref()
        .map(|input| Manifest::parse(input.as_bytes()).unwrap());
    let channels = [Channel::Stable; 2];
    let complete = Catalog::new(&manifests, &channels, Coverage::Complete).unwrap();
    let partial = Catalog::new(&manifests, &channels, Coverage::Partial).unwrap();
    let platform = env(Channel::Stable, V2);
    assert_eq!(
        complete.select(installed("app", V2), platform),
        Ok(Selection::Current)
    );
    assert_eq!(
        partial.select(installed("app", V2), platform),
        Ok(Selection::Unknown)
    );
    assert_eq!(
        complete.select(installed("unknown", V2), platform),
        Ok(Selection::Unknown)
    );
    assert_eq!(
        complete.select(installed("app", V3), platform),
        Ok(Selection::Ahead)
    );
    assert_eq!(
        complete.select(installed("app", V1), env(Channel::Stable, V1)),
        Ok(Selection::Blocked)
    );
    let unsupported = Environment {
        architecture: None,
        ..platform
    };
    assert_eq!(
        complete.select(installed("app", V1), unsupported),
        Ok(Selection::Blocked)
    );
    assert_eq!(
        complete.select(installed("app", V2), unsupported),
        Ok(Selection::Unknown)
    );
    let missing = Catalog::new(&[], &[], Coverage::Partial).unwrap();
    assert_eq!(
        missing.select(installed("app", V1), platform),
        Ok(Selection::Unknown)
    );
}

#[test]
fn rejects_malformed_catalog_bindings_and_unknown_installed_identity() {
    let inputs = [source("app", 2, 1, ""), source("app", 1, 1, "")];
    let manifests = inputs
        .each_ref()
        .map(|input| Manifest::parse(input.as_bytes()).unwrap());
    assert!(matches!(
        Catalog::new(&manifests, &[], Coverage::Complete),
        Err(Error::CatalogShape)
    ));
    assert!(matches!(
        Catalog::new(&manifests, &[Channel::Stable; 2], Coverage::Complete),
        Err(Error::CatalogOrder)
    ));
    let catalog = Catalog::new(&[], &[], Coverage::Partial).unwrap();
    assert_eq!(
        catalog.select(installed("../app", V1), env(Channel::Stable, V2)),
        Err(Error::InvalidPackage)
    );
}

#[test]
fn planning_revalidates_snapshot_channel_and_dependency_downgrade() {
    let inputs = [
        source("app", 1, 1, ""),
        source("app", 2, 1, "dep\tlib\t2.0.0\n"),
        source("lib", 2, 1, ""),
    ];
    let manifests = inputs
        .each_ref()
        .map(|input| Manifest::parse(input.as_bytes()).unwrap());
    let channels = [Channel::Stable, Channel::Stable, Channel::Beta];
    let catalog = Catalog::new(&manifests, &channels, Coverage::Complete).unwrap();
    let beta = env(Channel::Beta, V2);
    let current = installed("app", V1);
    let candidate = pick(catalog.select(current, beta).unwrap());

    let plan = catalog.plan_update(candidate, beta, &[current]).unwrap();
    assert_eq!(plan.candidate.catalog_index(), 1);
    assert_eq!(
        plan.dependencies.steps(),
        [
            resolver::Step {
                catalog_index: 2,
                action: resolver::Action::Install
            },
            resolver::Step {
                catalog_index: 1,
                action: resolver::Action::Upgrade
            },
        ]
    );
    assert!(matches!(
        catalog.plan_update(candidate, beta, &[]),
        Err(Error::InstalledSnapshot)
    ));
    assert!(matches!(
        catalog.plan_update(candidate, beta, &[current, installed("lib", V3)]),
        Err(Error::Dependencies(resolver::Error::Downgrade))
    ));
    assert!(matches!(
        catalog.plan_update(candidate, env(Channel::Stable, V2), &[current]),
        Err(Error::DisallowedDependency { catalog_index: 2 })
    ));

    let changed = Catalog::new(&manifests[..1], &channels[..1], Coverage::Complete).unwrap();
    assert!(matches!(
        changed.plan_update(candidate, beta, &[current]),
        Err(Error::StaleSelection)
    ));
}
