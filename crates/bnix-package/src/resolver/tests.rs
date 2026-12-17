extern crate std;

use super::*;
use std::{format, string::String};

const V1: Version = Version(1, 0, 0);
const V2: Version = Version(2, 0, 0);
const V3: Version = Version(3, 0, 0);
const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn input(id: &str, major: u32, dependencies: &str) -> String {
    format!(
        "BNIX-PACKAGE\t1\nid\t{id}\nversion\t{major}.0.0\narch\tx86_64\nkind\tlibrary\nscope\tuser\nmin-os\t2.0.0\ntitle\tSample\ndescription\tSample library\npublisher\tB-nix\ncategory\tutilities\nlicense\tExample\nentry\t-\nicon\t-\n{dependencies}file\tlib/sample\tdata\t12\t{SHA}\n"
    )
}

fn request(id: &str, version: Version) -> Dependency<'_> {
    Dependency { id, version }
}

#[test]
fn dependency_first_shared_diamond_and_update_actions() {
    let source = [
        input("a", 1, "dep\tb\t1.0.0\ndep\tc\t1.0.0\n"),
        input("b", 1, "dep\td\t2.0.0\n"),
        input("c", 1, "dep\td\t2.0.0\n"),
        input("d", 2, ""),
    ];
    let catalog = source
        .each_ref()
        .map(|entry| Manifest::parse(entry.as_bytes()).unwrap());
    let request = [request("a", V1)];
    let installed = [
        Dependency {
            id: "b",
            version: V1,
        },
        Dependency {
            id: "d",
            version: V1,
        },
    ];
    let resolved = plan(&catalog, &request, &installed, V2).unwrap();
    assert_eq!(
        resolved.steps(),
        [
            Step {
                catalog_index: 3,
                action: Action::Upgrade
            },
            Step {
                catalog_index: 1,
                action: Action::Keep
            },
            Step {
                catalog_index: 2,
                action: Action::Install
            },
            Step {
                catalog_index: 0,
                action: Action::Install
            },
        ]
    );
}

#[test]
fn rejects_version_conflict_cycle_and_missing_dependency() {
    let source = [
        input("a", 1, "dep\tb\t1.0.0\ndep\tc\t1.0.0\n"),
        input("b", 1, "dep\td\t1.0.0\n"),
        input("c", 1, "dep\td\t2.0.0\n"),
        input("d", 1, ""),
        input("d", 2, ""),
    ];
    let catalog = source
        .each_ref()
        .map(|entry| Manifest::parse(entry.as_bytes()).unwrap());
    assert_eq!(
        plan(&catalog, &[request("a", V1)], &[], V2).unwrap_err(),
        Error::Conflict
    );
    assert_eq!(
        plan(&catalog[..4], &[request("c", V1)], &[], V2).unwrap_err(),
        Error::Missing {
            catalog_parent: Some(2)
        }
    );

    let cycle = [
        input("a", 1, "dep\tb\t1.0.0\n"),
        input("b", 1, "dep\ta\t1.0.0\n"),
    ];
    let catalog = cycle
        .each_ref()
        .map(|entry| Manifest::parse(entry.as_bytes()).unwrap());
    assert_eq!(
        plan(&catalog, &[request("a", V1)], &[], V2).unwrap_err(),
        Error::Cycle
    );
}

#[test]
fn rejects_downgrade_unsupported_os_and_bad_catalog_order() {
    let source = [input("a", 2, ""), input("a", 2, "")];
    let catalog = source
        .each_ref()
        .map(|entry| Manifest::parse(entry.as_bytes()).unwrap());
    let roots = [request("a", V2)];
    assert_eq!(plan(&catalog, &roots, &[], V2).unwrap_err(), Error::Order);
    assert_eq!(
        plan(&catalog[..1], &roots, &[], V1).unwrap_err(),
        Error::MinimumOs
    );
    assert_eq!(
        plan(&catalog[..1], &roots, &[request("a", V3)], V2).unwrap_err(),
        Error::Downgrade
    );
}

#[test]
fn bounds_dependency_traversal_before_expanding_a_deep_acyclic_chain() {
    let source: [String; 33] = core::array::from_fn(|index| {
        let next = if index < 32 {
            format!("dep\tpart{:02}\t1.0.0\n", index + 1)
        } else {
            String::new()
        };
        input(&format!("part{index:02}"), 1, &next)
    });
    let catalog = source
        .each_ref()
        .map(|entry| Manifest::parse(entry.as_bytes()).unwrap());
    assert_eq!(
        plan(&catalog, &[request("part00", V1)], &[], V2).unwrap_err(),
        Error::Limit
    );
    assert_eq!(
        plan(&catalog, &[request("part01", V1)], &[], V2)
            .unwrap()
            .steps()
            .len(),
        32
    );
}
