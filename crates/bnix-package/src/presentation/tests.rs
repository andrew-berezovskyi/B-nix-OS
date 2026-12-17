extern crate std;

use super::*;
use std::{format, string::String, vec::Vec};

const HEADER: &str = "BNIX-PRESENTATION\t1\torg.bnix.reader\t1.2.3\tstable\n";
const HASH: &str = "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

fn key() -> Key<'static> {
    Key {
        id: "org.bnix.reader",
        version: Version(1, 2, 3),
        channel: Channel::Stable,
    }
}

fn shot(language: &str, position: u8, path: &str, alt: &str) -> String {
    format!("screenshot\t{language}\t{position}\tpng\t640\t480\t12345\t{HASH}\t{path}\t{alt}\n")
}

fn check(records: &str, expected: Error) {
    let bytes = format!("{HEADER}{records}");
    assert_eq!(
        Presentation::parse(bytes.as_bytes(), key()).unwrap_err(),
        expected,
        "{records:?}"
    );
}

#[test]
fn binds_package_version_and_channel_independently() {
    let input = format!("{HEADER}note\ten\t1\tOpening notes\n");
    assert_eq!(
        Presentation::parse(input.as_bytes(), key()).unwrap().key(),
        key()
    );
    for different in [
        Key {
            id: "org.bnix.viewer",
            ..key()
        },
        Key {
            version: Version(1, 2, 4),
            ..key()
        },
        Key {
            channel: Channel::Beta,
            ..key()
        },
        Key {
            channel: Channel::Development,
            ..key()
        },
    ] {
        assert_eq!(
            Presentation::parse(input.as_bytes(), different).unwrap_err(),
            Error::Identity
        );
    }
}

#[test]
fn locale_falls_back_per_section_and_resolves_typed_assets() {
    let one = shot("en", 1, "assets/reader.png", "Reader window");
    let two = shot("uk", 1, "assets/reader.png", "Localized reader window");
    let three =
        shot("uk", 2, "assets/settings.webp", "Settings window").replace("\tpng\t", "\twebp\t");
    let input =
        format!("{HEADER}note\ten\t1\tRelease note\nnote\ten\t2\tSecond note\n{one}{two}{three}");
    let presentation = Presentation::parse(input.as_bytes(), key()).unwrap();
    let notes: Vec<_> = presentation
        .notes(Language::Ukrainian)
        .map(|note| note.text)
        .collect();
    assert_eq!(notes, ["Release note", "Second note"]);
    let english = presentation.screenshots(Language::English).next().unwrap();
    let localized: Vec<_> = presentation.screenshots(Language::Ukrainian).collect();
    assert_eq!(localized.len(), 2);
    assert_eq!(localized[0].alt, "Localized reader window");
    assert_eq!(localized[0].asset, english.asset);
    assert_eq!(english.asset.format, ImageFormat::Png);
    assert_eq!(
        (
            english.asset.width,
            english.asset.height,
            english.asset.bytes
        ),
        (640, 480, 12345)
    );
    assert_eq!(
        english.asset.sha256,
        core::array::from_fn(|byte| byte as u8)
    );
    assert_eq!(localized[1].asset.format, ImageFormat::Webp);

    let input = format!("{HEADER}note\tuk\t1\tLocalized note\n{one}");
    let presentation = Presentation::parse(input.as_bytes(), key()).unwrap();
    assert_eq!(presentation.notes(Language::English).count(), 0);
    assert_eq!(
        presentation.screenshots(Language::Ukrainian).next(),
        Some(english)
    );
}

#[test]
fn rejects_noncanonical_record_order_and_syntax() {
    for invalid in [
        "note\ten\t0\tZero\n",
        "note\ten\t2\tSkipped\n",
        "note\ten\t1\tFirst\nnote\ten\t1\tDuplicate\n",
        "note\tuk\t1\tFirst\nnote\ten\t1\tOut of order\n",
    ] {
        check(invalid, Error::Order);
    }
    for invalid in [
        "",
        "\n",
        "note\ten\t01\tLeading zero\n",
        "note\txx\t1\tUnknown locale\n",
        "note\ten\t1\tTrailing space \n",
        "note\ten\t1\tLine ending\r\n",
        "note\ten\t1\tExtra\tcolumn\n",
        "future\ten\t1\tUnsupported\n",
    ] {
        check(invalid, Error::Record);
    }
    check("note\ten\t1\tMissing line ending", Error::Text);
    let screenshot = shot("en", 1, "assets/read.png", "Read");
    check(
        &format!("{screenshot}note\ten\t1\tWrong group\n"),
        Error::Order,
    );
}

#[test]
fn rejects_unsafe_or_excessive_asset_declarations() {
    for invalid in [
        "../read.png",
        "/assets/read.png",
        "assets/./read.png",
        "assets//read.png",
        "assets\\read.png",
        "https://example.invalid/read.png",
        "assets/%2e%2e/read.png",
        "assets/read.png?x=1",
        "assets/read.svg",
        "assets/read.webp",
    ] {
        check(&shot("en", 1, invalid, "Read"), Error::Record);
    }
    let valid = shot("en", 1, "assets/read.png", "Read");
    for invalid in [
        valid.replace(HASH, &HASH.to_ascii_uppercase()),
        valid.replace(HASH, &HASH[1..]),
        valid.replace("\t640\t480\t", "\t4097\t1\t"),
        valid.replace("\t640\t480\t", "\t4096\t2049\t"),
        valid.replace("\t640\t", "\t0\t"),
        valid.replace("\t12345\t", "\t8388609\t"),
        valid.replace("\t12345\t", "\t0\t"),
        valid.replace("\tRead\n", "\t\n"),
    ] {
        check(&invalid, Error::Record);
    }
}

#[test]
fn rejects_duplicate_and_conflicting_asset_declarations() {
    let first = shot("en", 1, "assets/read.png", "Reader window");
    let same_locale = shot("en", 2, "assets/read.png", "Duplicate");
    let another_locale =
        shot("uk", 1, "assets/read.png", "Localized").replace("\t640\t", "\t800\t");
    check(&format!("{first}{same_locale}"), Error::DuplicateAsset);
    check(&format!("{first}{another_locale}"), Error::ConflictingAsset);
}

#[test]
fn enforces_total_size_count_and_text_bounds() {
    use std::fmt::Write as _;

    let mut notes = String::new();
    for index in 1..=MAX_NOTES + 1 {
        writeln!(notes, "note\ten\t{index}\tBounded note").unwrap();
    }
    check(&notes, Error::Limit);
    let mut screenshots = String::new();
    for index in 1..=MAX_SCREENSHOTS + 1 {
        screenshots.push_str(&shot(
            "en",
            index as u8,
            &format!("assets/{index}.png"),
            "Read",
        ));
    }
    check(&screenshots, Error::Limit);
    check(
        &format!("note\ten\t1\t{}\n", "x".repeat(769)),
        Error::Record,
    );
    check(
        &shot("en", 1, "assets/read.png", &"x".repeat(193)),
        Error::Record,
    );
    let oversized = [b'x'; MAX_PRESENTATION_BYTES + 1];
    assert_eq!(
        Presentation::parse(&oversized, key()).unwrap_err(),
        Error::Size
    );
}
