extern crate std;

use super::*;

fn write32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn write64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

fn seal_header(header: &mut [u8]) {
    let len = u32_at(header, 12) as usize;
    write32(header, 16, 0);
    let sum = crc32(header[..len].iter().copied());
    write32(header, 16, sum);
}

fn make_header(geometry: Geometry, location: CopyLocation, entries: &[u8]) -> std::vec::Vec<u8> {
    let mut header = std::vec![0; geometry.block_bytes as usize];
    let last = geometry.block_count - 1;
    let blocks = (entries.len() as u64).div_ceil(u64::from(geometry.block_bytes));
    let (current, alternate, array) = match location {
        CopyLocation::Primary => (1, last, 2),
        CopyLocation::Backup => (last, 1, last - blocks),
    };
    header[..8].copy_from_slice(b"EFI PART");
    write32(&mut header, 8, 0x0001_0000);
    write32(&mut header, 12, HEADER_BYTES as u32);
    write64(&mut header, 24, current);
    write64(&mut header, 32, alternate);
    write64(&mut header, 40, 2 + blocks);
    write64(&mut header, 48, last - blocks - 1);
    header[56] = 1;
    write64(&mut header, 72, array);
    write32(&mut header, 80, (entries.len() / 128) as u32);
    write32(&mut header, 84, 128);
    write32(&mut header, 88, crc32(entries.iter().copied()));
    seal_header(&mut header);
    header
}

fn set_entry(entries: &mut [u8], index: usize, unique: u8, from: u64, to: u64) {
    let entry = &mut entries[index * 128..][..128];
    entry[0] = 1;
    entry[16] = unique;
    write64(entry, 32, from);
    write64(entry, 40, to);
}

#[test]
fn crc_known_answer() {
    assert_eq!(crc32(b"123456789".iter().copied()), 0xcbf4_3926);
}

#[test]
fn primary_and_backup_find_sparse_unsorted_partitions_on_both_sector_sizes() {
    for sector in [512, 4096] {
        let geometry = Geometry::new(sector, 1 << 36).unwrap();
        let mut entries = [0; MIN_ARRAY_BYTES];
        set_entry(&mut entries, 0, 1, 1 << 34, (1 << 34) + 1);
        set_entry(&mut entries, 127, 2, 100, 100);
        for location in [CopyLocation::Primary, CopyLocation::Backup] {
            let raw = make_header(geometry, location, &entries);
            let header = Header::parse(geometry, location, &raw).unwrap();
            let array_len = MIN_ARRAY_BYTES as u64 / u64::from(sector);
            let start = match location {
                CopyLocation::Primary => 2,
                CopyLocation::Backup => geometry.block_count - 1 - array_len,
            };
            assert_eq!(header.entry_lbas(), start..start + array_len);
            let table = header.partitions(&entries).unwrap();
            let mut parts = table.iter();
            assert_eq!(parts.next().unwrap().lbas(), (1 << 34)..=(1 << 34) + 1);
            assert_eq!(parts.next().unwrap().slot, 128);
            assert_eq!(parts.next(), None);
        }
    }
}

#[test]
fn supports_padded_arrays_without_including_padding_in_crc() {
    let geometry = Geometry::new(4096, 256).unwrap();
    let location = CopyLocation::Primary;
    let mut data = [0; MIN_ARRAY_BYTES + 4096];
    let length = MIN_ARRAY_BYTES + 128;
    set_entry(&mut data, 128, 1, 100, 100);
    data[length..].fill(0xaa);
    let raw = make_header(geometry, location, &data[..length]);
    let header = Header::parse(geometry, location, &raw).unwrap();
    assert_eq!(
        header
            .partitions(&data)
            .unwrap()
            .iter()
            .next()
            .unwrap()
            .slot,
        129
    );
    assert_eq!(
        header.partitions(&data[..length - 1]).err(),
        Some(Error::EntryBytes)
    );
    let mut corrupt = data;
    corrupt[0] ^= 1;
    assert_eq!(header.partitions(&corrupt).err(), Some(Error::EntryCrc));
}

#[test]
fn rejects_corrupt_and_out_of_bounds_headers() {
    let geometry = Geometry::new(512, 4096).unwrap();
    let location = CopyLocation::Primary;
    let raw = make_header(geometry, location, &[0; MIN_ARRAY_BYTES]);
    for length in 0..512 {
        assert_eq!(
            Header::parse(geometry, location, &raw[..length]).err(),
            Some(Error::Header)
        );
    }
    let mut changed = raw.clone();
    changed[56] ^= 1;
    assert_eq!(
        Header::parse(geometry, location, &changed).err(),
        Some(Error::HeaderCrc)
    );
    for (offset, value) in [
        (24, 2),
        (32, 0),
        (40, 1),
        (48, 4095),
        (72, 1),
        (72, 3),
        (72, u64::MAX),
    ] {
        let mut changed = raw.clone();
        write64(&mut changed, offset, value);
        seal_header(&mut changed);
        assert_eq!(
            Header::parse(geometry, location, &changed).err(),
            Some(Error::Layout)
        );
    }
    for (offset, value) in [(80, 0), (80, u32::MAX), (84, 136), (84, 1 << 31)] {
        let mut changed = raw.clone();
        write32(&mut changed, offset, value);
        seal_header(&mut changed);
        assert_eq!(
            Header::parse(geometry, location, &changed).err(),
            Some(Error::EntryShape)
        );
    }
    assert_eq!(Geometry::new(511, 4096), Err(Error::Geometry));
    assert_eq!(Geometry::new(512, 1), Err(Error::Geometry));
}

#[test]
fn rejects_reversed_outside_duplicate_and_overlapping_partition_records() {
    let geometry = Geometry::new(512, 4096).unwrap();
    let location = CopyLocation::Primary;
    for (guid, first, last, error) in [
        (2, 40, 39, Error::PartitionRange),
        (2, 33, 35, Error::PartitionRange),
        (2, 200, 4095, Error::PartitionRange),
        (0, 70, 90, Error::PartitionGuid),
        (1, 70, 90, Error::PartitionGuid),
        (2, 60, 90, Error::PartitionOverlap),
        (2, 49, 50, Error::PartitionOverlap),
    ] {
        let mut entries = [0; MIN_ARRAY_BYTES];
        set_entry(&mut entries, 0, 1, 50, 60);
        set_entry(&mut entries, 127, guid, first, last);
        let raw = make_header(geometry, location, &entries);
        let header = Header::parse(geometry, location, &raw).unwrap();
        assert_eq!(header.partitions(&entries).err(), Some(error));
    }
}

#[test]
fn accepts_short_arrays_when_both_reserved_areas_meet_the_uefi_minimum() {
    let geometry = Geometry::new(512, 4096).unwrap();
    let location = CopyLocation::Primary;
    let mut entries = [0; 128];
    set_entry(&mut entries, 0, 1, 50, 60);
    let mut raw = make_header(geometry, location, &entries);

    write64(&mut raw, 40, 34);
    write64(&mut raw, 48, 4062);
    seal_header(&mut raw);
    let header = Header::parse(geometry, location, &raw).unwrap();
    assert_eq!(header.entry_lbas(), 2..3);
    assert_eq!(
        header
            .partitions(&entries)
            .unwrap()
            .iter()
            .next()
            .unwrap()
            .lbas(),
        50..=60
    );

    write64(&mut raw, 40, 33);
    seal_header(&mut raw);
    assert_eq!(
        Header::parse(geometry, location, &raw).err(),
        Some(Error::Layout)
    );
}
