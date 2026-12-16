extern crate std;

use std::{vec, vec::Vec};

use super::*;

fn image(count: u32, files: &[(&[u8], &[u8])], tail: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::from(MAGIC.as_slice());
    bytes.extend(count.to_le_bytes());
    for &(path, file) in files {
        bytes.extend((path.len() as u16).to_le_bytes());
        bytes.extend([0, 0]);
        bytes.extend((file.len() as u32).to_le_bytes());
        bytes.extend(path);
        bytes.extend(file);
    }
    bytes.extend(tail);
    bytes.extend(crc32(&bytes).to_le_bytes());
    bytes
}

#[test]
fn finds_exact_read_only_files() {
    let bytes = image(2, &[(b"etc/empty", b""), (b"sbin/init", b"elf")], b"");
    let archive = Archive::parse(&bytes).unwrap();
    assert_eq!(archive.file("/etc/empty"), Some(b"".as_slice()));
    assert_eq!(archive.file("/sbin/init"), Some(b"elf".as_slice()));
    for absent in [
        "sbin/init",
        "/",
        "/sbin",
        "/sbin/init/",
        "/sbin/no",
        "//sbin/init",
    ] {
        assert_eq!(archive.file(absent), None);
    }
}

#[test]
fn rejects_unordered_duplicate_and_unsafe_paths() {
    for path in [
        b".".as_slice(),
        b"..",
        b"/a",
        b"a/",
        b"a/../b",
        b"a//b",
        b"a\\b",
        b"a\0b",
    ] {
        assert_eq!(
            Archive::parse(&image(1, &[(path, b"")], b"")).err(),
            Some(Error::Path)
        );
    }
    let long = [b'a'; MAX_PATH_BYTES + 1];
    assert_eq!(
        Archive::parse(&image(1, &[(&long, b"")], b"")).err(),
        Some(Error::Path)
    );
    let conflict = image(3, &[(b"a", b""), (b"a-other", b""), (b"a/b", b"")], b"");
    assert_eq!(Archive::parse(&conflict).err(), Some(Error::Path));
    for files in [[(b"a", b""), (b"a", b"")], [(b"b", b""), (b"a", b"")]] {
        assert_eq!(
            Archive::parse(&image(
                2,
                &files.map(|(p, d)| (p.as_slice(), d.as_slice())),
                b""
            ))
            .err(),
            Some(Error::Order)
        );
    }
}

#[test]
fn verifies_complete_records_crc_and_budgets() {
    assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    let files = [(b"p".as_slice(), b"x".as_slice())];
    let valid = image(1, &files, b"");
    for len in 0..valid.len() {
        assert!(Archive::parse(&valid[..len]).is_err());
    }
    assert_eq!(
        Archive::parse(&image(2, &files, b"")).err(),
        Some(Error::Truncated)
    );
    assert_eq!(
        Archive::parse(&image(1, &files, b"x")).err(),
        Some(Error::Trailing)
    );
    assert_eq!(
        Archive::parse(&image(129, &files, b"")).err(),
        Some(Error::Count)
    );
    assert_eq!(
        Archive::parse(&vec![0; MAX_BYTES + 1]).err(),
        Some(Error::Size)
    );
    let mut corrupt = valid.clone();
    corrupt[HEADER_BYTES + 8] ^= 1;
    assert_eq!(Archive::parse(&corrupt).err(), Some(Error::Checksum));
    let mut reserved = valid[..valid.len() - 4].to_vec();
    reserved[HEADER_BYTES + 2] = 1;
    reserved.extend(crc32(&reserved).to_le_bytes());
    assert_eq!(Archive::parse(&reserved).err(), Some(Error::Reserved));
}
