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
        let original = sources.each_ref().map(|text| text.as_bytes());
        let snapshot =
            Snapshot::for_index(&catalogue, &original, &channels, Coverage::Partial, request)
                .unwrap();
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
    let original = sources.each_ref().map(|text| text.as_bytes());
    let snapshot = Snapshot::for_index(
        &catalogue,
        &original,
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

const READER: Dependency<'static> = Dependency {
    id: "reader",
    version: V1,
};
const UNTOUCHED: StagedFile<'static> = StagedFile {
    path: "sentinel",
    bytes: b"sentinel",
};

fn digest_payload(bytes: &[u8]) -> [u8; 32] {
    if bytes == b"hello reader" {
        core::array::from_fn(|index| [0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef][index % 8])
    } else {
        [0; 32]
    }
}

fn packed(manifest: &str) -> std::vec::Vec<u8> {
    let parsed = Manifest::parse(manifest.as_bytes()).unwrap();
    let mut output = std::vec![0; 1024];
    let written = archive::encode(
        manifest.as_bytes(),
        &[StagedFile {
            path: parsed.files().next().unwrap().path,
            bytes: b"hello reader",
        }],
        &mut output,
        digest_payload,
    )
    .unwrap();
    output.truncate(written);
    output
}

#[test]
fn indexed_session_binds_exact_manifest_before_payload_validation() {
    use crate::catalog_index::{Releases, bind};

    let raw = input("reader", 1, "", "lib/reader");
    let catalogue = [parse(&raw)];
    let originals = [raw.as_bytes()];
    let channels = [Channel::Stable];
    let index = format!(
        "BNIX-CATALOG\t1\tstable\tcomplete\nrelease\treader\t1.0.0\tstable\t{}\t{}\n",
        raw.len(),
        "aa".repeat(32)
    );
    let snapshot = bind(
        index.as_bytes(),
        Releases {
            manifests: &catalogue,
            original: &originals,
            channels: &channels,
        },
        |bytes| core::ptr::eq(bytes, index.as_bytes()),
        |bytes| {
            assert!(core::ptr::eq(bytes, originals[0]));
            [0xaa; 32]
        },
    )
    .unwrap();
    let session = snapshot.session(&[], TARGET, Channel::Stable).unwrap();

    let expected = packed(&raw);
    let good = Archive::parse(&expected).unwrap();
    let other_manifest = raw.replace("title\tSample", "title\tSubbed");
    assert_eq!(other_manifest.len(), raw.len());
    let substitution = packed(&other_manifest);
    let altered = Archive::parse(&substitution).unwrap();
    assert_eq!(
        (altered.manifest().id, altered.manifest().version),
        (READER.id, READER.version)
    );

    let mut scratch = [UNTOUCHED];
    assert_eq!(
        session
            .verify_archive(READER, &altered, &mut scratch, |_| panic!(
                "manifest mismatch"
            ))
            .err(),
        Some(ArchiveError::ManifestMismatch)
    );
    assert_eq!(scratch, [UNTOUCHED]);
    assert_eq!(
        session
            .verify_archive(
                Dependency {
                    version: V2,
                    ..READER
                },
                &good,
                &mut scratch,
                |_| unreachable!()
            )
            .err(),
        Some(ArchiveError::UnknownRelease)
    );
    assert_eq!(
        session
            .verify_archive(READER, &good, &mut [], |_| unreachable!())
            .err(),
        Some(ArchiveError::Scratch(archive::Error::StageCapacity {
            needed: 1
        }))
    );

    let checked = session
        .verify_archive(READER, &good, &mut scratch, digest_payload)
        .unwrap();
    assert_eq!(checked.manifest().title, "Sample");
    let file = checked.files().next().unwrap();
    assert!(core::ptr::eq(
        file.bytes(),
        &expected[expected.len() - 12..]
    ));

    let mut tampered = expected.clone();
    *tampered.last_mut().unwrap() ^= 1;
    let tampered = Archive::parse(&tampered).unwrap();
    assert_eq!(
        session
            .verify_archive(READER, &tampered, &mut [UNTOUCHED], digest_payload)
            .err(),
        Some(ArchiveError::Payload(payload::Error::Digest {
            path: "lib/reader"
        }))
    );
}

#[test]
fn archive_checks_require_indexed_evidence_and_an_admitted_release() {
    use crate::catalog_index::{Releases, bind};

    let raw = input("reader", 1, "", "lib/reader");
    let catalogue = [parse(&raw)];
    let originals = [raw.as_bytes()];
    let channels = [Channel::Beta];
    let bytes = packed(&raw);
    let archive = Archive::parse(&bytes).unwrap();
    let metadata = Snapshot::new(&catalogue, &channels, Coverage::Complete).unwrap();
    let session = metadata.session(&[], TARGET, Channel::Beta).unwrap();
    let mut scratch = [UNTOUCHED];
    assert_eq!(
        session
            .verify_archive(READER, &archive, &mut scratch, |_| unreachable!())
            .err(),
        Some(ArchiveError::NoAuthenticatedIndex)
    );

    let index = format!(
        "BNIX-CATALOG\t1\tstable\tcomplete\nrelease\treader\t1.0.0\tbeta\t{}\t{}\n",
        raw.len(),
        "aa".repeat(32)
    );
    let snapshot = bind(
        index.as_bytes(),
        Releases {
            manifests: &catalogue,
            original: &originals,
            channels: &channels,
        },
        |_| true,
        |_| [0xaa; 32],
    )
    .unwrap();
    let session = snapshot.session(&[], TARGET, Channel::Stable).unwrap();
    assert_eq!(
        session
            .verify_archive(READER, &archive, &mut scratch, |_| unreachable!())
            .err(),
        Some(ArchiveError::IneligibleRelease)
    );
    assert_eq!(scratch, [UNTOUCHED]);
}

#[test]
fn verified_plan_exposes_only_exact_bytes_in_dependency_order() {
    let originals = [
        input("reader", 2, "dep\truntime\t1.0.0\n", "lib/reader"),
        input("runtime", 1, "", "lib/runtime"),
    ];
    let installed_source = input("reader", 1, "", "lib/reader");
    let installed = [parse(&installed_source)];
    let catalog = originals.each_ref().map(parse);
    let original_bytes = originals.each_ref().map(|text| text.as_bytes());
    let channels = [Channel::Stable; 2];
    let snapshot = Snapshot::for_index(
        &catalog,
        &original_bytes,
        &channels,
        Coverage::Complete,
        Channel::Stable,
    )
    .unwrap();
    let session = snapshot
        .session(&installed, TARGET, Channel::Stable)
        .unwrap();
    let plan = session
        .plan(&[Dependency {
            id: "reader",
            version: V2,
        }])
        .unwrap();
    let packages = originals.each_ref().map(|text| packed(text));
    let archives = packages
        .each_ref()
        .map(|bytes| Archive::parse(bytes).unwrap());
    let verified = plan.verify_archives(&archives, digest_payload).unwrap();
    assert!(core::ptr::eq(verified.plan(), &plan));
    assert!(core::ptr::eq(verified.plan().installed(), &installed));
    let mut files = verified.files();
    for (index, package, action) in [
        (1, "runtime", Action::Install),
        (0, "reader", Action::Upgrade),
    ] {
        let file = files.next().unwrap();
        assert_eq!(file.release.id, package);
        assert_eq!(file.action, action);
        assert_eq!(file.file.kind, crate::FileKind::Data);
        assert!(core::ptr::eq(
            file.bytes(),
            &packages[index][packages[index].len() - 12..]
        ));
    }
    assert!(files.next().is_none());

    assert_eq!(
        plan.verify_archives(&archives[..1], |_| unreachable!())
            .err(),
        Some(PlanArchiveError::Missing { package: "runtime" })
    );
    let mut changed = packages[0].clone();
    *changed.last_mut().unwrap() ^= 1;
    let substituted = [
        Archive::parse(&changed).unwrap(),
        Archive::parse(&packages[1]).unwrap(),
    ];
    let mut calls = 0;
    let rejected = plan.verify_archives(&substituted, |bytes| {
        calls += 1;
        digest_payload(bytes)
    });
    assert_eq!(calls, 2);
    assert_eq!(
        rejected.err(),
        Some(PlanArchiveError::Archive {
            package: "reader",
            error: ArchiveError::Payload(payload::Error::Digest { path: "lib/reader" }),
        })
    );
}

#[test]
fn verified_plan_requires_authentic_complete_coverage_even_for_keep() {
    let raw = input("reader", 1, "", "lib/reader");
    let originals = [raw.as_bytes()];
    let manifest = [parse(&raw)];
    let channels = [Channel::Stable];
    let unindexed = Snapshot::new(&manifest, &channels, Coverage::Complete).unwrap();
    let session = unindexed
        .session(&manifest, TARGET, Channel::Stable)
        .unwrap();
    let plan = session.plan(&[READER]).unwrap();
    assert_eq!(
        plan.verify_archives(&[], |_| unreachable!()).err(),
        Some(PlanArchiveError::NoAuthenticatedIndex)
    );
    let partial = Snapshot::for_index(
        &manifest,
        &originals,
        &channels,
        Coverage::Partial,
        Channel::Stable,
    )
    .unwrap();
    let session = partial.session(&manifest, TARGET, Channel::Stable).unwrap();
    let plan = session.plan(&[READER]).unwrap();
    assert_eq!(
        plan.verify_archives(&[], |_| unreachable!()).err(),
        Some(PlanArchiveError::IncompleteCoverage)
    );
    let complete = Snapshot::for_index(
        &manifest,
        &originals,
        &channels,
        Coverage::Complete,
        Channel::Stable,
    )
    .unwrap();
    let session = complete
        .session(&manifest, TARGET, Channel::Stable)
        .unwrap();
    let plan = session.plan(&[READER]).unwrap();
    let verified = plan.verify_archives(&[], |_| unreachable!()).unwrap();
    assert_eq!(verified.plan().steps().next().unwrap().action, Action::Keep);
    assert_eq!(verified.files().count(), 0);
}

#[test]
fn staging_budget_charges_new_files_and_retains_old_space_during_upgrade() {
    use core::num::NonZeroU64;

    let originals = [
        input(
            "reader",
            2,
            "dep\truntime\t1.0.0\ndep\ttheme\t1.0.0\n",
            "lib/reader",
        ),
        input("runtime", 1, "", "lib/runtime"),
        input("theme", 1, "", "lib/theme"),
    ];
    let installed_sources = [
        input("reader", 1, "", "lib/obsolete-reader"),
        originals[1].clone(),
        input("untouched", 1, "", "lib/untouched"),
    ];
    let installed = installed_sources.each_ref().map(parse);
    let catalog = originals.each_ref().map(parse);
    let original_bytes = originals.each_ref().map(|text| text.as_bytes());
    let snapshot = Snapshot::for_index(
        &catalog,
        &original_bytes,
        &[Channel::Stable; 3],
        Coverage::Complete,
        Channel::Stable,
    )
    .unwrap();
    let session = snapshot
        .session(&installed, TARGET, Channel::Stable)
        .unwrap();
    let plan = session
        .plan(&[Dependency {
            id: "reader",
            version: V2,
        }])
        .unwrap();
    let packages = [packed(&originals[0]), packed(&originals[2])];
    let archives = packages
        .each_ref()
        .map(|bytes| Archive::parse(bytes).unwrap());
    let verified = plan.verify_archives(&archives, digest_payload).unwrap();

    let budget = StagingBudget {
        allocation_unit: NonZeroU64::new(10).unwrap(),
        available_bytes: 50,
        reserved_bytes: 7,
    };
    assert_eq!(
        verified.check_staging_capacity(budget),
        Ok(StagingFit {
            payload_files: 2,
            logical_payload_bytes: 24,
            allocated_payload_bytes: 40,
            superseded_logical_bytes: 12,
            required_bytes: 50,
            remaining_bytes: 0,
        })
    );
    assert_eq!(
        verified.check_staging_capacity(StagingBudget {
            available_bytes: 49,
            ..budget
        }),
        Err(StagingError::Insufficient {
            required_bytes: 50,
            available_bytes: 49
        })
    );
    for (allocation_unit, reserved_bytes) in [
        (NonZeroU64::MAX, 0),
        (NonZeroU64::new(10).unwrap(), u64::MAX),
        (NonZeroU64::MIN, u64::MAX),
    ] {
        assert_eq!(
            verified.check_staging_capacity(StagingBudget {
                allocation_unit,
                reserved_bytes,
                ..budget
            }),
            Err(StagingError::Overflow)
        );
    }

    let keep = session
        .plan(&[Dependency {
            id: "runtime",
            version: V1,
        }])
        .unwrap();
    let verified_keep = keep.verify_archives(&[], |_| unreachable!()).unwrap();
    let reserve_only = verified_keep.check_staging_capacity(budget).unwrap();
    assert_eq!(reserve_only.payload_files, 0);
    assert_eq!(reserve_only.logical_payload_bytes, 0);
    assert_eq!(reserve_only.allocated_payload_bytes, 0);
    assert_eq!(reserve_only.superseded_logical_bytes, 0);
    assert_eq!(reserve_only.required_bytes, 10);
    assert_eq!(reserve_only.remaining_bytes, 40);
    assert_eq!(
        verified_keep
            .check_staging_capacity(StagingBudget {
                available_bytes: 0,
                reserved_bytes: 0,
                ..budget
            })
            .unwrap()
            .required_bytes,
        0
    );
    use crate::transaction::{AdmissionError, OperationId, VerifiedTransaction};
    assert_eq!(
        VerifiedTransaction::new(
            verified_keep,
            OperationId::new(core::num::NonZeroU128::MIN),
            budget,
        )
        .err(),
        Some(AdmissionError::NoChanges)
    );
}

#[test]
fn verified_transaction_hands_exact_files_to_the_current_stage_only() {
    use crate::transaction::{
        AdmissionError, Commit, Error as TransactionError, OperationId, Phase, Receipt, Status,
        VerifiedTransaction,
    };
    use core::num::{NonZeroU64, NonZeroU128};

    let old = input("reader", 1, "", "lib/reader");
    let updated = input("reader", 2, "", "lib/reader");
    let originals = [updated.as_bytes()];
    let catalog = [parse(&updated)];
    let installed = [parse(&old)];
    let snapshot = Snapshot::for_index(
        &catalog,
        &originals,
        &[Channel::Stable],
        Coverage::Complete,
        Channel::Stable,
    )
    .unwrap();
    let session = snapshot
        .session(&installed, TARGET, Channel::Stable)
        .unwrap();
    let plan = session
        .plan(&[Dependency {
            id: "reader",
            version: V2,
        }])
        .unwrap();
    let bytes = packed(&updated);
    let archives = [Archive::parse(&bytes).unwrap()];
    let prove = || plan.verify_archives(&archives, digest_payload).unwrap();
    let budget = StagingBudget {
        allocation_unit: NonZeroU64::new(8).unwrap(),
        available_bytes: 24,
        reserved_bytes: 5,
    };
    let op = |value| OperationId::new(NonZeroU128::new(value).unwrap());
    assert_eq!(
        VerifiedTransaction::new(
            prove(),
            op(1),
            StagingBudget {
                available_bytes: 23,
                ..budget
            }
        )
        .err(),
        Some(AdmissionError::Capacity(StagingError::Insufficient {
            required_bytes: 24,
            available_bytes: 23,
        }))
    );
    let other = VerifiedTransaction::new(prove(), op(2), budget).unwrap();
    let mut transaction = VerifiedTransaction::new(prove(), op(1), budget).unwrap();
    let Status::Pending(current) = transaction.status() else {
        panic!("expected pending stage");
    };
    let Status::Pending(foreign) = other.status() else {
        panic!("expected distinct pending stage");
    };
    assert_eq!(
        transaction.stage(foreign).err(),
        Some(TransactionError::StaleTicket)
    );
    assert_eq!(transaction.status(), Status::Pending(current));
    assert_eq!(current.phase(), Phase::Stage);
    assert!(core::ptr::eq(transaction.plan(), &plan));
    assert!(core::ptr::eq(transaction.plan().installed(), &installed));
    {
        let stage = transaction.stage(current).unwrap();
        assert_eq!(stage.ticket(), current);
        assert_eq!(stage.budget(), budget);
        assert_eq!(stage.fit().required_bytes, 24);
        assert_eq!(stage.fit().remaining_bytes, 0);
        let mut files = stage.files();
        let checked = files.next().unwrap();
        assert!(core::ptr::eq(checked.bytes(), &bytes[bytes.len() - 12..]));
        assert_eq!(checked.release.id, "reader");
        assert_eq!(checked.action, Action::Upgrade);
        assert!(files.next().is_none());
    }
    transaction.accept(current, Receipt::Staged).unwrap();
    let Status::Pending(verify) = transaction.status() else {
        panic!("expected pending verify");
    };
    assert_eq!(verify.phase(), Phase::Verify);
    assert_eq!(
        transaction.stage(current).err(),
        Some(TransactionError::StaleTicket)
    );
    assert_eq!(
        transaction.stage(verify).err(),
        Some(TransactionError::StaleTicket)
    );
    assert_eq!(
        transaction.accept(current, Receipt::Staged),
        Err(TransactionError::StaleTicket)
    );
    assert_eq!(
        transaction.accept(verify, Receipt::Commit(Commit::Durable)),
        Err(TransactionError::WrongReceipt)
    );
    transaction.accept(verify, Receipt::Verified).unwrap();
    let Status::Pending(commit) = transaction.status() else {
        panic!("expected pending commit");
    };
    transaction
        .accept(commit, Receipt::Commit(Commit::Uncertain))
        .unwrap();
    let Status::Pending(reconcile) = transaction.status() else {
        panic!("expected pending reconciliation");
    };
    assert_eq!(reconcile.phase(), Phase::ReconcileCommit);
    assert_eq!(
        transaction.stage(reconcile).err(),
        Some(TransactionError::StaleTicket)
    );
}
