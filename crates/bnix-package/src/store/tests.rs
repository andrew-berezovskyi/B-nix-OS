extern crate std;

use self::std::{format, string::String};
use super::*;

fn manifest(id: &str, version: u32, title: &str, category: &str) -> String {
    format!(
        "BNIX-PACKAGE\t1\nid\t{id}\nversion\t{version}.0.0\narch\tx86_64\nkind\tapp\nscope\tuser\nmin-os\t2.0.0\ntitle\t{title}\ndescription\tNative app\npublisher\tBirch Labs\ncategory\t{category}\nlicense\tExample\nentry\tbin/app\nicon\t-\nfile\tbin/app\texec\t1\t{}\n",
        "0".repeat(64)
    )
}

fn filter(section: Section) -> Filter<'static> {
    Filter {
        section,
        query: "",
        category: None,
        sort: Sort::Name,
    }
}

#[test]
fn filters_catalog_and_sorts_title_case_insensitively_with_stable_ties() {
    let one = manifest("org.bnix.calc", 1, "Tool", "utilities");
    let two = manifest("org.bnix.edit", 1, "tool", "utilities");
    let three = manifest("org.bnix.media", 1, "Audio", "media");
    let one = Manifest::parse(one.as_bytes()).unwrap();
    let two = Manifest::parse(two.as_bytes()).unwrap();
    let three = Manifest::parse(three.as_bytes()).unwrap();
    let supplied = [
        Offer {
            manifest: &two,
            availability: Availability::Available,
        },
        Offer {
            manifest: &three,
            availability: Availability::Incompatible,
        },
        Offer {
            manifest: &one,
            availability: Availability::Offline,
        },
    ];
    let catalog = Catalog::new(&supplied, &[]).unwrap();
    let result = catalog.browse::<3>(filter(Section::Catalog)).unwrap();
    assert!(result.rows().map(|row| row.manifest.id).eq([
        "org.bnix.media",
        "org.bnix.calc",
        "org.bnix.edit"
    ]));
    let result = catalog
        .browse::<2>(Filter {
            query: "  tOoL ",
            category: Some("utilities"),
            ..filter(Section::Catalog)
        })
        .unwrap();
    assert!(
        result
            .rows()
            .map(|row| row.manifest.id)
            .eq(["org.bnix.calc", "org.bnix.edit"])
    );
    assert_eq!(
        result
            .rows()
            .next()
            .unwrap()
            .candidate
            .unwrap()
            .availability,
        Availability::Offline
    );
    let result = catalog
        .browse::<3>(Filter {
            query: "birch LABS",
            sort: Sort::PackageId,
            ..filter(Section::Catalog)
        })
        .unwrap();
    assert!(result.rows().map(|row| row.manifest.id).eq([
        "org.bnix.calc",
        "org.bnix.edit",
        "org.bnix.media"
    ]));
}

#[test]
fn installed_keeps_local_packages_and_updates_uses_strict_newer_offer() {
    let local = manifest("org.bnix.local", 1, "Local", "utilities");
    let current = manifest("org.bnix.editor", 2, "Editor", "utilities");
    let newer = manifest("org.bnix.editor", 3, "Editor New", "utilities");
    let stable = manifest("org.bnix.stable", 4, "Stable", "utilities");
    let older = manifest("org.bnix.stable", 3, "Stable Previous", "utilities");
    let local = Manifest::parse(local.as_bytes()).unwrap();
    let current = Manifest::parse(current.as_bytes()).unwrap();
    let newer = Manifest::parse(newer.as_bytes()).unwrap();
    let stable = Manifest::parse(stable.as_bytes()).unwrap();
    let older = Manifest::parse(older.as_bytes()).unwrap();
    let installed = [&local, &stable, &current];
    let supplied = [
        Offer {
            manifest: &newer,
            availability: Availability::PolicyBlocked,
        },
        Offer {
            manifest: &older,
            availability: Availability::Available,
        },
    ];
    let catalog = Catalog::new(&supplied, &installed).unwrap();
    let result = catalog.browse::<3>(filter(Section::Installed)).unwrap();
    assert!(result.rows().map(|row| row.manifest.id).eq([
        "org.bnix.editor",
        "org.bnix.local",
        "org.bnix.stable"
    ]));
    assert!(
        result
            .rows()
            .find(|row| row.manifest.id == local.id)
            .unwrap()
            .candidate
            .is_none()
    );
    let result = catalog.browse::<1>(filter(Section::Updates)).unwrap();
    assert_eq!(result.rows().len(), 1);
    let row = result.rows().next().unwrap();
    assert_eq!(row.manifest.title, "Editor New");
    assert_eq!(row.installed_version, Some(Version(2, 0, 0)));
    assert_eq!(
        row.candidate,
        Some(Candidate {
            version: Version(3, 0, 0),
            availability: Availability::PolicyBlocked
        })
    );
}

#[test]
fn rejects_duplicates_limits_and_invalid_filters_without_partial_rows() {
    let wire = manifest("org.bnix.tool", 1, "Tool", "utilities");
    let entry = Manifest::parse(wire.as_bytes()).unwrap();
    let offer = Offer {
        manifest: &entry,
        availability: Availability::Available,
    };
    assert_eq!(
        Catalog::new(&[offer, offer], &[]).err(),
        Some(Error::DuplicatePackage)
    );
    assert_eq!(
        Catalog::new(&[], &[&entry, &entry]).err(),
        Some(Error::DuplicatePackage)
    );
    assert_eq!(
        Catalog::new(&[offer; MAX_ENTRIES + 1], &[]).err(),
        Some(Error::SourceLimit)
    );
    let offers = [offer];
    let catalog = Catalog::new(&offers, &[]).unwrap();
    assert_eq!(
        catalog.browse::<0>(filter(Section::Catalog)).err(),
        Some(Error::ResultCapacity)
    );
    assert_eq!(
        catalog
            .browse::<0>(filter(Section::Installed))
            .unwrap()
            .rows()
            .len(),
        0
    );
    assert_eq!(
        catalog
            .browse::<1>(Filter {
                query: "tool\n",
                ..filter(Section::Catalog)
            })
            .err(),
        Some(Error::Query)
    );
    assert_eq!(
        catalog
            .browse::<1>(Filter {
                query: &"a".repeat(MAX_QUERY_BYTES + 1),
                ..filter(Section::Catalog)
            })
            .err(),
        Some(Error::Query)
    );
    assert_eq!(
        catalog
            .browse::<1>(Filter {
                category: Some("Bad category"),
                ..filter(Section::Catalog)
            })
            .err(),
        Some(Error::Category)
    );
}

#[test]
fn searches_translated_cyrillic_and_exposes_consistent_details() {
    let editor = manifest("org.bnix.edit", 1, "Editor", "utilities").replace(
        "\nfile",
        "\nlocale\tuk\t\u{420}\u{435}\u{434}\u{430}\u{43a}\u{442}\u{43e}\u{440}\t\u{422}\u{435}\u{43a}\u{441}\u{442}\nfile",
    );
    let editor = Manifest::parse(editor.as_bytes()).unwrap();
    let offers = [Offer {
        manifest: &editor,
        availability: Availability::Available,
    }];
    let catalog = Catalog::new(&offers, &[]).unwrap();
    let filter = Filter {
        query: "\u{422}\u{415}\u{41a}\u{421}\u{422}",
        ..filter(Section::Catalog)
    };
    let ukrainian = catalog
        .browse_localized::<1>(filter, Language::Ukrainian)
        .unwrap();
    let row = ukrainian.rows().next().unwrap();
    assert_eq!(
        row.display_text(Language::Ukrainian).1,
        "\u{422}\u{435}\u{43a}\u{441}\u{442}"
    );
    assert_eq!(
        row.display_text(Language::English),
        ("Editor", "Native app")
    );
    assert_eq!(
        catalog
            .browse_localized::<1>(filter, Language::English)
            .unwrap()
            .rows()
            .len(),
        0
    );
}
