extern crate std;

use super::*;
use std::{format, string::String, vec::Vec};

fn inode(id: u64) -> NonZeroU64 {
    NonZeroU64::new(id).unwrap()
}

fn file(id: u64, name: &str) -> Entry<'_> {
    Entry {
        inode: inode(id),
        kind: Kind::File,
        name,
    }
}

#[test]
fn round_trip_and_lookup_preserve_real_utf8_names() {
    let entries = [
        file(2, "about"),
        Entry {
            inode: inode(3),
            kind: Kind::Directory,
            name: "notes\u{2026}",
        },
        file(4, "report\u{1f4c4}"),
    ];
    let mut sector = [0; 512];
    encode(inode(1), &entries, &mut sector).unwrap();
    let directory = Directory::parse(&sector).unwrap();
    assert_eq!(directory.owner(), inode(1));
    assert!(directory.entries().eq(entries));
    assert_eq!(directory.lookup("notes\u{2026}"), Some(entries[1]));
    assert_eq!(directory.lookup("notes"), None);
}

#[test]
fn invalid_order_names_and_full_sector_leave_original_bytes_intact() {
    let mut sector = [0x73; 512];
    for name in ["", ".", "..", "a/b", "a\0b"] {
        assert_eq!(
            encode(inode(1), &[file(2, name)], &mut sector),
            Err(Error::Name)
        );
    }
    assert_eq!(
        encode(inode(1), &[file(1, "self")], &mut sector),
        Err(Error::Inode)
    );
    assert_eq!(
        encode(inode(1), &[file(2, "x"), file(3, "x")], &mut sector),
        Err(Error::Order)
    );
    let first = std::str::from_utf8(&[b'a'; 255]).unwrap();
    let last = std::str::from_utf8(&[b'z'; 255]).unwrap();
    assert_eq!(
        encode(inode(1), &[file(2, first), file(3, last)], &mut sector),
        Err(Error::Full)
    );
    assert_eq!(sector, [0x73; 512]);
}

#[test]
fn rejects_bad_crc_and_malformed_records_with_valid_crc() {
    let mut page = [0; 512];
    encode(inode(1), &[file(2, "entry")], &mut page).unwrap();
    page[HEADER + 8] = 9;
    assert_eq!(Directory::parse(&page).err(), Some(Error::Checksum));
    let end = HEADER + RECORD + 5;
    let checksum = crc32(&page[..end]);
    page[end..end + CHECKSUM].copy_from_slice(&checksum.to_le_bytes());
    assert_eq!(Directory::parse(&page).err(), Some(Error::Kind));
    page[HEADER + 8] = 1;
    page[HEADER + RECORD] = 0xff;
    let checksum = crc32(&page[..end]);
    page[end..end + CHECKSUM].copy_from_slice(&checksum.to_le_bytes());
    assert_eq!(Directory::parse(&page).err(), Some(Error::Name));
}

#[test]
fn preserves_one_thousand_entries_across_bounded_leaf_sectors() {
    let names: Vec<String> = (0..1000).map(|index| format!("entry-{index:04}")).collect();
    let entries: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(index, name)| file(index as u64 + 2, name))
        .collect();
    let mut sector = [0; 512];
    for chunk in entries.chunks(24) {
        encode(inode(1), chunk, &mut sector).unwrap();
        let page = Directory::parse(&sector).unwrap();
        assert!(page.entries().eq(chunk.iter().copied()));
        for entry in chunk {
            assert_eq!(page.lookup(entry.name), Some(*entry));
        }
    }
}

#[test]
fn directory_split_byte_balance_chooses_earliest_equal_boundary() {
    let a = [b'a'; 190];
    let b = [b'b'; 190];
    let c = [b'c'; 190];
    let entries = [
        file(2, core::str::from_utf8(&a).unwrap()),
        file(3, core::str::from_utf8(&b).unwrap()),
        file(4, core::str::from_utf8(&c).unwrap()),
    ];
    assert_eq!(split_entries(inode(1), entries.iter().copied(), 512), Ok(1));
    let mut first = [0; 512];
    let mut second = [0; 512];
    encode(inode(1), &entries[..1], &mut first).unwrap();
    encode(inode(1), &entries[1..], &mut second).unwrap();
    assert!(
        Directory::parse(&first)
            .unwrap()
            .entries()
            .chain(Directory::parse(&second).unwrap().entries())
            .eq(entries)
    );
}
