//! Real private regular-file mounted acceptance workload at portable scale.

use super::*;
use crate::{
    Checkpoint,
    directory::{self, Entry, Kind},
    file_write, inode_index, inventory,
    mounted::{MountedVolume, OwnershipSummary, ReadScratch},
    namespace_edit::{self, Creation, Removal},
    publication_guard::Snapshot,
    recover, root_checksum,
    volume::{self, RootDirectory},
    volume_read::{self, Limits, PathScratch},
    writable_mount::{Error as MountError, LookupScratch, WritableMount, WriteOptions},
};
use bnix_initramfs::crc32;
use bnix_vfs::Seek as FileSeek;

const BLOCKS: u64 = 131_072;
const LENGTH: usize = 32 * 1024 * 1024;
const DATA_BLOCKS: u64 = (LENGTH / WIDTH) as u64;
const HALF: usize = LENGTH / 2;
const OFFSET: u64 = HALF as u64 - 2;
const PATCH: &[u8; 5] = b"RANGE";
const INITIAL_CRC: u32 = 0x6a64_d240;
const FINAL_CRC: u32 = 0x514c_1624;
const FILES: usize = 1_015;
const LEAVES: u64 = 51;
const INDEX_PAGES: u64 = 35;
const FIRST_LEAF: u64 = 4;
const FIRST_INDEX: u64 = FIRST_LEAF + LEAVES;
const FIRST_METADATA: u64 = FIRST_INDEX + INDEX_PAGES;
const FIRST_FREE: u64 = FIRST_METADATA + FILES as u64;
const BUDGET: u32 = (LEAVES + INDEX_PAGES + 1) as u32;
const EMPTY: Extent = Extent { start: 0, end: 0 };
const VOLUME: [u8; 16] = [0x71; 16];
const OLD_DATA: [Extent; 2] = [
    Extent {
        start: 70_000,
        end: 102_768,
    },
    Extent {
        start: 2_000,
        end: 34_768,
    },
];
const GUARDS: [(Extent, u8); 4] = [
    (
        Extent {
            start: 1_999,
            end: 2_000,
        },
        0x47,
    ),
    (
        Extent {
            start: 34_768,
            end: 34_769,
        },
        0x48,
    ),
    (
        Extent {
            start: 69_999,
            end: 70_000,
        },
        0x49,
    ),
    (
        Extent {
            start: 102_768,
            end: 102_769,
        },
        0x4a,
    ),
];
const PINS: [Extent; 4] = [GUARDS[0].0, GUARDS[1].0, GUARDS[2].0, GUARDS[3].0];

fn id(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).unwrap()
}
fn extent(start: u64, end: u64) -> Extent {
    Extent { start, end }
}
fn geometry() -> Geometry {
    Geometry::new(WIDTH as u32, BLOCKS).unwrap()
}
fn root_identity() -> RootDirectory {
    RootDirectory {
        inode: id(1),
        uid: OWNER.uid,
        gid: OWNER.gid,
        mode: 0o750,
    }
}
fn sector_write(file: &mut File, lba: u64, sector: &[u8; WIDTH]) {
    assert!(lba < BLOCKS);
    file.seek(SeekFrom::Start(lba * WIDTH as u64)).unwrap();
    file.write_all(sector).unwrap();
}

/// Generate a full independent root directory, ordered global index and inode
/// inventory without using any namespace mutation or allocation operation.
fn initial_image() -> TemporaryImage {
    report_mode_image(0o640)
}

fn report_mode_image(mode: u16) -> TemporaryImage {
    let (image, mut file) = TemporaryImage::create().unwrap();
    file.set_len(BLOCKS * WIDTH as u64).unwrap();
    let g = geometry();
    let names: Vec<_> = (0..FILES - 1)
        .map(|ordinal| std::format!("f{ordinal:04}"))
        .collect();
    let mut entries: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(ordinal, name)| Entry {
            name,
            kind: Kind::File,
            inode: id(10 + ordinal as u64),
        })
        .collect();
    entries.push(Entry {
        name: "report",
        kind: Kind::File,
        inode: id(2),
    });
    let mut sector = [0; WIDTH];
    for (page, records) in entries.chunks(20).enumerate() {
        directory::encode(id(1), records, &mut sector).unwrap();
        sector_write(&mut file, FIRST_LEAF + page as u64, &sector);
    }
    let mut index = Vec::with_capacity(FILES);
    index.push(inode_index::Entry {
        inode: id(2),
        metadata_lba: FIRST_METADATA,
    });
    index.extend((0..FILES - 1).map(|ordinal| inode_index::Entry {
        inode: id(10 + ordinal as u64),
        metadata_lba: FIRST_METADATA + 1 + ordinal as u64,
    }));
    for (page, records) in index.chunks(29).enumerate() {
        let lba = FIRST_INDEX + page as u64;
        inode_index::encode(g, lba, records, &mut sector).unwrap();
        sector_write(&mut file, lba, &sector);
    }
    for entry in index {
        let large = entry.inode == id(2);
        inode::encode(
            g,
            entry.metadata_lba,
            inode::Metadata {
                inode: entry.inode,
                len_bytes: if large { LENGTH as u64 } else { 0 },
                uid: OWNER.uid,
                gid: OWNER.gid,
                mode: if large { mode } else { 0o640 },
            },
            if large { &OLD_DATA } else { &[] },
            &mut sector,
        )
        .unwrap();
        sector_write(&mut file, entry.metadata_lba, &sector);
    }
    for (slot, generation, root) in [(0, 7, 2), (1, 8, 3)] {
        volume::encode(
            g,
            root,
            root_identity(),
            &[extent(FIRST_LEAF, FIRST_INDEX)],
            &[extent(FIRST_INDEX, FIRST_METADATA)],
            &mut sector,
        )
        .unwrap();
        sector_write(&mut file, root, &sector);
        let checksum = root_checksum(&sector);
        Checkpoint {
            volume: VOLUME,
            generation: id(generation),
            root_lba: root,
            root_checksum: checksum,
        }
        .encode(g, &mut sector)
        .unwrap();
        sector_write(&mut file, slot, &sector);
    }
    for (guard, value) in GUARDS {
        sector_write(&mut file, guard.start, &[value; WIDTH]);
    }
    const BATCH: usize = 64 * 1024;
    let mut batch = vec![0; BATCH];
    for (fragment, range) in OLD_DATA.into_iter().enumerate() {
        file.seek(SeekFrom::Start(range.start * WIDTH as u64))
            .unwrap();
        for start in (fragment * HALF..(fragment + 1) * HALF).step_by(BATCH) {
            for (offset, byte) in batch.iter_mut().enumerate() {
                *byte = fixture_byte(start + offset);
            }
            file.write_all(&batch).unwrap();
        }
    }
    file.sync_all().unwrap();
    image
}

fn reopen(image: &TemporaryImage, writable: bool) -> RawImage {
    // The test alone created this exclusive private path. Every new owner
    // opens a fresh descriptor to the same ordinary regular file.
    assert!(fs::symlink_metadata(&image.path).unwrap().is_file());
    let file = OpenOptions::new()
        .read(true)
        .write(writable)
        .open(&image.path)
        .unwrap();
    assert_eq!(file.metadata().unwrap().len(), BLOCKS * WIDTH as u64);
    RawImage {
        file,
        geometry: geometry(),
        requests: Vec::new(),
        actions: Vec::new(),
    }
}

fn read_media(device: &mut RawImage, output: &mut [u8]) {
    device.file.seek(SeekFrom::Start(0)).unwrap();
    device.file.read_exact(output).unwrap();
}

struct Retained {
    state: Snapshot,
    current: Vec<Extent>,
    previous: Vec<Extent>,
}
fn scan(
    device: &mut RawImage,
    selected: Checkpoint,
    peer: Checkpoint,
) -> (inventory::Summary, Vec<Extent>) {
    let mut claims = vec![EMPTY; FILES * 2];
    let summary = inventory::scan(
        device,
        selected,
        Some(peer),
        inventory::Scratch {
            nodes: &mut vec![inventory::Node::default(); FILES + 1],
            jobs: &mut [inventory::DirectoryJob::default(); 1],
            claims: &mut claims,
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
        },
        BUDGET,
    )
    .unwrap();
    claims.truncate(summary.extent_count);
    (summary, claims)
}
#[test]
fn inventory_rejects_cross_page_alias_and_orphan_then_reuses_nodes() {
    let image = initial_image();
    let mut disk = reopen(&image, true);
    let state = recover(&mut disk, &mut [0; WIDTH]).unwrap();
    let peer = state.other.unwrap();
    let last = FIRST_LEAF + LEAVES - 1;
    let mut original = [0; WIDTH];
    disk.file
        .seek(SeekFrom::Start(last * WIDTH as u64))
        .unwrap();
    disk.file.read_exact(&mut original).unwrap();
    let mut nodes = vec![inventory::Node::default(); FILES];
    let mut rescan = |disk: &mut RawImage| {
        inventory::scan(
            disk,
            state.checkpoint,
            Some(peer),
            inventory::Scratch {
                nodes: &mut nodes,
                jobs: &mut [inventory::DirectoryJob::default(); 1],
                claims: &mut vec![EMPTY; FILES * 2],
                root: &mut [0; WIDTH],
                leaf: &mut [0; WIDTH],
                inode: &mut [0; WIDTH],
            },
            BUDGET,
        )
    };
    assert_eq!(rescan(&mut disk).unwrap().files, FILES);
    // Inode 10 is already linked on page one. Referencing only inode 2
    // instead leaves the other records from the last leaf orphaned.
    for inode in [id(10), id(2)] {
        let mut leaf = [0; WIDTH];
        directory::encode(
            id(1),
            &[Entry {
                name: "report",
                kind: Kind::File,
                inode,
            }],
            &mut leaf,
        )
        .unwrap();
        sector_write(&mut disk.file, last, &leaf);
        let error = rescan(&mut disk).unwrap_err();
        if inode == id(10) {
            assert!(matches!(error, inventory::Error::Reference(key) if key == inode));
        } else {
            assert!(matches!(error, inventory::Error::Orphan));
        }
    }
    sector_write(&mut disk.file, last, &original);
    assert_eq!(rescan(&mut disk).unwrap().files, FILES);
}

fn verify_inventory(
    device: &mut RawImage,
    expected_generation: u64,
    files: usize,
    peer_files: usize,
) -> Retained {
    let recovered = recover(device, &mut [0; WIDTH]).unwrap();
    let state = Snapshot {
        slot: recovered.slot,
        current: recovered.checkpoint,
        previous: recovered.other.unwrap(),
    };
    assert_eq!(state.current.generation, id(expected_generation));
    assert_eq!(state.previous.generation, id(expected_generation - 1));
    assert_eq!(state.current.volume, VOLUME);
    assert_eq!(state.previous.volume, VOLUME);
    assert_eq!(state.slot, 1 ^ ((expected_generation - 8) & 1) as u8);
    let (summary, current) = scan(device, state.current, state.previous);
    let (peer, previous) = scan(device, state.previous, state.current);
    for (summary, checkpoint, files) in [
        (&summary, state.current, files),
        (&peer, state.previous, peer_files),
    ] {
        let index_pages = INDEX_PAGES + u64::from(checkpoint.generation.get() >= 10);
        assert_eq!(
            (
                summary.directories,
                summary.files,
                summary.file_bytes,
                summary.owned_blocks
            ),
            (
                1,
                files,
                LENGTH as u64,
                4 + LEAVES + index_pages + files as u64 + DATA_BLOCKS
            )
        );
    }
    Retained {
        state,
        current,
        previous,
    }
}

/// The full checkpoint pair and claims are produced by independent complete
/// scans before each operation. Only newly reserved sectors and the inactive
/// checkpoint may change, and the final root must be the last staged sector.
fn verify_publication(
    device: &mut RawImage,
    shadow: &mut [u8],
    before: Retained,
    stage: &[u64],
    files: usize,
    peer_files: usize,
) -> Checkpoint {
    use ImageAction::{Flush, Write};
    let inactive = u64::from(1 - before.state.slot);
    let actions: Vec<_> = stage
        .iter()
        .copied()
        .map(Write)
        .chain([Flush, Write(inactive), Flush])
        .collect();
    assert_eq!(device.actions, actions);
    for (position, &lba) in stage.iter().enumerate() {
        assert!(lba >= 2 && !stage[..position].contains(&lba));
        assert!(
            !before
                .current
                .iter()
                .chain(&before.previous)
                .chain(&PINS)
                .any(|extent| (extent.start..extent.end).contains(&lba)),
            "retained staging sector {lba}"
        );
    }
    let after = verify_inventory(
        device,
        before.state.current.generation.get() + 1,
        files,
        peer_files,
    );
    assert_eq!(after.state.previous, before.state.current);
    assert_eq!(after.state.current.root_lba, *stage.last().unwrap());
    assert_eq!(u64::from(after.state.slot), inactive);
    // Read every sector, update the same expected snapshot for completed
    // authorized writes, and compare every other byte independently.
    const BATCH: usize = 64 * 1024;
    let mut block = vec![0; BATCH];
    device.file.seek(SeekFrom::Start(0)).unwrap();
    for (batch, expected) in shadow.chunks_exact_mut(BATCH).enumerate() {
        device.file.read_exact(&mut block).unwrap();
        for (offset, (actual, prior)) in block
            .chunks_exact(WIDTH)
            .zip(expected.chunks_exact_mut(WIDTH))
            .enumerate()
        {
            let lba = (batch * (BATCH / WIDTH) + offset) as u64;
            if lba == inactive || stage.contains(&lba) {
                prior.copy_from_slice(actual);
            } else {
                assert_eq!(actual, prior, "unaffected sector {lba}");
            }
        }
    }
    after.state.current
}

struct Buffers {
    nodes: Vec<inventory::Node>,
    jobs: [inventory::DirectoryJob; 1],
    current: Vec<Extent>,
    previous: Vec<Extent>,
    root: [u8; WIDTH],
    leaf: [u8; WIDTH],
    index: [u8; WIDTH],
    inode: [u8; WIDTH],
    new_leaf: [u8; WIDTH],
    new_index: [u8; WIDTH],
    transfer: [u8; WIDTH],
    stage: [u8; 2 * WIDTH],
}
impl Buffers {
    fn new() -> Self {
        Self {
            nodes: vec![inventory::Node::default(); FILES + 1],
            jobs: [inventory::DirectoryJob::default(); 1],
            current: vec![EMPTY; FILES * 2],
            previous: vec![EMPTY; FILES * 2],
            root: [0; WIDTH],
            leaf: [0; WIDTH],
            index: [0; WIDTH],
            inode: [0; WIDTH],
            new_leaf: [0; WIDTH],
            new_index: [0; WIDTH],
            transfer: [0; WIDTH],
            stage: [0; 2 * WIDTH],
        }
    }
    fn inventory(&mut self) -> inventory::Scratch<'_> {
        inventory::Scratch {
            nodes: &mut self.nodes,
            jobs: &mut self.jobs,
            claims: &mut self.current,
            root: &mut self.root,
            leaf: &mut self.leaf,
            inode: &mut self.inode,
        }
    }
    fn namespace(&mut self) -> namespace_edit::Scratch<'_> {
        namespace_edit::Scratch {
            nodes: &mut self.nodes,
            jobs: &mut self.jobs,
            current_claims: &mut self.current,
            previous_claims: &mut self.previous,
            root: &mut self.root,
            leaf: &mut self.leaf,
            index: &mut self.index,
            new_leaf: &mut self.new_leaf,
            new_index: &mut self.new_index,
            transfer: &mut self.transfer,
        }
    }
    fn streaming(&mut self) -> file_write::StreamScratch<'_> {
        file_write::StreamScratch {
            nodes: &mut self.nodes,
            jobs: &mut self.jobs,
            current_claims: &mut self.current,
            previous_claims: &mut self.previous,
            root: &mut self.root,
            leaf: &mut self.leaf,
            index: &mut self.index,
            inode: &mut self.inode,
            new_index: &mut self.new_index,
            transfer: &mut self.transfer,
            stage: &mut self.stage,
        }
    }
}
struct Lookup {
    index: Vec<Option<inode_index::Entry>>,
    extents: [Extent; 8],
    root: [u8; WIDTH],
    sector: [u8; WIDTH],
    inode: [u8; WIDTH],
}
impl Lookup {
    fn new() -> Self {
        Self::bounded(FILES + 1)
    }
    fn bounded(records: usize) -> Self {
        Self {
            index: vec![None; records],
            extents: [EMPTY; 8],
            root: [0; WIDTH],
            sector: [0; WIDTH],
            inode: [0; WIDTH],
        }
    }
    fn path(&mut self) -> PathScratch<'_> {
        PathScratch {
            extents: &mut self.extents,
            index: &mut self.index,
            sector: &mut self.sector,
            inode: &mut self.inode,
        }
    }
    fn writable(&mut self) -> LookupScratch<'_> {
        LookupScratch {
            root: &mut self.root,
            path: PathScratch {
                extents: &mut self.extents,
                index: &mut self.index,
                sector: &mut self.sector,
                inode: &mut self.inode,
            },
            limits: limits(),
        }
    }
}
fn limits() -> Limits {
    Limits {
        directory_blocks: limit(LEAVES as u32),
        index_blocks: limit((INDEX_PAGES + 1) as u32),
        data_transfer: limit(32),
    }
}
fn mount<'a>(device: &'a mut RawImage, buffers: &mut Buffers) -> WritableMount<'a, RawImage, 3, 2> {
    WritableMount::mount(device, VOLUME, &mut [0; WIDTH], buffers.inventory(), BUDGET).unwrap()
}
fn release(owner: &mut WritableMount<'_, RawImage, 3, 2>, callers: &[u64]) -> Checkpoint {
    for &caller in callers {
        owner.remove(id(caller)).unwrap();
    }
    assert_eq!(owner.ownership(), OwnershipSummary::default());
    let evidence = owner.finish_release().unwrap();
    assert!(!evidence.recovery_required);
    evidence.last_verified_checkpoint
}
fn verify_payload(bytes: &[u8], patched: bool) {
    assert_eq!(bytes.len(), LENGTH);
    for (position, &byte) in bytes.iter().enumerate() {
        let expected =
            if patched && (OFFSET as usize..OFFSET as usize + PATCH.len()).contains(&position) {
                PATCH[position - OFFSET as usize]
            } else {
                fixture_byte(position)
            };
        assert_eq!(byte, expected, "logical offset {position}");
    }
    assert_eq!(crc32(bytes), if patched { FINAL_CRC } else { INITIAL_CRC });
}

#[test]
fn mounted_regular_file_32_mib_and_1_015_entry_namespace_survive_actual_reopen() {
    let image = initial_image();
    let mut shadow = vec![0; BLOCKS as usize * WIDTH];
    let mut data = vec![0; LENGTH];
    let mut buffers = Buffers::new();
    let mut lookup = Lookup::new();
    // First actual mount reads the full independent 32 MiB pattern, then
    // writes across the reversed logical-fragment boundary with two owners.
    {
        let mut disk = reopen(&image, true);
        read_media(&mut disk, &mut shadow);
        let before = verify_inventory(&mut disk, 8, FILES, FILES);
        let published;
        {
            let mut owner = mount(&mut disk, &mut buffers);
            owner.register(id(1), OWNER).unwrap();
            owner.register(id(2), MEMBER).unwrap();
            let writer = owner
                .open(id(1), "report", Access::ReadWrite, lookup.writable())
                .unwrap();
            let peer = owner
                .open(id(2), "report", Access::ReadOnly, lookup.writable())
                .unwrap();
            // Descriptor ordinals are per process. Reusing a process ID must
            // not restore either an old handle or its owner's credentials.
            assert_eq!(writer, peer);
            let baseline = owner.ownership();
            owner.register(id(3), OWNER).unwrap();
            let retired = owner
                .open(id(3), "report", Access::ReadWrite, lookup.writable())
                .unwrap();
            assert_eq!(retired, writer);
            owner.remove(id(3)).unwrap();
            assert_eq!(owner.ownership(), baseline);
            owner.register(id(3), OTHER).unwrap();
            assert!(matches!(
                owner.register(id(3), OWNER),
                Err(MountError::DuplicateProcess)
            ));
            assert!(matches!(
                owner.seek(id(3), retired, FileSeek::Absolute(1), lookup.writable()),
                Err(MountError::InvalidDescriptor)
            ));
            for (process, access) in [(3, Access::ReadOnly), (2, Access::ReadWrite)] {
                assert!(matches!(
                    owner.open(id(process), "report", access, lookup.writable()),
                    Err(MountError::Lookup(volume_read::Error::Denied))
                ));
            }
            owner.remove(id(3)).unwrap();
            assert_eq!(owner.ownership(), baseline);
            assert_eq!(owner.checkpoint(), before.state.current);
            assert_eq!(
                owner
                    .read(
                        id(1),
                        writer,
                        &mut data,
                        lookup.writable(),
                        ReadScratch {
                            inode: &mut [0; WIDTH],
                            sector: &mut [0; WIDTH],
                            limit: limit(32)
                        }
                    )
                    .unwrap(),
                LENGTH
            );
            verify_payload(&data, false);
            // Reading the entire file on the writer must leave the peer's
            // identical descriptor ordinal at its own starting position.
            assert_eq!(
                owner
                    .seek(id(2), peer, FileSeek::Current(0), lookup.writable())
                    .unwrap(),
                0
            );
            assert_eq!(
                owner
                    .seek(id(1), writer, FileSeek::Absolute(OFFSET), lookup.writable())
                    .unwrap(),
                OFFSET
            );
            assert_eq!(
                owner
                    .seek(id(2), peer, FileSeek::Absolute(OFFSET), lookup.writable())
                    .unwrap(),
                OFFSET
            );
            let options = WriteOptions {
                pinned: &PINS,
                inventory_budget: BUDGET,
                transfer: limit(1),
            };
            assert_eq!(
                owner
                    .write_streaming_range_path(
                        id(1),
                        writer,
                        PATCH,
                        lookup.writable(),
                        buffers.streaming(),
                        options
                    )
                    .unwrap(),
                PATCH.len()
            );
            assert_eq!(
                owner
                    .seek(id(1), writer, FileSeek::Current(0), lookup.writable())
                    .unwrap(),
                OFFSET + PATCH.len() as u64
            );
            assert_eq!(
                owner
                    .seek(id(2), peer, FileSeek::Current(0), lookup.writable())
                    .unwrap(),
                OFFSET
            );
            let mut observed = [0; 5];
            assert_eq!(
                owner
                    .read(
                        id(2),
                        peer,
                        &mut observed,
                        lookup.writable(),
                        ReadScratch {
                            inode: &mut [0; WIDTH],
                            sector: &mut [0; WIDTH],
                            limit: limit(1)
                        }
                    )
                    .unwrap(),
                5
            );
            assert_eq!(&observed, PATCH);
            owner.close(id(1), writer).unwrap();
            owner.close(id(2), peer).unwrap();
            published = release(&mut owner, &[1, 2]);
        }
        assert_eq!(
            verify_publication(
                &mut disk,
                &mut shadow,
                before,
                &[
                    FIRST_FREE,
                    FIRST_FREE + 1,
                    FIRST_FREE + 2,
                    FIRST_FREE + 3,
                    FIRST_FREE + 4
                ],
                FILES,
                FILES
            ),
            published
        );
    }
    // Full terminal index page grows on ordinary empty-file creation after
    // an actual file descriptor reopen, keeping the large file unchanged.
    {
        let mut disk = reopen(&image, true);
        let before = verify_inventory(&mut disk, 9, FILES, FILES);
        let published;
        {
            let mut owner = mount(&mut disk, &mut buffers);
            owner.register(id(1), OWNER).unwrap();
            let result = owner
                .create_name(
                    id(1),
                    "zzzz",
                    Creation::File { mode: 0o640 },
                    &PINS,
                    buffers.namespace(),
                    BUDGET,
                )
                .unwrap();
            assert!(
                matches!(result,namespace_edit::Outcome::Committed(commit) if commit.checkpoint.generation==id(10))
            );
            published = release(&mut owner, &[1]);
        }
        assert_eq!(
            verify_publication(
                &mut disk,
                &mut shadow,
                before,
                &[
                    FIRST_FREE + 8,
                    FIRST_FREE + 5,
                    FIRST_FREE + 6,
                    FIRST_FREE + 7,
                    FIRST_FREE + 9
                ],
                FILES + 1,
                FILES
            ),
            published
        );
    }
    // Rename acts on the descriptor's stored source identity and rebinds
    // both live handles without moving either cursor or loosening access.
    {
        let mut disk = reopen(&image, true);
        let before = verify_inventory(&mut disk, 10, FILES + 1, FILES);
        let published;
        {
            let mut owner = mount(&mut disk, &mut buffers);
            owner.register(id(1), OWNER).unwrap();
            owner.register(id(2), MEMBER).unwrap();
            let writer = owner
                .open(id(1), "report", Access::ReadWrite, lookup.writable())
                .unwrap();
            let peer = owner
                .open(id(2), "report", Access::ReadOnly, lookup.writable())
                .unwrap();
            owner
                .seek(id(1), writer, FileSeek::Absolute(OFFSET), lookup.writable())
                .unwrap();
            owner
                .seek(
                    id(2),
                    peer,
                    FileSeek::Absolute(OFFSET + 1),
                    lookup.writable(),
                )
                .unwrap();
            let result = owner
                .rename_open(id(1), writer, "summary", &PINS, buffers.namespace(), BUDGET)
                .unwrap();
            assert!(
                matches!(result,namespace_edit::Outcome::Committed(commit) if commit.checkpoint.generation==id(11))
            );
            assert!(matches!(
                owner.open(id(1), "report", Access::ReadOnly, lookup.writable()),
                Err(MountError::Lookup(volume_read::Error::Missing))
            ));
            assert_eq!(
                owner
                    .seek(id(1), writer, FileSeek::Current(0), lookup.writable())
                    .unwrap(),
                OFFSET
            );
            assert_eq!(
                owner
                    .seek(id(2), peer, FileSeek::Current(0), lookup.writable())
                    .unwrap(),
                OFFSET + 1
            );
            let mut observed = [0; 4];
            assert_eq!(
                owner
                    .read(
                        id(2),
                        peer,
                        &mut observed,
                        lookup.writable(),
                        ReadScratch {
                            inode: &mut [0; WIDTH],
                            sector: &mut [0; WIDTH],
                            limit: limit(1)
                        }
                    )
                    .unwrap(),
                4
            );
            assert_eq!(&observed, &PATCH[1..]);
            assert!(matches!(
                owner.write_streaming_range_path(
                    id(2),
                    peer,
                    b"X",
                    lookup.writable(),
                    buffers.streaming(),
                    WriteOptions {
                        pinned: &PINS,
                        inventory_budget: BUDGET,
                        transfer: limit(1)
                    }
                ),
                Err(MountError::Access)
            ));
            owner.close(id(1), writer).unwrap();
            owner.close(id(2), peer).unwrap();
            published = release(&mut owner, &[1, 2]);
        }
        // Generations eight and seven are now retired; the allocator can use
        // their two old root sectors without touching either retained tree.
        assert_eq!(
            verify_publication(
                &mut disk,
                &mut shadow,
                before,
                &[2, 3],
                FILES + 1,
                FILES + 1
            ),
            published
        );
    }
    {
        let mut disk = reopen(&image, true);
        let before = verify_inventory(&mut disk, 11, FILES + 1, FILES + 1);
        let published;
        {
            let mut owner = mount(&mut disk, &mut buffers);
            owner.register(id(1), OWNER).unwrap();
            owner.register(id(2), MEMBER).unwrap();
            let peer = owner
                .open(id(2), "zzzz", Access::ReadOnly, lookup.writable())
                .unwrap();
            assert!(matches!(
                owner.remove_name(
                    id(1),
                    "zzzz",
                    Removal::Unlink,
                    &PINS,
                    buffers.namespace(),
                    BUDGET
                ),
                Err(MountError::Namespace(namespace_edit::Error::Busy))
            ));
            owner.close(id(2), peer).unwrap();
            let result = owner
                .remove_name(
                    id(1),
                    "zzzz",
                    Removal::Unlink,
                    &PINS,
                    buffers.namespace(),
                    BUDGET,
                )
                .unwrap();
            assert!(
                matches!(result,namespace_edit::Outcome::Committed(commit) if commit.checkpoint.generation==id(12))
            );
            published = release(&mut owner, &[1, 2]);
        }
        assert_eq!(
            verify_publication(
                &mut disk,
                &mut shadow,
                before,
                &[FIRST_FREE + 10, FIRST_FREE + 11, FIRST_FREE + 12],
                FILES,
                FILES + 1
            ),
            published
        );
    }
    // Open the actual final disk file read-only. Verify all sectors against
    // the last shadow, the original data extents and every external guard.
    let mut disk = reopen(&image, false);
    let retained = verify_inventory(&mut disk, 12, FILES, FILES + 1);
    for (position, extent) in OLD_DATA.into_iter().enumerate() {
        disk.read_blocks(
            extent.start..extent.end,
            &mut data[position * HALF..(position + 1) * HALF],
        )
        .unwrap();
    }
    verify_payload(&data, false);
    for (guard, value) in GUARDS {
        let mut sector = [0; WIDTH];
        disk.read_blocks(guard.start..guard.end, &mut sector)
            .unwrap();
        assert_eq!(sector, [value; WIDTH]);
    }
    {
        let mut root = [0; WIDTH];
        let mut owner = MountedVolume::<_, 2, 2>::mount(
            &mut disk,
            VOLUME,
            &mut root,
            buffers.inventory(),
            BUDGET,
        )
        .unwrap();
        assert_eq!(owner.checkpoint(), retained.state.current);
        owner.register(id(1), OWNER).unwrap();
        assert!(matches!(
            owner.open(id(1), "report", lookup.path(), limits()),
            Err(crate::mounted::Error::Lookup(volume_read::Error::Missing))
        ));
        assert!(matches!(
            owner.open(id(1), "zzzz", lookup.path(), limits()),
            Err(crate::mounted::Error::Lookup(volume_read::Error::Missing))
        ));
        for name in ["f0000", "f0029", "f0986", "f1013"] {
            let fd = owner.open(id(1), name, lookup.path(), limits()).unwrap();
            let mut bytes = [0x5a];
            assert_eq!(
                owner
                    .read(
                        id(1),
                        fd,
                        &mut bytes,
                        ReadScratch {
                            inode: &mut [0; WIDTH],
                            sector: &mut [0; WIDTH],
                            limit: limit(1)
                        }
                    )
                    .unwrap(),
                0
            );
            assert_eq!(bytes, [0x5a]);
            owner.close(id(1), fd).unwrap();
        }
        let fd = owner
            .open(id(1), "summary", lookup.path(), limits())
            .unwrap();
        assert_eq!(
            owner
                .read(
                    id(1),
                    fd,
                    &mut data,
                    ReadScratch {
                        inode: &mut [0; WIDTH],
                        sector: &mut [0; WIDTH],
                        limit: limit(32)
                    }
                )
                .unwrap(),
            LENGTH
        );
        verify_payload(&data, true);
        let mut eof = [0x5a];
        assert_eq!(
            owner
                .read(
                    id(1),
                    fd,
                    &mut eof,
                    ReadScratch {
                        inode: &mut [0; WIDTH],
                        sector: &mut [0; WIDTH],
                        limit: limit(1)
                    }
                )
                .unwrap(),
            0
        );
        assert_eq!(eof, [0x5a]);
        owner.close(id(1), fd).unwrap();
        owner.remove(id(1)).unwrap();
        assert_eq!(owner.ownership(), OwnershipSummary::default());
        assert_eq!(
            owner.finish_release().unwrap().last_verified_checkpoint,
            retained.state.current
        );
    }
    assert!(disk.actions.is_empty());
    disk.file.seek(SeekFrom::Start(0)).unwrap();
    let mut check = vec![0; 64 * 1024];
    for expected in shadow.chunks_exact(check.len()) {
        disk.file.read_exact(&mut check).unwrap();
        assert_eq!(&check, expected);
    }
}

mod planner_workspace;
