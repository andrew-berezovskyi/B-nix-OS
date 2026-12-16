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
    assert_eq!(Geometry::new(512, 0), Err(Error::Geometry));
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

use block::{BlockDevice, Copies, CopyError, DiscoveryError, discover};

struct FixtureDevice {
    geometry: Geometry,
    bytes: std::vec::Vec<u8>,
    fail_at: Option<u64>,
    short_at: Option<u64>,
    reads: std::vec::Vec<Range<u64>>,
}

impl FixtureDevice {
    fn new() -> Self {
        let geometry = Geometry::new(512, 1024).unwrap();
        let mut disk = Self {
            geometry,
            bytes: std::vec![0; geometry.block_bytes() as usize * geometry.block_count() as usize],
            fail_at: None,
            short_at: None,
            reads: std::vec::Vec::new(),
        };
        disk.write_copy(CopyLocation::Primary, 100);
        disk.write_copy(CopyLocation::Backup, 100);
        disk
    }

    fn write_copy(&mut self, location: CopyLocation, first: u64) {
        let mut bytes = [0; MIN_ARRAY_BYTES];
        set_entry(&mut bytes, 0, 1, first, first + 1);
        let header = make_header(self.geometry, location, &bytes);
        let size = self.geometry.block_bytes() as usize;
        let header_start = self.geometry.header_lba(location) as usize * size;
        self.bytes[header_start..][..size].copy_from_slice(&header);
        let array_start = u64_at(&header, 72) as usize * size;
        self.bytes[array_start..][..bytes.len()].copy_from_slice(&bytes);
    }
}

impl BlockDevice for FixtureDevice {
    type Error = u8;

    fn geometry(&self) -> Geometry {
        self.geometry
    }

    fn read_blocks(&mut self, lbas: Range<u64>, bytes: &mut [u8]) -> Result<usize, Self::Error> {
        let block = self.geometry.block_bytes() as usize;
        assert!(lbas.start < lbas.end && lbas.end <= self.geometry.block_count());
        assert_eq!(bytes.len(), (lbas.end - lbas.start) as usize * block);
        self.reads.push(lbas.clone());
        if self.fail_at == Some(lbas.start) {
            return Err(9);
        }
        let mut data = &self.bytes[lbas.start as usize * block..lbas.end as usize * block];
        if self.short_at == Some(lbas.start) {
            data = &data[..data.len() - 1];
        }
        bytes[..data.len()].copy_from_slice(data);
        Ok(data.len())
    }
}

#[test]
fn discovery_checks_both_copies_using_exact_lba_reads() {
    let mut disk = FixtureDevice::new();
    let mut primary = [0; MIN_ARRAY_BYTES];
    let mut backup = [0; MIN_ARRAY_BYTES];
    let found = discover(&mut disk, &mut [0; 512], &mut primary, &mut backup).unwrap();
    assert_eq!(found.copies, Copies::Matched);
    assert_eq!(found.table.iter().next().unwrap().lbas(), 100..=101);
    assert_eq!(disk.reads, [1..2, 2..34, 1023..1024, 991..1023]);

    disk.write_copy(CopyLocation::Backup, 200);
    assert_eq!(
        discover(&mut disk, &mut [0; 512], &mut primary, &mut backup).err(),
        Some(DiscoveryError::InconsistentCopies)
    );
}

#[test]
fn discovery_retains_errors_when_falling_back_to_either_copy() {
    let mut disk = FixtureDevice::new();
    let mut primary = [0; MIN_ARRAY_BYTES];
    let mut backup = [0; MIN_ARRAY_BYTES];
    disk.bytes[2 * 512] ^= 1;
    let found = discover(&mut disk, &mut [0; 512], &mut primary, &mut backup).unwrap();
    assert_eq!(found.table.iter().next().unwrap().lbas(), 100..=101);
    assert_eq!(
        found.copies,
        Copies::BackupOnly {
            primary: CopyError::Format(Error::EntryCrc)
        }
    );

    disk.fail_at = Some(1023);
    assert_eq!(
        discover(&mut disk, &mut [0; 512], &mut primary, &mut backup).err(),
        Some(DiscoveryError::BothInvalid {
            primary: CopyError::Format(Error::EntryCrc),
            backup: CopyError::Read(9)
        })
    );

    disk.write_copy(CopyLocation::Primary, 100);
    disk.fail_at = None;
    disk.short_at = Some(991);
    let found = discover(&mut disk, &mut [0; 512], &mut primary, &mut backup).unwrap();
    assert_eq!(
        found.copies,
        Copies::PrimaryOnly {
            backup: CopyError::ReadLength {
                expected: MIN_ARRAY_BYTES,
                actual: MIN_ARRAY_BYTES - 1
            }
        }
    );
}

#[test]
fn discovery_stops_before_reads_without_sufficient_buffers() {
    let mut disk = FixtureDevice::new();
    let mut primary = [0; MIN_ARRAY_BYTES - 1];
    assert_eq!(
        discover(&mut disk, &mut [0; 511], &mut primary, &mut []).err(),
        Some(DiscoveryError::HeaderBuffer { required: 512 })
    );
    assert!(disk.reads.is_empty());
    assert_eq!(
        discover(&mut disk, &mut [0; 512], &mut primary, &mut []).err(),
        Some(DiscoveryError::ArrayBuffer {
            location: CopyLocation::Primary,
            required: MIN_ARRAY_BYTES
        })
    );
    assert_eq!(disk.reads.len(), 1);
    assert_eq!(disk.reads[0], 1..2);
}

use block::{
    TransferError,
    partition::{Error as ViewError, PartitionDevice},
};
use core::cell::Cell;

fn partition(first_lba: u64, last_lba: u64) -> Partition {
    Partition {
        slot: 1,
        type_guid: [1; 16],
        unique_guid: [2; 16],
        first_lba,
        last_lba,
        attributes: 0,
    }
}

#[test]
fn partition_view_translates_first_and_last_sectors_without_escaping() {
    let mut disk = FixtureDevice::new();
    disk.bytes[100 * 512..101 * 512].fill(0xa1);
    disk.bytes[102 * 512..103 * 512].fill(0xcb);
    let mut view = PartitionDevice::new(&mut disk, partition(100, 102)).unwrap();
    assert_eq!(view.geometry(), Geometry::new(512, 3).unwrap());
    let mut buffer = [0; 512];
    assert_eq!(view.read_blocks(0..1, &mut buffer), Ok(512));
    assert_eq!(buffer, [0xa1; 512]);
    assert_eq!(view.read_blocks(2..3, &mut buffer), Ok(512));
    assert_eq!(buffer, [0xcb; 512]);
    assert_eq!(
        view.read_blocks(2..4, &mut buffer),
        Err(ViewError::ReadRange)
    );
    assert_eq!(view.read_blocks(0..0, &mut []), Err(ViewError::ReadRange));
    assert_eq!(
        view.read_blocks(0..1, &mut [0; 511]),
        Err(ViewError::BufferLength)
    );
    assert_eq!(
        view.read_blocks(0..1, &mut [0; 513]),
        Err(ViewError::BufferLength)
    );
    assert_eq!(disk.reads, [100..101, 102..103]);
}

#[test]
fn partition_view_rejects_invalid_extents_and_retains_parent_errors() {
    let mut disk = FixtureDevice::new();
    assert!(matches!(
        PartitionDevice::new(&mut disk, partition(18, 17)),
        Err(ViewError::PartitionRange)
    ));
    assert!(matches!(
        PartitionDevice::new(&mut disk, partition(1023, 1024)),
        Err(ViewError::PartitionRange)
    ));

    disk.fail_at = Some(100);
    let mut view = PartitionDevice::new(&mut disk, partition(100, 100)).unwrap();
    assert_eq!(
        view.read_blocks(0..1, &mut [0; 512]),
        Err(ViewError::Transfer(TransferError::Read(9)))
    );
    disk.fail_at = None;
    disk.short_at = Some(100);
    let mut view = PartitionDevice::new(&mut disk, partition(100, 100)).unwrap();
    assert_eq!(view.geometry().block_count(), 1);
    assert_eq!(
        view.read_blocks(0..1, &mut [0; 512]),
        Err(ViewError::Transfer(TransferError::ReadLength {
            expected: 512,
            actual: 511
        }))
    );
    assert_eq!(
        discover(&mut view, &mut [0; 512], &mut [], &mut []).err(),
        Some(DiscoveryError::Geometry)
    );
    assert_eq!(disk.reads, [100..101, 100..101]);
}

struct SparseDisk<'a> {
    geometry: &'a Cell<Geometry>,
    reads: std::vec::Vec<Range<u64>>,
}

impl BlockDevice for SparseDisk<'_> {
    type Error = u8;

    fn geometry(&self) -> Geometry {
        self.geometry.get()
    }

    fn read_blocks(&mut self, lbas: Range<u64>, bytes: &mut [u8]) -> Result<usize, u8> {
        self.reads.push(lbas);
        bytes.fill(0);
        Ok(bytes.len())
    }
}

#[test]
fn partition_view_handles_high_lbas_overflow_and_geometry_changes() {
    let geometry = Cell::new(Geometry::new(4096, u64::MAX).unwrap());
    let mut disk = SparseDisk {
        geometry: &geometry,
        reads: std::vec::Vec::new(),
    };
    let mut view = PartitionDevice::new(&mut disk, partition(u64::MAX - 4, u64::MAX - 1)).unwrap();
    assert_eq!(view.read_blocks(3..4, &mut [0; 4096]), Ok(4096));
    geometry.set(Geometry::new(512, u64::MAX).unwrap());
    assert_eq!(
        view.read_blocks(0..1, &mut [0; 4096]),
        Err(ViewError::GeometryChanged)
    );
    assert_eq!(disk.reads.len(), 1);
    assert_eq!(disk.reads[0], (u64::MAX - 1)..u64::MAX);

    let mut view = PartitionDevice::new(&mut disk, partition(0, u64::MAX - 1)).unwrap();
    assert_eq!(
        view.read_blocks(0..u64::MAX, &mut []),
        Err(ViewError::BufferLength)
    );
    assert_eq!(disk.reads.len(), 1);
}
