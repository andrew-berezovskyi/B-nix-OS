extern crate std;

use super::*;
use crate::{FileKind, payload};
use std::vec::Vec;

const MANIFEST: &[u8] = b"BNIX-PACKAGE\t1\nid\treader\nversion\t1.0.0\narch\tx86_64\nkind\tapp\nscope\tuser\nmin-os\t1.0.0\ntitle\tReader\ndescription\tReader package\npublisher\tB-nix\ncategory\tutilities\nlicense\tExample\nentry\tbin/reader\nicon\t-\nfile\tbin/reader\texec\t3\t7777777777777777777777777777777777777777777777777777777777777777\nfile\tshare/empty\tdata\t0\t1111111111111111111111111111111111111111111111111111111111111111\nfile\tshare/text\tdata\t2\t3333333333333333333333333333333333333333333333333333333333333333\n";

fn archive(manifest: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut bytes = b"BNIXPKGA\x01".to_vec();
    bytes.extend_from_slice(&u32::try_from(manifest.len()).unwrap().to_le_bytes());
    bytes.extend_from_slice(manifest);
    bytes.extend_from_slice(payload);
    bytes
}

#[test]
fn borrows_exact_manifest_and_file_bytes_including_empty_files() {
    let bytes = archive(MANIFEST, b"abcde");
    let archive = Archive::parse(&bytes).unwrap();
    let origin = HEADER_BYTES + MANIFEST.len();
    assert!(core::ptr::eq(
        archive.original_manifest(),
        &bytes[HEADER_BYTES..origin]
    ));
    let mut files = archive.files();
    for (path, range) in [
        ("bin/reader", origin..origin + 3),
        ("share/empty", origin + 3..origin + 3),
        ("share/text", origin + 3..origin + 5),
    ] {
        let actual = files.next().unwrap();
        assert_eq!(actual.path, path);
        assert!(core::ptr::eq(actual.bytes, &bytes[range]));
    }
    assert!(files.next().is_none());
    assert_eq!(archive.manifest().entry, Some("bin/reader"));
}

#[test]
fn hands_exact_staged_slices_to_payload_verifier_without_opening_paths() {
    let bytes = archive(MANIFEST, b"abcde");
    let archive = Archive::parse(&bytes).unwrap();
    let untouched = StagedFile {
        path: "untouched",
        bytes: b"sentinel",
    };
    let mut scratch = [untouched; 4];
    assert_eq!(
        archive.stage(&mut scratch[..2]),
        Err(Error::StageCapacity { needed: 3 })
    );
    assert_eq!(scratch, [untouched; 4]);

    let staged = archive.stage(&mut scratch).unwrap();
    assert_eq!(staged.len(), 3);
    let checked = payload::verify(archive.manifest(), staged, |bytes| match bytes {
        b"abc" => [0x77; 32],
        b"" => [0x11; 32],
        b"de" => [0x33; 32],
        _ => panic!("verifier received an inexact archive slice"),
    })
    .unwrap();
    assert_eq!(checked.entry().unwrap().kind(), FileKind::Executable);
    assert!(core::ptr::eq(
        checked.entry().unwrap().bytes(),
        staged[0].bytes
    ));
    assert_eq!(scratch[3], untouched);
}

#[test]
fn rejects_all_truncation_points_and_trailing_bytes_before_exposing_files() {
    let mut bytes = archive(MANIFEST, b"abcde");
    for cut in 0..bytes.len() {
        assert!(
            Archive::parse(&bytes[..cut]).is_err(),
            "accepted truncated prefix {cut}"
        );
    }
    let origin = HEADER_BYTES + MANIFEST.len();
    assert_eq!(
        Archive::parse(&bytes[..origin + 2]).err(),
        Some(Error::TruncatedPayload { index: 0 })
    );
    assert_eq!(
        Archive::parse(&bytes[..origin + 4]).err(),
        Some(Error::TruncatedPayload { index: 2 })
    );
    bytes.push(0);
    assert_eq!(Archive::parse(&bytes).err(), Some(Error::TrailingBytes));
}

#[test]
fn rejects_unknown_header_and_invalid_manifest_boundaries() {
    let bytes = archive(MANIFEST, b"abcde");
    for (offset, value, expected) in [(0, b'x', Error::Header), (8, 2, Error::Version)] {
        let mut malformed = bytes.clone();
        malformed[offset] = value;
        assert_eq!(Archive::parse(&malformed).err(), Some(expected));
    }
    for invalid_length in [0, MAX_BYTES as u32 + 1, u32::MAX] {
        let mut malformed = bytes.clone();
        malformed[9..13].copy_from_slice(&invalid_length.to_le_bytes());
        assert_eq!(
            Archive::parse(&malformed).err(),
            Some(Error::ManifestLength)
        );
    }
    assert_eq!(
        Archive::parse(&bytes[..HEADER_BYTES]).err(),
        Some(Error::TruncatedManifest)
    );
    let bad_manifest = archive(b"BNIX-PACKAGE\t2\n", b"");
    assert_eq!(
        Archive::parse(&bad_manifest).err(),
        Some(Error::Manifest(crate::Error::Header))
    );
}
