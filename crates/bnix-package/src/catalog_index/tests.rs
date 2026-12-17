extern crate std;

use super::*;
use crate::{Architecture, Scope, installed_graph::Target};
use std::{format, string::String};

const PACKAGE: &[u8] = b"BNIX-PACKAGE\t1\nid\treader\nversion\t1.0.0\narch\tx86_64\nkind\tlibrary\nscope\tuser\nmin-os\t1.0.0\ntitle\tReader\ndescription\tReader library\npublisher\tB-nix\ncategory\tutilities\nlicense\tExample\nentry\t-\nicon\t-\nfile\tlib/reader\tdata\t12\t0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\n";
const TARGET: Target = Target {
    architecture: Architecture::X86_64,
    scope: Scope::User,
    os: Version(1, 0, 0),
};
const DIGEST: &str = "1122334411223344112233441122334411223344112233441122334411223344";
fn fixture_digest() -> [u8; 32] {
    core::array::from_fn(|index| [0x11, 0x22, 0x33, 0x44][index % 4])
}

fn index() -> String {
    format!(
        "BNIX-CATALOG\t1\tstable\tcomplete\nrelease\treader\t1.0.0\tstable\t{}\t{DIGEST}\n",
        PACKAGE.len()
    )
}

fn verify_only(
    text: &str,
    manifest: &Manifest<'_>,
    original: &[u8],
    release_channel: Channel,
) -> Option<Error> {
    bind(
        text.as_bytes(),
        Releases {
            manifests: core::slice::from_ref(manifest),
            original: &[original],
            channels: &[release_channel],
        },
        |_| true,
        |_| fixture_digest(),
    )
    .err()
}

#[test]
fn authenticates_exact_index_and_binds_exact_manifest_and_channel() {
    let manifest = [Manifest::parse(PACKAGE).unwrap()];
    let originals = [PACKAGE];
    let channels = [Channel::Stable];
    let text = index();
    let snapshot = bind(
        text.as_bytes(),
        Releases {
            manifests: &manifest,
            original: &originals,
            channels: &channels,
        },
        |raw| {
            assert!(core::ptr::eq(raw, text.as_bytes()));
            true
        },
        |raw| {
            assert!(core::ptr::eq(raw, originals[0]));
            fixture_digest()
        },
    )
    .unwrap();
    assert_eq!(
        snapshot.session(&manifest, TARGET, Channel::Beta).err(),
        Some(catalog_snapshot::Error::WrongCoverageChannel)
    );
    let session = snapshot
        .session(&manifest, TARGET, Channel::Stable)
        .unwrap();
    assert!(matches!(
        session.select("reader").unwrap(),
        catalog_snapshot::Selection::Current
    ));
}

#[test]
fn rejected_authentication_exposes_no_snapshot_and_does_not_hash() {
    let manifest = [Manifest::parse(PACKAGE).unwrap()];
    let result = bind(
        index().as_bytes(),
        Releases {
            manifests: &manifest,
            original: &[PACKAGE],
            channels: &[Channel::Stable],
        },
        |_| false,
        |_| panic!("must authenticate before hashing"),
    );
    assert_eq!(result.err(), Some(Error::Authentication));
}

#[test]
fn rejects_metadata_mutation_and_same_length_original_substitution() {
    let text = index();
    let mut altered = Manifest::parse(PACKAGE).unwrap();
    altered.title = "Custom";
    assert_eq!(
        verify_only(&text, &altered, PACKAGE, Channel::Stable),
        Some(Error::Manifest { index: 0 })
    );

    let different = core::str::from_utf8(PACKAGE)
        .unwrap()
        .replace("title\tReader", "title\tCustom");
    let manifests = [Manifest::parse(different.as_bytes()).unwrap()];
    assert_eq!(different.len(), PACKAGE.len());
    assert_eq!(
        bind(
            text.as_bytes(),
            Releases {
                manifests: &manifests,
                original: &[different.as_bytes()],
                channels: &[Channel::Stable],
            },
            |_| true,
            |bytes| {
                assert!(core::ptr::eq(bytes, different.as_bytes()));
                [0; 32]
            }
        )
        .err(),
        Some(Error::Digest { index: 0 })
    );
}

#[test]
fn rejects_channel_identity_length_digest_shape_and_trailing_records() {
    let manifest = Manifest::parse(PACKAGE).unwrap();
    let text = index();
    assert_eq!(
        verify_only(&text, &manifest, PACKAGE, Channel::Beta),
        Some(Error::Channel { index: 0 })
    );
    for (modified, error) in [
        (
            text.replace("\treader\t", "\tother\t"),
            Error::Identity { index: 0 },
        ),
        (
            text.replace("\t1.0.0\t", "\t01.0.0\t"),
            Error::Identity { index: 0 },
        ),
        (
            text.replace(&format!("\t{}\t", PACKAGE.len()), "\t0\t"),
            Error::Length { index: 0 },
        ),
        (text.replace(DIGEST, "invalid"), Error::Digest { index: 0 }),
        (format!("{text}\n"), Error::Shape),
        ("BNIX-CATALOG\t1\tstable\tcomplete\n".into(), Error::Shape),
        (text.replace("complete", "unknown"), Error::Header),
    ] {
        assert_eq!(
            verify_only(&modified, &manifest, PACKAGE, Channel::Stable),
            Some(error)
        );
    }
}

#[test]
fn rejects_oversized_index_before_authentication() {
    let oversized = [b'x'; MAX_INDEX_BYTES + 1];
    let result = bind(
        &oversized,
        Releases {
            manifests: &[],
            original: &[],
            channels: &[],
        },
        |_| panic!("oversized index should not be authenticated"),
        |_| unreachable!(),
    );
    assert_eq!(result.err(), Some(Error::Limit));
}

#[test]
fn rejects_unknown_index_version_and_noncanonical_line_endings() {
    let manifest = Manifest::parse(PACKAGE).unwrap();
    let canonical = index();
    for modified in [
        canonical.replacen("BNIX-CATALOG\t1", "BNIX-CATALOG\t2", 1),
        canonical.replace('\n', "\r\n"),
        canonical.trim_end_matches('\n').into(),
        format!("\u{feff}{canonical}"),
    ] {
        assert_eq!(
            verify_only(&modified, &manifest, PACKAGE, Channel::Stable),
            Some(Error::Header),
        );
    }
}

#[test]
fn encodes_canonical_index_bytes_and_binds_numeric_order() {
    let low = core::str::from_utf8(PACKAGE)
        .unwrap()
        .replace("version\t1.0.0", "version\t9.0.0");
    let high = core::str::from_utf8(PACKAGE)
        .unwrap()
        .replace("version\t1.0.0", "version\t10.0.0");
    let originals = [low.as_bytes(), high.as_bytes()];
    let manifests = originals.map(|bytes| Manifest::parse(bytes).unwrap());
    let channels = [Channel::Stable, Channel::Beta];
    let releases = || Releases {
        manifests: &manifests,
        original: &originals,
        channels: &channels,
    };
    let expected = format!(
        "BNIX-CATALOG\t1\tbeta\tpartial\nrelease\treader\t9.0.0\tstable\t{}\t{}\nrelease\treader\t10.0.0\tbeta\t{}\t{}\n",
        low.len(),
        "ab".repeat(32),
        high.len(),
        "f0".repeat(32),
    );
    let mut output = [0xbb; 512];
    let mut calls = 0;
    let packed = encode(
        releases(),
        Channel::Beta,
        Coverage::Partial,
        &mut output,
        |bytes| {
            assert!(core::ptr::eq(bytes, originals[calls]));
            calls += 1;
            [if calls == 1 { 0xab } else { 0xf0 }; 32]
        },
    )
    .unwrap();
    assert_eq!(calls, 2);
    assert_eq!(&output[..packed], expected.as_bytes());
    assert!(output[packed..].iter().all(|&byte| byte == 0xbb));

    let snapshot = bind(
        &output[..packed],
        releases(),
        |input| core::ptr::eq(input, &output[..packed]),
        |bytes| {
            [if core::ptr::eq(bytes, originals[0]) {
                0xab
            } else {
                0xf0
            }; 32]
        },
    )
    .unwrap();
    let session = snapshot.session(&[], TARGET, Channel::Beta).unwrap();
    let chosen = session
        .browse_offer("reader")
        .unwrap()
        .release
        .store_offer()
        .unwrap();
    assert!(core::ptr::eq(chosen.manifest, &manifests[1]));
}

#[test]
fn malformed_release_order_shape_and_capacity_leave_output_untouched() {
    let parsed = Manifest::parse(PACKAGE).unwrap();
    let altered = Manifest::parse(PACKAGE).unwrap();
    let manifests = [parsed, altered];
    let originals = [PACKAGE, PACKAGE];
    let channels = [Channel::Stable; 2];
    let mut output = [0xa5; 512];
    for (releases, expected) in [
        (
            Releases {
                manifests: &manifests,
                original: &originals,
                channels: &channels,
            },
            Error::Snapshot,
        ),
        (
            Releases {
                manifests: &manifests[..1],
                original: &originals,
                channels: &channels,
            },
            Error::Shape,
        ),
        (
            Releases {
                manifests: &manifests[..1],
                original: &[b"changed"],
                channels: &channels[..1],
            },
            Error::Manifest { index: 0 },
        ),
    ] {
        assert_eq!(
            encode(
                releases,
                Channel::Stable,
                Coverage::Complete,
                &mut output,
                |_| panic!("invalid index must not be hashed")
            ),
            Err(expected)
        );
        assert_eq!(output, [0xa5; 512]);
    }
    let bytes = index();
    let needed = bytes.len();
    let sources = || Releases {
        manifests: &manifests[..1],
        original: &originals[..1],
        channels: &channels[..1],
    };
    assert_eq!(
        encode(
            sources(),
            Channel::Stable,
            Coverage::Complete,
            &mut output[..needed - 1],
            |_| panic!("short output must not be hashed")
        ),
        Err(Error::OutputCapacity { needed })
    );
    assert_eq!(output, [0xa5; 512]);

    let length = encode(
        sources(),
        Channel::Stable,
        Coverage::Complete,
        &mut output[..needed],
        |_| fixture_digest(),
    )
    .unwrap();
    assert_eq!(length, needed);
    assert_eq!(&output[..length], bytes.as_bytes());
}

#[test]
fn empty_partial_index_encodes_without_hashing_and_binds() {
    let mut output = [0; 64];
    let empty = || Releases {
        manifests: &[],
        original: &[],
        channels: &[],
    };
    let length = encode(
        empty(),
        Channel::Development,
        Coverage::Partial,
        &mut output,
        |_| unreachable!(),
    )
    .unwrap();
    assert_eq!(
        &output[..length],
        b"BNIX-CATALOG\t1\tdevelopment\tpartial\n"
    );
    assert!(bind(&output[..length], empty(), |_| true, |_| unreachable!()).is_ok());
}
