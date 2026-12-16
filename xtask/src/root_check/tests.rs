use super::*;
use bnix_rootfs::{
    Checkpoint,
    directory::{self, Entry},
    inode::{self, Metadata},
    inode_index::{self, Entry as IndexEntry},
    space::Extent,
    volume::{self, RootDirectory},
};

const SECTOR: usize = 512;
const FILES: usize = 1000;
const VOLUME: [u8; 16] = [7; 16];

struct Memory(Vec<u8>);

impl Memory {
    fn sector(&mut self, lba: u64) -> &mut [u8] {
        let start = lba as usize * SECTOR;
        &mut self.0[start..start + SECTOR]
    }
}

impl BlockDevice for Memory {
    type Error = io::Error;

    fn geometry(&self) -> Geometry {
        Geometry::new(SECTOR as u32, (self.0.len() / SECTOR) as u64).unwrap()
    }

    fn read_blocks(&mut self, range: Range<u64>, bytes: &mut [u8]) -> io::Result<usize> {
        assert_eq!(range.start + 1, range.end);
        bytes.copy_from_slice(self.sector(range.start));
        Ok(bytes.len())
    }
}

fn fixture(alias: bool) -> Memory {
    let mut image = Memory(vec![0; 2048 * SECTOR]);
    let geometry = image.geometry();
    let root_id = NonZeroU64::MIN;
    let names = (0..FILES)
        .map(|file| format!("file-{file:04}"))
        .collect::<Vec<_>>();
    let records = names
        .iter()
        .enumerate()
        .map(|(index, name)| Entry {
            inode: NonZeroU64::new(index as u64 + 2).unwrap(),
            kind: Kind::File,
            name,
        })
        .collect::<Vec<_>>();
    let indexed = records
        .iter()
        .enumerate()
        .map(|(index, record)| IndexEntry {
            inode: record.inode,
            metadata_lba: 128 + index as u64,
        })
        .collect::<Vec<_>>();

    let leaves = Extent {
        start: 4,
        end: 4 + FILES.div_ceil(24) as u64,
    };
    let indexes = Extent {
        start: 64,
        end: 64 + FILES.div_ceil(28) as u64,
    };
    for (lba, entries) in (leaves.start..leaves.end).zip(records.chunks(24)) {
        directory::encode(root_id, entries, image.sector(lba)).unwrap();
    }
    for (lba, entries) in (indexes.start..indexes.end).zip(indexed.chunks(28)) {
        inode_index::encode(geometry, lba, entries, image.sector(lba)).unwrap();
    }
    for (index, entry) in indexed.iter().enumerate() {
        let data_lba = if alias && index == 1 {
            1200
        } else {
            1200 + index as u64
        };
        let extents = [Extent {
            start: data_lba,
            end: data_lba + 1,
        }];
        let populated = index < 2;
        inode::encode(
            geometry,
            entry.metadata_lba,
            Metadata {
                inode: entry.inode,
                len_bytes: u64::from(populated),
                uid: 0,
                gid: 0,
                mode: 0o600,
            },
            if populated { &extents } else { &[] },
            image.sector(entry.metadata_lba),
        )
        .unwrap();
    }
    for (slot, root_lba) in [(0, 2), (1, 3)] {
        let root = image.sector(root_lba);
        volume::encode(
            geometry,
            root_lba,
            RootDirectory {
                inode: root_id,
                uid: 0,
                gid: 0,
                mode: 0o700,
            },
            &[leaves],
            &[indexes],
            root,
        )
        .unwrap();
        let checkpoint = Checkpoint {
            volume: VOLUME,
            generation: NonZeroU64::new(slot + 1).unwrap(),
            root_lba,
            root_checksum: crc32(root),
        };
        checkpoint.encode(geometry, image.sector(slot)).unwrap();
    }
    image
}

#[test]
fn checks_all_one_thousand_inodes_and_reports_checkpoint_fallback() {
    let mut image = fixture(false);
    let report = check(&mut image, VOLUME).unwrap();
    assert_eq!(
        (
            report.slot,
            report.generation.get(),
            report.files,
            report.file_bytes
        ),
        (1, 2, 1000, 2)
    );
    assert_eq!(report.owned_blocks, 1084);
    image.sector(1)[60] ^= 1;
    let report = check(&mut image, VOLUME).unwrap();
    assert_eq!(
        (report.slot, report.generation.get(), report.files),
        (0, 1, 1000)
    );
    assert!(report.other.contains("Checksum"));
}

#[test]
fn refuses_shared_file_data_bad_directory_and_wrong_volume() {
    assert!(
        check(&mut fixture(true), VOLUME)
            .unwrap_err()
            .to_string()
            .contains("overlapping ownership")
    );
    let mut image = fixture(false);
    image.sector(4)[30] ^= 1;
    assert!(
        check(&mut image, VOLUME)
            .unwrap_err()
            .to_string()
            .contains("directory sector 4")
    );
    assert!(
        check(&mut image, [8; 16])
            .unwrap_err()
            .to_string()
            .contains("different volume ID")
    );
}

#[test]
fn rejects_non_regular_images_and_invalid_disk_byte_identifiers() {
    assert!(RawImage::open(&std::env::temp_dir(), 512).is_err());
    assert!(parse_id("00112233-4455-6677-8899-aabbccddeeff").is_err());
    let id = parse_id("00112233445566778899aabbccddeeff").unwrap();
    assert_eq!(id[0], 0);
    assert_eq!(id[15], 255);
}
