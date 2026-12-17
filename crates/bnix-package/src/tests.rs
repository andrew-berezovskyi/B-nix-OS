extern crate std;

use super::*;
use std::{format, string::String};

const HEAD: &str = "BNIX-PACKAGE\t1\nid\torg.bnix.sample\nversion\t1.2.3\narch\tx86_64\nkind\tapp\nscope\tuser\nmin-os\t2.0.0\ntitle\tSample\ndescription\tSample native app\npublisher\tB-nix\ncategory\tutilities\nlicense\tProprietary label\nentry\tbin/sample\nicon\tshare/icon.png\n";
const SHA: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn valid() -> String {
    format!(
        "{HEAD}locale\tuk\t\u{407}\u{436}\u{430}\tLocalized description\ndep\torg.bnix.library\t2.3.4\nfile\tbin/sample\texec\t12\t{SHA}\nfile\tshare/icon.png\tdata\t8\t{SHA}\n"
    )
}

#[test]
fn parses_metadata_borrowed_and_validates_stable_version_order() {
    let bytes = valid();
    let package = Manifest::parse(bytes.as_bytes()).unwrap();
    assert_eq!(package.version, Version(1, 2, 3));
    assert!(package.version < Version(1, 10, 0));
    assert_eq!(package.min_os, Version(2, 0, 0));
    assert_eq!(package.kind, Kind::App);
    assert_eq!(package.scope, Scope::User);
    assert_eq!(package.localized().next().unwrap().locale, "uk");
    assert_eq!(
        package.dependencies().next().unwrap().id,
        "org.bnix.library"
    );
    assert_eq!(package.files().next().unwrap().sha256, SHA);
    assert_eq!(package.files().count(), 2);
    for invalid in [
        "1.2",
        "1.2.3-rc.1",
        "1.2.3+build",
        "01.2.3",
        "4294967296.0.0",
        "1.2.3.4",
    ] {
        assert_eq!(Version::parse(invalid), None);
    }
}

#[test]
fn validates_canonical_fields_safe_paths_and_internal_links() {
    for (source, target, expected) in [
        ("BNIX-PACKAGE\t1", "BNIX-PACKAGE\t2", Error::Header),
        ("arch\tx86_64", "arch\taarch64", Error::Field),
        ("publisher\tB-nix", "unknown\tB-nix", Error::Field),
        ("bin/sample\texec", "../sample\texec", Error::Record),
        ("bin/sample\texec", "bin/sample\tsymlink", Error::Record),
        ("bin/sample\texec", "bin/sample\tdata", Error::MissingEntry),
        (
            "share/icon.png\tdata",
            "share/icon.png\texec",
            Error::MissingIcon,
        ),
        ("org.bnix.library", "org.bnix.sample", Error::SelfDependency),
        (SHA, "1234", Error::Record),
    ] {
        let manifest = valid().replace(source, target);
        assert_eq!(Manifest::parse(manifest.as_bytes()).unwrap_err(), expected);
    }
    let duplicate = format!("{}file\tshare/icon.png\tdata\t1\t{SHA}\n", valid());
    assert_eq!(
        Manifest::parse(duplicate.as_bytes()).unwrap_err(),
        Error::Order
    );
    let alias = format!(
        "{HEAD}file\tbin\texec\t1\t{SHA}\nfile\tbin-extra\tdata\t1\t{SHA}\nfile\tbin/sample\texec\t1\t{SHA}\n"
    );
    assert_eq!(
        Manifest::parse(alias.as_bytes()).unwrap_err(),
        Error::PathCollision
    );
}

#[test]
fn bounds_input_payloads_and_rejects_extra_blank_lines() {
    let oversized = [b'a'; MAX_BYTES + 1];
    assert_eq!(Manifest::parse(&oversized).unwrap_err(), Error::Size);
    let extra = format!("{}\n", valid());
    assert_eq!(
        Manifest::parse(extra.as_bytes()).unwrap_err(),
        Error::Record
    );
    let invalid_utf8 = b"BNIX-PACKAGE\t1\n\xff\n";
    assert_eq!(Manifest::parse(invalid_utf8).unwrap_err(), Error::Text);
    let large = valid().replace("exec\t12", "exec\t67108865");
    assert_eq!(Manifest::parse(large.as_bytes()).unwrap_err(), Error::Limit);
    let mut too_many = String::from(HEAD);
    for index in 0..=32 {
        too_many.push_str(&format!("dep\torg.lib{index:02}\t1.0.0\n"));
    }
    assert_eq!(
        Manifest::parse(too_many.as_bytes()).unwrap_err(),
        Error::Limit
    );
}
