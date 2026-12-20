use super::*;

fn entry(id: u64, metadata_lba: u64) -> Entry {
    Entry {
        inode: NonZeroU64::new(id).unwrap(),
        metadata_lba,
    }
}

#[test]
fn stable_inode_identity_resolves_after_metadata_moves() {
    let geometry = Geometry::new(512, 32).unwrap();
    let mut previous = [0; 512];
    let mut next = [0; 512];
    encode(
        geometry,
        4,
        &[entry(1, 8), entry(9, 7), entry(17, 29)],
        &mut previous,
    )
    .unwrap();
    encode(
        geometry,
        5,
        &[entry(1, 8), entry(9, 12), entry(17, 29)],
        &mut next,
    )
    .unwrap();
    let old = Index::parse(geometry, 4, &previous).unwrap();
    let current = Index::parse(geometry, 5, &next).unwrap();
    assert_eq!(old.lookup(entry(9, 0).inode), Some(7));
    assert_eq!(current.lookup(entry(9, 0).inode), Some(12));
    assert_eq!(current.lookup(entry(10, 0).inode), None);
    assert_eq!(
        Index::parse(geometry, 4, &next).err(),
        Some(Error::Location)
    );
}

#[test]
fn encode_rejects_aliases_unordered_inodes_and_self_reference_without_mutation() {
    let geometry = Geometry::new(512, 32).unwrap();
    let mut output = [0x83; 512];
    assert_eq!(
        encode(geometry, 4, &[entry(1, 8), entry(9, 8)], &mut output),
        Err(Error::AliasedMetadata)
    );
    assert_eq!(
        encode(geometry, 4, &[entry(9, 8), entry(1, 7)], &mut output),
        Err(Error::Order)
    );
    assert_eq!(
        encode(geometry, 4, &[entry(1, 4)], &mut output),
        Err(Error::Location)
    );
    assert_eq!(
        encode(geometry, 4, &[entry(1, 0)], &mut output),
        Err(Error::Location)
    );
    assert_eq!(output, [0x83; 512]);
}

#[test]
fn checksum_valid_bad_metadata_is_still_refused() {
    let geometry = Geometry::new(4096, 32).unwrap();
    let mut page = [0; 4096];
    encode(geometry, 4, &[entry(1, 5), entry(2, 8)], &mut page).unwrap();
    let record_end = HEADER + 2 * RECORD;
    page[HEADER + 8..HEADER + 16].copy_from_slice(&8_u64.to_le_bytes());
    assert_eq!(
        Index::parse(geometry, 4, &page).err(),
        Some(Error::Checksum)
    );
    let checksum = crc32(&page[..record_end]);
    page[record_end..record_end + CHECKSUM].copy_from_slice(&checksum.to_le_bytes());
    assert_eq!(
        Index::parse(geometry, 4, &page).err(),
        Some(Error::AliasedMetadata)
    );
    assert_eq!(
        Index::parse(Geometry::new(4096, 64).unwrap(), 4, &page).err(),
        Some(Error::Geometry)
    );
}

#[test]
fn oversized_slice_keeps_the_full_error_before_record_validation() {
    let geometry = Geometry::new(512, 32).unwrap();
    let mut output = [0x83; 512];
    let entries = [entry(1, 0); 30];
    assert_eq!(encode(geometry, 4, &entries, &mut output), Err(Error::Full));
    assert_eq!(output, [0x83; 512]);
}
