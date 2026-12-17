extern crate std;

use super::*;
use crate::{Architecture, Scope};
use std::{format, string::String};

const V1: Version = Version(1, 0, 0);
const V2: Version = Version(2, 0, 0);
const TARGET: Target = Target {
    scope: Scope::User,
    architecture: Architecture::X86_64,
    os: V2,
};
const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn input(id: &str, major: u32, deps: &str, path: &str) -> String {
    format!(
        "BNIX-PACKAGE\t1\nid\t{id}\nversion\t{major}.0.0\narch\tx86_64\nkind\tlibrary\nscope\tuser\nmin-os\t1.0.0\ntitle\tSample\ndescription\tSample package\npublisher\tB-nix\ncategory\tutilities\nlicense\tExample\nentry\t-\nicon\t-\n{deps}file\t{path}\tdata\t12\t{SHA}\n"
    )
}

fn parse(text: &String) -> Manifest<'_> {
    Manifest::parse(text.as_bytes()).unwrap()
}

#[test]
fn identical_positional_selections_keep_original_manifest_and_installed_snapshot() {
    let base = input("reader", 1, "", "lib/reader");
    let official = input("reader", 2, "", "lib/official");
    let other = input("reader", 2, "", "lib/other");
    let installed = [parse(&base)];
    let official = [parse(&official)];
    let other = [parse(&other)];
    let channels = [Channel::Stable];
    let first = Snapshot::new(&official, &channels, Coverage::Complete).unwrap();
    let second = Snapshot::new(&other, &channels, Coverage::Complete).unwrap();
    let first = first.session(&installed, TARGET, Channel::Stable).unwrap();
    let second = second.session(&installed, TARGET, Channel::Stable).unwrap();
    let Selection::Available(one) = first.select("reader").unwrap() else {
        panic!("expected update");
    };
    let Selection::Available(two) = second.select("reader").unwrap() else {
        panic!("expected update");
    };
    assert!(core::ptr::eq(one.release(), &official[0]));
    assert!(core::ptr::eq(two.release(), &other[0]));
    let plan = one.plan().unwrap();
    assert_eq!(plan.target(), TARGET);
    assert!(core::ptr::eq(plan.installed(), &installed[..]));
    let step = plan.steps().next().unwrap();
    assert_eq!(step.action, Action::Upgrade);
    assert_eq!(step.channel, Channel::Stable);
    assert!(core::ptr::eq(step.release, &official[0]));
    assert!(core::ptr::eq(
        two.plan().unwrap().steps().next().unwrap().release,
        &other[0]
    ));
}

#[test]
fn update_and_explicit_plan_both_reject_reverse_dependency_breakage() {
    let base = [
        input("consumer", 1, "dep\treader\t1.0.0\n", "lib/consumer"),
        input("reader", 1, "", "lib/reader"),
    ];
    let replacement = input("reader", 2, "", "lib/reader");
    let installed = base.each_ref().map(parse);
    let catalog = [parse(&replacement)];
    let snapshot = Snapshot::new(&catalog, &[Channel::Stable], Coverage::Complete).unwrap();
    let session = snapshot
        .session(&installed, TARGET, Channel::Stable)
        .unwrap();
    let Selection::Available(available) = session.select("reader").unwrap() else {
        panic!("expected update");
    };
    let conflict = Error::Graph(installed_graph::Error::Version {
        consumer: "consumer",
        dependency: "reader",
        required: V1,
        found: V2,
    });
    assert_eq!(available.plan().err(), Some(conflict));
    assert_eq!(
        session
            .plan(&[Dependency {
                id: "reader",
                version: V2
            }])
            .err(),
        Some(conflict)
    );
}

#[test]
fn enforces_channel_scope_and_catalogue_shape() {
    let raw = [
        input("app", 2, "dep\tlib\t1.0.0\n", "bin/app"),
        input("lib", 1, "", "lib/lib"),
    ];
    let previous = input("app", 1, "", "bin/app");
    let installed = [parse(&previous)];
    let catalog = raw.each_ref().map(parse);
    assert_eq!(
        Snapshot::new(&catalog, &[Channel::Stable], Coverage::Complete).err(),
        Some(Error::Update(update::Error::CatalogShape))
    );
    let snapshot = Snapshot::new(
        &catalog,
        &[Channel::Stable, Channel::Beta],
        Coverage::Complete,
    )
    .unwrap();
    let stable = snapshot
        .session(&installed, TARGET, Channel::Stable)
        .unwrap();
    let Selection::Available(available) = stable.select("app").unwrap() else {
        panic!("expected update");
    };
    assert_eq!(
        available.plan().err(),
        Some(Error::Update(update::Error::DisallowedDependency {
            catalog_index: 1
        }))
    );
    assert_eq!(
        stable
            .plan(&[Dependency {
                id: "app",
                version: V2
            }])
            .err(),
        Some(Error::DisallowedChannel { id: "lib" })
    );

    let beta = snapshot.session(&installed, TARGET, Channel::Beta).unwrap();
    let Selection::Available(available) = beta.select("app").unwrap() else {
        panic!("expected update");
    };
    let plan = available.plan().unwrap();
    let mut steps = plan.steps();
    assert_eq!(
        steps.next().map(|step| (step.release.id, step.channel)),
        Some(("lib", Channel::Beta))
    );
    assert_eq!(steps.next().map(|step| step.release.id), Some("app"));
    assert!(steps.next().is_none());
    assert_eq!(beta.select("unknown").err(), Some(Error::UnknownInstalled));

    let wrong_scope = previous.replace("scope\tuser", "scope\tsystem");
    let wrong_scope = [parse(&wrong_scope)];
    assert_eq!(
        snapshot.session(&wrong_scope, TARGET, Channel::Beta).err(),
        Some(Error::WrongScope { id: "app" })
    );
}

#[test]
fn partial_provenance_cannot_report_current_and_install_order_is_checked() {
    let raw = input("app", 1, "", "bin/app");
    let installed = [parse(&raw)];
    let partial = Snapshot::new(&installed, &[Channel::Stable], Coverage::Partial).unwrap();
    let session = partial
        .session(&installed, TARGET, Channel::Stable)
        .unwrap();
    assert!(matches!(session.select("app").unwrap(), Selection::Unknown));
    let duplicate = [parse(&raw), parse(&raw)];
    assert_eq!(
        partial.session(&duplicate, TARGET, Channel::Stable).err(),
        Some(Error::InstalledOrder)
    );
}

#[test]
fn browsing_uninstalled_packages_ranks_compatible_admitted_versions() {
    let sources = [
        input("reader", 2, "", "lib/reader"),
        input("reader", 9, "", "lib/reader"),
        input("reader", 10, "", "lib/reader"),
        input("reader", 11, "", "lib/reader").replace("min-os\t1.0.0", "min-os\t3.0.0"),
    ];
    let catalogue = sources.each_ref().map(parse);
    let channels = [
        Channel::Stable,
        Channel::Beta,
        Channel::Beta,
        Channel::Stable,
    ];
    for (request, expected, release_channel) in [
        (Channel::Stable, &catalogue[0], Channel::Stable),
        (Channel::Beta, &catalogue[2], Channel::Beta),
        (Channel::Development, &catalogue[2], Channel::Beta),
    ] {
        let snapshot =
            Snapshot::for_index(&catalogue, &channels, Coverage::Partial, request).unwrap();
        let session = snapshot.session(&[], TARGET, request).unwrap();
        let offer = session.browse_offer("reader").unwrap();
        assert_eq!(offer.installed_version, None);
        assert_eq!(
            offer.release,
            BrowseRelease::Available {
                manifest: expected,
                channel: release_channel
            }
        );
        let row = offer.release.store_offer().unwrap();
        assert!(core::ptr::eq(row.manifest, expected));
        assert_eq!(row.availability, store::Availability::Available);
    }
}

#[test]
fn browsing_distinguishes_incompatible_absent_and_channel_excluded_offers() {
    let sources = [
        input("hidden", 5, "", "lib/hidden"),
        input("reader", 3, "", "lib/reader").replace("min-os\t1.0.0", "min-os\t3.0.0"),
        input("reader", 7, "", "lib/reader").replace("min-os\t1.0.0", "min-os\t3.0.0"),
    ];
    let catalogue = sources.each_ref().map(parse);
    let snapshot = Snapshot::for_index(
        &catalogue,
        &[Channel::Development, Channel::Stable, Channel::Stable],
        Coverage::Complete,
        Channel::Stable,
    )
    .unwrap();
    assert_eq!(
        snapshot.session(&[], TARGET, Channel::Beta).err(),
        Some(Error::WrongCoverageChannel)
    );
    let session = snapshot.session(&[], TARGET, Channel::Stable).unwrap();
    let offer = session.browse_offer("reader").unwrap();
    assert_eq!(
        offer.release,
        BrowseRelease::Incompatible {
            manifest: &catalogue[2],
            channel: Channel::Stable
        }
    );
    assert_eq!(
        offer.release.store_offer().unwrap().availability,
        store::Availability::Incompatible
    );
    for absent in ["hidden", "missing"] {
        assert_eq!(
            session.browse_offer(absent).unwrap().release,
            BrowseRelease::Absent
        );
        assert!(
            session
                .browse_offer(absent)
                .unwrap()
                .release
                .store_offer()
                .is_none()
        );
    }
    assert_eq!(
        session.browse_offer("bad/id").err(),
        Some(Error::Update(update::Error::InvalidPackage))
    );
}

#[test]
fn browsing_installed_versions_preserves_update_and_store_semantics() {
    let sources = [
        input("portable", 2, "", "lib/portable"),
        input("reader", 3, "", "lib/reader"),
    ];
    let catalogue = sources.each_ref().map(parse);
    let existing = [
        input("portable", 3, "", "lib/portable"),
        input("reader", 2, "", "lib/reader"),
    ];
    let installed = existing.each_ref().map(parse);
    let snapshot = Snapshot::new(&catalogue, &[Channel::Stable; 2], Coverage::Complete).unwrap();
    let session = snapshot
        .session(&installed, TARGET, Channel::Stable)
        .unwrap();

    let portable = session.browse_offer("portable").unwrap();
    let reader = session.browse_offer("reader").unwrap();
    assert_eq!(portable.installed_version, Some(Version(3, 0, 0)));
    assert_eq!(portable.release.store_offer().unwrap().manifest.version, V2);
    assert_eq!(reader.installed_version, Some(V2));
    assert!(matches!(
        session.select("portable").unwrap(),
        Selection::Ahead
    ));
    let Selection::Available(update) = session.select("reader").unwrap() else {
        panic!("expected update")
    };
    assert!(core::ptr::eq(
        update.release(),
        reader.release.store_offer().unwrap().manifest
    ));

    let offers = [
        portable.release.store_offer().unwrap(),
        reader.release.store_offer().unwrap(),
    ];
    let installed_rows = installed.each_ref();
    let store = store::Catalog::new(&offers, &installed_rows).unwrap();
    let updates = store
        .browse::<2>(store::Filter {
            section: store::Section::Updates,
            query: "",
            category: None,
            sort: store::Sort::PackageId,
        })
        .unwrap();
    assert_eq!(updates.rows().len(), 1);
    assert!(core::ptr::eq(
        updates.rows().next().unwrap().manifest,
        &catalogue[1]
    ));
}
