extern crate std;

use super::*;
use crate::{Dependency, resolver};
use std::{format, string::String};

const V1: Version = Version(1, 0, 0);
const V2: Version = Version(2, 0, 0);
const TARGET: Target = Target {
    scope: Scope::User,
    architecture: Architecture::X86_64,
    os: V2,
};
const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn input(id: &str, major: u32, dependencies: &str, path: &str) -> String {
    format!(
        "BNIX-PACKAGE\t1\nid\t{id}\nversion\t{major}.0.0\narch\tx86_64\nkind\tlibrary\nscope\tuser\nmin-os\t1.0.0\ntitle\tSample\ndescription\tSample package\npublisher\tB-nix\ncategory\tutilities\nlicense\tExample\nentry\t-\nicon\t-\n{dependencies}file\t{path}\tdata\t12\t{SHA}\n"
    )
}

fn parse(text: &String) -> Manifest<'_> {
    Manifest::parse(text.as_bytes()).unwrap()
}

#[test]
fn rejects_upgrade_that_breaks_exact_unchanged_consumer() {
    let current = [
        input("app", 1, "dep\tlibrary\t1.0.0\n", "bin/app"),
        input("library", 1, "", "lib/library"),
    ];
    let available = [
        input("app", 2, "dep\tlibrary\t2.0.0\n", "bin/app"),
        input("library", 2, "", "lib/library"),
    ];
    let installed = current.each_ref().map(parse);
    let catalog = available.each_ref().map(parse);
    let snapshot = [
        Dependency {
            id: "app",
            version: V1,
        },
        Dependency {
            id: "library",
            version: V1,
        },
    ];

    let plan = resolver::plan(
        &catalog,
        &[Dependency {
            id: "library",
            version: V2,
        }],
        &snapshot,
        TARGET.os,
    )
    .unwrap();
    assert_eq!(
        validate(&catalog, &plan, &installed, TARGET),
        Err(Error::Version {
            consumer: "app",
            dependency: "library",
            required: V1,
            found: V2,
        })
    );
    let plan = resolver::plan(
        &catalog,
        &[Dependency {
            id: "app",
            version: V2,
        }],
        &snapshot,
        TARGET.os,
    )
    .unwrap();
    assert_eq!(validate(&catalog, &plan, &installed, TARGET), Ok(()));
}

#[test]
fn rejects_missing_dependency_and_existing_cycle() {
    let current = [
        input("app", 1, "dep\tlibrary\t1.0.0\n", "bin/app"),
        input("library", 1, "dep\tapp\t1.0.0\n", "lib/library"),
    ];
    let installed = current.each_ref().map(parse);
    let plan = resolver::plan(&[], &[], &[], TARGET.os).unwrap();
    assert_eq!(
        validate(&[], &plan, &installed[..1], TARGET),
        Err(Error::Missing {
            consumer: "app",
            dependency: "library"
        })
    );
    assert_eq!(validate(&[], &plan, &installed, TARGET), Err(Error::Cycle));
}

#[test]
fn preserves_keep_metadata_and_rechecks_plan_action() {
    let current = input("app", 1, "", "bin/app");
    let alternate = input("app", 1, "", "bin/other");
    let installed = [parse(&current)];
    let catalog = [parse(&alternate)];
    let selected = [Dependency {
        id: "app",
        version: V1,
    }];
    let plan = resolver::plan(&catalog, &selected, &selected, TARGET.os).unwrap();
    assert_eq!(
        validate(&catalog, &plan, &installed, TARGET),
        Err(Error::ChangedKeep { package: "app" })
    );
    let plan = resolver::plan(&catalog, &selected, &[], TARGET.os).unwrap();
    assert_eq!(
        validate(&catalog, &plan, &installed, TARGET),
        Err(Error::Plan)
    );
}

#[test]
fn limits_validation_to_one_canonical_target_scope() {
    let other_scope = input("app", 1, "", "bin/app").replace("scope\tuser", "scope\tsystem");
    let installed = [parse(&other_scope)];
    let plan = resolver::plan(&[], &[], &[], TARGET.os).unwrap();
    assert_eq!(
        validate(&[], &plan, &installed, TARGET),
        Err(Error::WrongTarget { package: "app" })
    );
    assert_eq!(validate(&[], &plan, &[], TARGET), Ok(()));
    let duplicate = [parse(&other_scope), parse(&other_scope)];
    assert_eq!(
        validate(&[], &plan, &duplicate, TARGET),
        Err(Error::SnapshotOrder)
    );
}

#[test]
fn rejects_exact_and_directory_prefix_collisions_between_final_packages() {
    let current = input("app", 1, "", "lib/name");
    let installed = [parse(&current)];
    for (path, expected) in [
        (
            "lib/name",
            Err(Error::PathCollision {
                path: "lib/name",
                first: "app",
                second: "library",
            }),
        ),
        (
            "lib/name/child",
            Err(Error::PathCollision {
                path: "lib/name",
                first: "app",
                second: "library",
            }),
        ),
        ("lib/name-sibling", Ok(())),
    ] {
        let proposed = input("library", 1, "", path);
        let catalog = [parse(&proposed)];
        let plan = resolver::plan(
            &catalog,
            &[Dependency {
                id: "library",
                version: V1,
            }],
            &[],
            TARGET.os,
        )
        .unwrap();
        assert_eq!(validate(&catalog, &plan, &installed, TARGET), expected);
    }
}

#[test]
fn bounds_aggregate_paths_and_handles_full_package_snapshot() {
    use std::fmt::Write as _;
    use std::vec::Vec;

    let plan = resolver::plan(&[], &[], &[], TARGET.os).unwrap();
    let inputs: Vec<_> = (0..MAX_PACKAGES)
        .map(|package| {
            input(
                &format!("p{package:03}"),
                1,
                "",
                &format!("lib/p{package:03}"),
            )
        })
        .collect();
    let installed: Vec<_> = inputs.iter().map(parse).collect();
    assert_eq!(validate(&[], &plan, &installed, TARGET), Ok(()));

    let inputs: Vec<_> = (0..9)
        .map(|package| {
            let mut manifest = input(
                &format!("p{package}"),
                1,
                "",
                &format!("lib/p{package}/000"),
            );
            for file in 1..128 {
                writeln!(manifest, "file\tlib/p{package}/{file:03}\tdata\t12\t{SHA}").unwrap();
            }
            manifest
        })
        .collect();
    let installed: Vec<_> = inputs.iter().map(parse).collect();
    assert_eq!(validate(&[], &plan, &installed[..8], TARGET), Ok(()));
    assert_eq!(
        validate(&[], &plan, &installed, TARGET),
        Err(Error::PathLimit)
    );
}
