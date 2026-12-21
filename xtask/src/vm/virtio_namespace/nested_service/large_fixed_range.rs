//! Independent host-only oracle for a provisional 32 MiB ordinary fixture.

use super::*;
use bnix_gpt::block::{self, BlockDevice, Copies};
use bnix_rootfs::{
    Checkpoint,
    commit::WritableBlockDevice,
    file::{Access, Credentials},
    file_write, inventory,
    mounted::{MountedVolume, ReadScratch},
    volume_read::{Limits, PathScratch},
    writable_mount::{LookupScratch, WritableMount, WriteOptions},
};
use std::{convert::Infallible, num::NonZeroU32, ops::Range};

const TAG: u8 = 0x42;
const BLOCKS: usize = 73_728;
const LAST: u64 = 69_695;
const WIDTH: usize = super::super::SECTOR;
const LENGTH: usize = 32 * 1024 * 1024;
const HALF: usize = LENGTH / 2;
const HIGH: u64 = 36_000;
const LOW: u64 = 256;
const EMPTY: Extent = Extent { start: 0, end: 0 };
const OWNER: Credentials = Credentials {
    uid: 1001,
    gid: 2002,
};
const PATH: &str = "docs/notes/report";
const CHANGED: [u64; 5] = [0, 15, 16, 17, 18];
const PATCH: &[u8] = b"RANGE";
const INITIAL_SHA256: &str = "dbac976f801939c167c51574d2eacdc7f59d0f0da1995cef3f6a4920c21817a0";
const PUBLISHED_SHA256: &str = "5afa179ef1313a273ac7261904451783996b6dd6874de8e9f987f349ae8b1d08";
const ORIGINAL_CRC: u32 = 0x9c53_30a8;
const PUBLISHED_CRC: u32 = 0xf7a1_83e7;

fn original_byte(offset: usize) -> u8 {
    let position = offset % HALF;
    let salt = if offset < HALF { 0x42 } else { 0xb7 };
    (position as u8)
        .wrapping_mul(17)
        .wrapping_add((position >> 9) as u8)
        .wrapping_add(salt)
}

fn image() -> Vec<u8> {
    let g = geometry(LAST);
    let mut disk = super::super::partitioned_image(BLOCKS, 64, LAST, guid(TAG, 0), guid(TAG, 2));
    root(&mut disk, g, 2, 5).unwrap();
    root(&mut disk, g, 3, 5).unwrap();
    leaf(
        &mut disk,
        4,
        1,
        &[
            record("docs", 2, Kind::Directory),
            record("sibling", 5, Kind::File),
        ],
    )
    .unwrap();
    index(&mut disk, g, 5, 10).unwrap();
    child_descriptor(&mut disk, g, 6, directory_identity(2, 0o710), 1, 7).unwrap();
    leaf(&mut disk, 7, 2, &[record("notes", 3, Kind::Directory)]).unwrap();
    child_descriptor(&mut disk, g, 8, directory_identity(3, 0o700), 2, 9).unwrap();
    leaf(&mut disk, 9, 3, &[record("report", 4, Kind::File)]).unwrap();
    inode::encode(
        g,
        10,
        file_metadata(4, 0o660, LENGTH as u64),
        &[extent(HIGH, 32768), extent(LOW, 32768)],
        sector(&mut disk, 10),
    )
    .unwrap();
    file(&mut disk, g, 13, file_metadata(5, 0o640, 5), extent(14, 1)).unwrap();
    sector(&mut disk, 14)[..5].copy_from_slice(b"guard");
    for (fragment, start) in [HIGH, LOW].into_iter().enumerate() {
        for block in 0..32768_u64 {
            for (index, byte) in sector(&mut disk, start + block).iter_mut().enumerate() {
                *byte = original_byte(fragment * HALF + block as usize * WIDTH + index);
            }
        }
    }
    for (lba, marker) in [
        (HIGH - 1, 0x91),
        (HIGH + 32768, 0x92),
        (LOW - 1, 0x93),
        (LOW + 32768, 0x94),
    ] {
        sector(&mut disk, lba).fill(marker);
    }
    checkpoint(&mut disk, g, guid(TAG, 3), 0, 7, 2).unwrap();
    checkpoint(&mut disk, g, guid(TAG, 3), 1, 12, 3).unwrap();
    disk
}

fn expected_publication(disk: &mut [u8]) {
    let g = geometry(LAST);
    let first: [u8; WIDTH] = sector(disk, HIGH).try_into().unwrap();
    sector(disk, 15).copy_from_slice(&first);
    sector(disk, 15)[75..80].copy_from_slice(PATCH);
    inode::encode(
        g,
        16,
        file_metadata(4, 0o660, LENGTH as u64),
        &[extent(15, 1), extent(HIGH + 1, 32767), extent(LOW, 32768)],
        sector(disk, 16),
    )
    .unwrap();
    index(disk, g, 17, 16).unwrap();
    root(disk, g, 18, 17).unwrap();
    checkpoint(disk, g, guid(TAG, 3), 0, 13, 18).unwrap();
}

#[derive(Debug, Eq, PartialEq)]
enum Event {
    Write(u64),
    Flush,
}

struct Disk {
    image: Vec<u8>,
    whole_disk: bool,
    events: Vec<Event>,
}

impl BlockDevice for Disk {
    type Error = Infallible;
    fn geometry(&self) -> Geometry {
        if self.whole_disk {
            Geometry::new(WIDTH as u32, BLOCKS as u64).unwrap()
        } else {
            geometry(LAST)
        }
    }
    fn read_blocks(
        &mut self,
        range: Range<u64>,
        output: &mut [u8],
    ) -> std::result::Result<usize, Self::Error> {
        assert!(range.start < range.end && range.end <= self.geometry().block_count());
        let base = if self.whole_disk { 0 } else { 64 };
        let start = (base + range.start) as usize * WIDTH;
        let end = (base + range.end) as usize * WIDTH;
        output.copy_from_slice(&self.image[start..end]);
        Ok(output.len())
    }
}

impl WritableBlockDevice for Disk {
    fn write_block(&mut self, lba: u64, bytes: &[u8]) -> std::result::Result<usize, Self::Error> {
        assert!(!self.whole_disk && lba < self.geometry().block_count());
        sector(&mut self.image, lba).copy_from_slice(bytes);
        self.events.push(Event::Write(lba));
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::result::Result<(), Self::Error> {
        self.events.push(Event::Flush);
        Ok(())
    }
}

struct Lookup {
    root: [u8; WIDTH],
    extents: [Extent; 16],
    index: [Option<IndexEntry>; 8],
    sector: [u8; WIDTH],
    inode: [u8; WIDTH],
}
impl Lookup {
    fn scratch(&mut self) -> LookupScratch<'_> {
        LookupScratch {
            root: &mut self.root,
            path: PathScratch {
                extents: &mut self.extents,
                index: &mut self.index,
                sector: &mut self.sector,
                inode: &mut self.inode,
            },
            limits: Limits {
                directory_blocks: NonZeroU32::new(4).unwrap(),
                index_blocks: NonZeroU32::MIN,
                data_transfer: NonZeroU32::MIN,
            },
        }
    }
}

fn logical_crc(disk: &mut Disk, patched: bool) -> u32 {
    let mut root = [0; WIDTH];
    let mut reader = bnix_rootfs::volume_read::Reader::open(disk, guid(TAG, 3), &mut root).unwrap();
    let mut lookup = Lookup::new();
    let scratch = lookup.scratch();
    let file = reader
        .open_path(PATH, OWNER, scratch.path, scratch.limits)
        .unwrap();
    let mut crc = u32::MAX;
    let mut chunk = [0; 4096];
    for offset in (0..LENGTH).step_by(chunk.len()) {
        assert_eq!(
            reader
                .read_open(
                    &file,
                    offset as u64,
                    &mut chunk,
                    &mut [0; WIDTH],
                    &mut [0; WIDTH],
                    NonZeroU32::new(8).unwrap()
                )
                .unwrap(),
            chunk.len()
        );
        for (index, &byte) in chunk.iter().enumerate() {
            let position = offset + index;
            let expected = if patched && (75..80).contains(&position) {
                PATCH[position - 75]
            } else {
                original_byte(position)
            };
            assert_eq!(byte, expected, "logical byte {position}");
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
            }
        }
    }
    assert_eq!(
        reader
            .read_open(
                &file,
                LENGTH as u64,
                &mut chunk,
                &mut [0; WIDTH],
                &mut [0; WIDTH],
                NonZeroU32::MIN
            )
            .unwrap(),
        0
    );
    !crc
}

impl Lookup {
    fn new() -> Self {
        Self {
            root: [0; WIDTH],
            extents: [EMPTY; 16],
            index: [None; 8],
            sector: [0; WIDTH],
            inode: [0; WIDTH],
        }
    }
}

fn inventory_scan(disk: &mut Disk, current: Checkpoint, peer: Checkpoint) {
    let summary = inventory::scan(
        disk,
        current,
        Some(peer),
        inventory::Scratch {
            nodes: &mut [inventory::Node::default(); 8],
            jobs: &mut [inventory::DirectoryJob::default(); 2],
            claims: &mut [EMPTY; 32],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
        },
        4,
    )
    .unwrap();
    assert_eq!(
        (summary.directories, summary.files, summary.file_bytes),
        (3, 2, LENGTH as u64 + 5)
    );
}

#[test]
fn large_fixed_range_oracle_and_portable_publication_match_exact_bytes() {
    let mut disk = Disk {
        image: image(),
        whole_disk: true,
        events: Vec::new(),
    };
    let mut array = [0; 128 * 128];
    let mut backup = [0; 128 * 128];
    let gpt = block::discover(&mut disk, &mut [0; WIDTH], &mut array, &mut backup).unwrap();
    assert!(matches!(gpt.copies, Copies::Matched));
    assert_eq!(gpt.header.disk_guid(), guid(TAG, 0));
    assert_eq!(gpt.header.usable_lbas(), 34..=73694);
    let mut entries = gpt.table.iter();
    let entry = entries.next().unwrap();
    assert_eq!(
        (
            entry.unique_guid,
            entry.type_guid,
            entry.lbas(),
            entry.attributes
        ),
        (guid(TAG, 1), guid(TAG, 2), 64..=LAST, 0)
    );
    assert!(entries.next().is_none());
    disk.whole_disk = false;
    let initial_hash = sha256(&disk.image);
    let original_crc = logical_crc(&mut disk, false);
    assert_eq!(initial_hash, INITIAL_SHA256);
    assert_eq!(original_crc, ORIGINAL_CRC);
    let old: [[u8; WIDTH]; 5] = CHANGED.map(|lba| sector(&mut disk.image, lba).try_into().unwrap());
    expected_publication(&mut disk.image);
    let expected: [[u8; WIDTH]; 5] =
        CHANGED.map(|lba| sector(&mut disk.image, lba).try_into().unwrap());
    assert!(expected.iter().zip(old.iter()).all(|(a, b)| a != b));
    let final_hash = sha256(&disk.image);
    assert_eq!(final_hash, PUBLISHED_SHA256);
    for (lba, data) in CHANGED.into_iter().zip(old) {
        sector(&mut disk.image, lba).copy_from_slice(&data);
    }
    assert_eq!(sha256(&disk.image), initial_hash);
    let mut root = [0; WIDTH];
    let mut mount = WritableMount::<_, 1, 2>::mount(
        &mut disk,
        guid(TAG, 3),
        &mut root,
        inventory::Scratch {
            nodes: &mut [inventory::Node::default(); 8],
            jobs: &mut [inventory::DirectoryJob::default(); 2],
            claims: &mut [EMPTY; 32],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
        },
        4,
    )
    .unwrap();
    mount.register(id(1), OWNER).unwrap();
    let descriptor = mount
        .open_path(id(1), PATH, Access::ReadWrite, Lookup::new().scratch())
        .unwrap();
    let mut prefix = [0; 75];
    assert_eq!(
        mount
            .read(
                id(1),
                descriptor,
                &mut prefix,
                Lookup::new().scratch(),
                ReadScratch {
                    inode: &mut [0; WIDTH],
                    sector: &mut [0; WIDTH],
                    limit: NonZeroU32::MIN
                }
            )
            .unwrap(),
        75
    );
    assert!(
        prefix
            .into_iter()
            .enumerate()
            .all(|(i, byte)| byte == original_byte(i))
    );
    assert_eq!(
        mount
            .write_streaming_range_path(
                id(1),
                descriptor,
                PATCH,
                Lookup::new().scratch(),
                file_write::StreamScratch {
                    nodes: &mut [inventory::Node::default(); 8],
                    jobs: &mut [inventory::DirectoryJob::default(); 2],
                    current_claims: &mut [EMPTY; 32],
                    previous_claims: &mut [EMPTY; 32],
                    root: &mut [0; WIDTH],
                    leaf: &mut [0; WIDTH],
                    index: &mut [0; WIDTH],
                    inode: &mut [0; WIDTH],
                    new_index: &mut [0; WIDTH],
                    transfer: &mut [0; WIDTH],
                    stage: &mut [0; 2 * WIDTH]
                },
                WriteOptions {
                    pinned: &[],
                    inventory_budget: 4,
                    transfer: NonZeroU32::MIN
                }
            )
            .unwrap(),
        PATCH.len()
    );
    assert_eq!(
        (
            mount.checkpoint().generation.get(),
            mount.checkpoint().root_lba
        ),
        (13, 18)
    );
    mount.remove(id(1)).unwrap();
    mount.finish_release().unwrap();
    assert_eq!(
        disk.events,
        [
            Event::Write(15),
            Event::Write(16),
            Event::Write(17),
            Event::Write(18),
            Event::Flush,
            Event::Write(0),
            Event::Flush
        ]
    );
    assert_eq!(sha256(&disk.image), final_hash);
    for (lba, data) in CHANGED.into_iter().zip(expected) {
        assert_eq!(sector(&mut disk.image, lba), &data);
    }
    let current = Checkpoint::decode(geometry(LAST), sector(&mut disk.image, 0)).unwrap();
    let previous = Checkpoint::decode(geometry(LAST), sector(&mut disk.image, 1)).unwrap();
    assert_eq!(
        (
            current.generation.get(),
            current.root_lba,
            previous.generation.get(),
            previous.root_lba
        ),
        (13, 18, 12, 3)
    );
    inventory_scan(&mut disk, current, previous);
    inventory_scan(&mut disk, previous, current);
    let mut root = [0; WIDTH];
    {
        let mounted = MountedVolume::<_, 1, 1>::mount(
            &mut disk,
            guid(TAG, 3),
            &mut root,
            inventory::Scratch {
                nodes: &mut [inventory::Node::default(); 8],
                jobs: &mut [inventory::DirectoryJob::default(); 2],
                claims: &mut [EMPTY; 32],
                root: &mut [0; WIDTH],
                leaf: &mut [0; WIDTH],
                inode: &mut [0; WIDTH],
            },
            4,
        )
        .unwrap();
        assert_eq!(mounted.checkpoint(), current);
    }
    let patched_crc = logical_crc(&mut disk, true);
    assert_eq!(patched_crc, PUBLISHED_CRC);
    println!(
        "initial={initial_hash} final={final_hash} original_crc={original_crc:08x} patched_crc={patched_crc:08x}"
    );
}

// Exercise the same exclusive regular-file fixture boundary used by the VM
// runner, without enrolling a kernel storage profile or attaching a device.
fn create_large_fixed_range_disk(
    output: &Path,
    initial_only: bool,
) -> Result<crate::vm::virtio_write::Disk> {
    let original = image();
    let mut committed = original.clone();
    if !initial_only {
        expected_publication(&mut committed);
    }
    crate::vm::virtio_write::Disk::create_with_geometry(output, &original, committed, BLOCKS)
}

#[test]
fn large_fixed_range_disposable_media_uses_pinned_whole_image_oracles() {
    use std::{
        fs,
        io::{Seek, SeekFrom, Write},
        time::{SystemTime, UNIX_EPOCH},
    };
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let output = std::env::temp_dir().join(format!(
        "bnix-large-fixed-range-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir(&output).unwrap();
    println!("disposable fixture directory={}", output.display());
    let writable = create_large_fixed_range_disk(&output, false).unwrap();
    let metadata = fs::symlink_metadata(writable.path()).unwrap();
    assert!(metadata.file_type().is_file());
    assert_eq!(metadata.len(), (BLOCKS * WIDTH) as u64);
    let mut expected = fs::read(writable.path()).unwrap();
    assert_eq!(sha256(&expected), INITIAL_SHA256);
    assert!(writable.verify_committed().is_err());
    expected_publication(&mut expected);
    assert_eq!(sha256(&expected), PUBLISHED_SHA256);

    // Publish only independently encoded fixture bytes using the same order
    // as the eventual guest workload, then close and independently reopen.
    // This models host file publication, not a native VirtIO execution.
    let mut file = fs::OpenOptions::new()
        .write(true)
        .open(writable.path())
        .unwrap();
    let mut write = |file: &mut fs::File, relative_lba| {
        file.seek(SeekFrom::Start((64 + relative_lba) * WIDTH as u64))
            .unwrap();
        file.write_all(sector(&mut expected, relative_lba)).unwrap();
    };
    for lba in 15..=18 {
        write(&mut file, lba);
    }
    file.sync_all().unwrap();
    write(&mut file, 0);
    file.sync_all().unwrap();
    drop(file);
    writable.verify_committed().unwrap();
    assert_eq!(
        sha256(&fs::read(writable.path()).unwrap()),
        PUBLISHED_SHA256
    );
    drop(expected);

    let initial_only = create_large_fixed_range_disk(&output, true).unwrap();
    assert_ne!(initial_only.path(), writable.path());
    let metadata = fs::symlink_metadata(initial_only.path()).unwrap();
    assert!(metadata.file_type().is_file());
    assert_eq!(metadata.len(), (BLOCKS * WIDTH) as u64);
    initial_only.verify_committed().unwrap();
    assert_eq!(
        sha256(&fs::read(initial_only.path()).unwrap()),
        INITIAL_SHA256
    );

    // Remove only the two files and directories created exclusively above.
    // A failed assertion retains the disposable directory for diagnosis.
    for disk in [writable, initial_only] {
        fs::remove_file(disk.path()).unwrap();
        fs::remove_dir(disk.path().parent().unwrap()).unwrap();
    }
    fs::remove_dir(output).unwrap();
}
