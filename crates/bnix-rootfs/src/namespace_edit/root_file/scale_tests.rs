//! Independent heap-backed ordinary RootFS format fixture for index growth.

extern crate std;

use super::*;
use crate::{
    file::Access,
    mounted::ReadScratch,
    volume_read::{Limits, PathScratch},
    writable_mount::{LookupScratch, WritableMount},
};
use core::{num::NonZeroU32, ops::Range};
use std::{format, string::String, vec, vec::Vec};

const WIDTH: usize = 512;
const FILES: usize = 1_015;
const LEAVES: usize = 51;
const INDEX_PAGES: usize = 35;
const FIRST_LEAF: usize = 4;
const FIRST_INDEX: usize = FIRST_LEAF + LEAVES;
const FIRST_INODE: usize = FIRST_INDEX + INDEX_PAGES;
const FIRST_FREE: usize = FIRST_INODE + FILES;
const BLOCKS: usize = 1_280;
const BUDGET: u32 = (LEAVES + INDEX_PAGES + 1) as u32;
const EMPTY: Extent = Extent { start: 0, end: 0 };
const VOLUME: [u8; 16] = [0x70; 16];
const OWNER: Credentials = Credentials {
    uid: 1001,
    gid: 2002,
};

#[derive(Debug, PartialEq, Eq)]
enum Event {
    Write(u64),
    Flush,
}

struct MemoryDevice {
    sectors: Vec<[u8; WIDTH]>,
    events: Vec<Event>,
}

impl BlockDevice for MemoryDevice {
    type Error = &'static str;
    fn geometry(&self) -> Geometry {
        Geometry::new(WIDTH as u32, self.sectors.len() as u64).unwrap()
    }
    fn read_blocks(&mut self, range: Range<u64>, output: &mut [u8]) -> Result<usize, Self::Error> {
        assert!(range.start < range.end && range.end <= BLOCKS as u64);
        assert_eq!(output.len(), (range.end - range.start) as usize * WIDTH);
        for (lba, bytes) in range.zip(output.chunks_exact_mut(WIDTH)) {
            bytes.copy_from_slice(&self.sectors[lba as usize]);
        }
        Ok(output.len())
    }
}

impl WritableBlockDevice for MemoryDevice {
    fn write_block(&mut self, lba: u64, data: &[u8]) -> Result<usize, Self::Error> {
        self.sectors[lba as usize].copy_from_slice(data);
        self.events.push(Event::Write(lba));
        Ok(data.len())
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.events.push(Event::Flush);
        Ok(())
    }
}

fn id(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).unwrap()
}
fn extent(start: usize, end: usize) -> Extent {
    Extent {
        start: start as u64,
        end: end as u64,
    }
}

// Construct every original directory record, inode-index record and owned inode
// separately using v1 encoders, without using the mutation engine or allocator.
fn initial_image() -> MemoryDevice {
    let mut device = MemoryDevice {
        sectors: vec![[0; WIDTH]; BLOCKS],
        events: Vec::new(),
    };
    let geometry = device.geometry();
    let names: Vec<String> = (0..FILES).map(|index| format!("file-{index:04}")).collect();
    for (page, chunk) in names.chunks(20).enumerate() {
        let entries: Vec<_> = chunk
            .iter()
            .enumerate()
            .map(|(offset, name)| Entry {
                name,
                inode: id((page * 20 + offset + 2) as u64),
                kind: Kind::File,
            })
            .collect();
        directory::encode(id(1), &entries, &mut device.sectors[FIRST_LEAF + page]).unwrap();
    }
    for page in 0..INDEX_PAGES {
        let entries: [inode_index::Entry; 29] = core::array::from_fn(|offset| {
            let ordinal = page * 29 + offset;
            inode_index::Entry {
                inode: id((ordinal + 2) as u64),
                metadata_lba: (FIRST_INODE + ordinal) as u64,
            }
        });
        inode_index::encode(
            geometry,
            (FIRST_INDEX + page) as u64,
            &entries,
            &mut device.sectors[FIRST_INDEX + page],
        )
        .unwrap();
        for entry in entries {
            inode::encode(
                geometry,
                entry.metadata_lba,
                inode::Metadata {
                    inode: entry.inode,
                    len_bytes: 0,
                    uid: OWNER.uid,
                    gid: OWNER.gid,
                    mode: 0o640,
                },
                &[],
                &mut device.sectors[entry.metadata_lba as usize],
            )
            .unwrap();
        }
    }
    let root = RootDirectory {
        inode: id(1),
        uid: OWNER.uid,
        gid: OWNER.gid,
        mode: 0o750,
    };
    for (slot, lba) in [(0, 2), (1, 3)] {
        volume::encode(
            geometry,
            lba,
            root,
            &[extent(FIRST_LEAF, FIRST_INDEX)],
            &[extent(FIRST_INDEX, FIRST_INODE)],
            &mut device.sectors[lba as usize],
        )
        .unwrap();
        Checkpoint {
            volume: VOLUME,
            generation: id(7 + slot as u64),
            root_lba: lba,
            root_checksum: root_checksum(&device.sectors[lba as usize]),
        }
        .encode(geometry, &mut device.sectors[slot])
        .unwrap();
    }
    device
}

fn mount(device: &mut MemoryDevice) -> WritableMount<'_, MemoryDevice, 2, 2> {
    mount_with_budget(device, BUDGET)
}

fn mount_with_budget(
    device: &mut MemoryDevice,
    budget: u32,
) -> WritableMount<'_, MemoryDevice, 2, 2> {
    WritableMount::mount(
        device,
        VOLUME,
        &mut [0; WIDTH],
        inventory::Scratch {
            nodes: &mut vec![Node::default(); FILES + 2],
            jobs: &mut [DirectoryJob::default(); 1],
            claims: &mut vec![EMPTY; BLOCKS],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
        },
        budget,
    )
    .unwrap()
}

struct Lookup {
    index: Vec<Option<inode_index::Entry>>,
    extents: [Extent; 4],
    root: [u8; WIDTH],
    sector: [u8; WIDTH],
    inode: [u8; WIDTH],
}
impl Lookup {
    fn new() -> Self {
        Self {
            index: vec![None; FILES + 2],
            extents: [EMPTY; 4],
            root: [0; WIDTH],
            sector: [0; WIDTH],
            inode: [0; WIDTH],
        }
    }
    fn scratch(&mut self) -> LookupScratch<'_> {
        self.scratch_with_leaves(LEAVES as u32)
    }
    fn scratch_with_leaves(&mut self, leaves: u32) -> LookupScratch<'_> {
        LookupScratch {
            root: &mut self.root,
            path: PathScratch {
                extents: &mut self.extents,
                index: &mut self.index,
                sector: &mut self.sector,
                inode: &mut self.inode,
            },
            limits: Limits {
                directory_blocks: NonZeroU32::new(leaves).unwrap(),
                index_blocks: NonZeroU32::new((INDEX_PAGES + 1) as u32).unwrap(),
                data_transfer: NonZeroU32::MIN,
            },
        }
    }
}

fn scan(device: &mut MemoryDevice, selected: Checkpoint, peer: Checkpoint) -> inventory::Summary {
    scan_with_budget(device, selected, peer, BUDGET)
}

fn scan_with_budget(
    device: &mut MemoryDevice,
    selected: Checkpoint,
    peer: Checkpoint,
    budget: u32,
) -> inventory::Summary {
    inventory::scan(
        device,
        selected,
        Some(peer),
        inventory::Scratch {
            nodes: &mut vec![Node::default(); FILES + 2],
            jobs: &mut [DirectoryJob::default(); 1],
            claims: &mut vec![EMPTY; BLOCKS],
            root: &mut [0; WIDTH],
            leaf: &mut [0; WIDTH],
            inode: &mut [0; WIDTH],
        },
        budget,
    )
    .unwrap()
}

#[test]
fn multipage_root_create_grows_full_index_on_one_thousand_fifteen_file_fixture() {
    let mut device = initial_image();
    let original = device.sectors.clone();
    let state = recover(&mut device, &mut [0; WIDTH]).unwrap();
    let old = state.checkpoint;
    let prior = state.other.unwrap();
    for (selected, peer) in [(old, prior), (prior, old)] {
        let summary = scan(&mut device, selected, peer);
        assert_eq!(
            (
                summary.directories,
                summary.files,
                summary.file_bytes,
                summary.owned_blocks
            ),
            (1, FILES, 0, FIRST_FREE as u64)
        );
    }
    let created = id((1_u64 << 63) + 9);
    {
        let mut owner = mount(&mut device);
        owner.register(id(1), OWNER).unwrap();
        let result = owner
            .create_name(
                id(1),
                "zzzz",
                Creation::File { mode: 0o640 },
                &[],
                Scratch {
                    nodes: &mut vec![Node::default(); FILES + 1],
                    jobs: &mut [DirectoryJob::default(); 1],
                    current_claims: &mut vec![EMPTY; BLOCKS],
                    previous_claims: &mut vec![EMPTY; BLOCKS],
                    root: &mut [0; WIDTH],
                    leaf: &mut [0; WIDTH],
                    index: &mut [0; WIDTH],
                    new_leaf: &mut [0; WIDTH],
                    new_index: &mut [0; WIDTH],
                    transfer: &mut [0; WIDTH],
                },
                BUDGET,
            )
            .unwrap();
        assert!(
            matches!(result,Outcome::Committed(commit) if commit.slot==0 && commit.checkpoint.root_lba==(FIRST_FREE+4) as u64 && commit.checkpoint.generation==id(9))
        );
    }
    use Event::{Flush, Write};
    let start = FIRST_FREE as u64;
    assert_eq!(
        device.events,
        [
            Write(start + 3),
            Write(start),
            Write(start + 1),
            Write(start + 2),
            Write(start + 4),
            Flush,
            Write(0),
            Flush
        ]
    );
    for lba in (1..BLOCKS).filter(|&lba| !(FIRST_FREE..FIRST_FREE + 5).contains(&lba)) {
        assert_eq!(device.sectors[lba], original[lba], "retained block {lba}");
    }
    let state = recover(&mut device, &mut [0; WIDTH]).unwrap();
    assert_eq!(state.other.unwrap(), old);
    let summary = scan(&mut device, state.checkpoint, old);
    assert_eq!(
        (
            summary.directories,
            summary.files,
            summary.file_bytes,
            summary.owned_blocks
        ),
        (1, FILES + 1, 0, FIRST_FREE as u64 + 2)
    );
    let summary = scan(&mut device, old, state.checkpoint);
    assert_eq!(
        (
            summary.directories,
            summary.files,
            summary.file_bytes,
            summary.owned_blocks
        ),
        (1, FILES, 0, FIRST_FREE as u64)
    );
    let geometry = device.geometry();
    let root = Root::parse(geometry, start + 4, &device.sectors[FIRST_FREE + 4]).unwrap();
    assert!(root.directory_extents().eq([
        extent(FIRST_LEAF, FIRST_INDEX - 1),
        extent(FIRST_FREE, FIRST_FREE + 1)
    ]));
    assert!(root.index_extents().eq([
        extent(FIRST_INDEX, FIRST_INODE - 1),
        extent(FIRST_FREE + 1, FIRST_FREE + 3)
    ]));
    let first = Index::parse(geometry, start + 1, &device.sectors[FIRST_FREE + 1]).unwrap();
    let second = Index::parse(geometry, start + 2, &device.sectors[FIRST_FREE + 2]).unwrap();
    assert_eq!((first.entries().len(), second.entries().len()), (15, 15));
    let expected = (FILES - 29..FILES)
        .map(|ordinal| (id((ordinal + 2) as u64), (FIRST_INODE + ordinal) as u64))
        .chain(core::iter::once((created, start + 3)));
    assert!(
        first
            .entries()
            .chain(second.entries())
            .map(|entry| (entry.inode, entry.metadata_lba))
            .eq(expected)
    );
    // Fresh ordinary mounted lookup must see all previous names and the new
    // empty regular file. EOF preserves the caller's buffer and causes no
    // further writes or barriers. Use sampled names at leaf/index boundaries.
    let events = device.events.len();
    {
        let mut owner = mount(&mut device);
        owner.register(id(1), OWNER).unwrap();
        let mut lookup = Lookup::new();
        for name in ["file-0000", "file-0029", "file-0986", "file-1014", "zzzz"] {
            let descriptor = owner
                .open(id(1), name, Access::ReadOnly, lookup.scratch())
                .unwrap();
            let mut bytes = [0x5a];
            assert_eq!(
                owner.read(
                    id(1),
                    descriptor,
                    &mut bytes,
                    lookup.scratch(),
                    ReadScratch {
                        inode: &mut [0; WIDTH],
                        sector: &mut [0; WIDTH],
                        limit: NonZeroU32::MIN
                    }
                ),
                Ok(0)
            );
            assert_eq!(bytes, [0x5a]);
            owner.close(id(1), descriptor).unwrap();
        }
        owner.remove(id(1)).unwrap();
    }
    assert_eq!(device.events.len(), events);
}

fn create_scaled(device: &mut MemoryDevice, name: &str, budget: u32) -> Checkpoint {
    let mut owner = mount_with_budget(device, budget);
    owner.register(id(1), OWNER).unwrap();
    let result = owner
        .create_name(
            id(1),
            name,
            Creation::File { mode: 0o640 },
            &[],
            Scratch {
                nodes: &mut vec![Node::default(); FILES + 2],
                jobs: &mut [DirectoryJob::default(); 1],
                current_claims: &mut vec![EMPTY; BLOCKS],
                previous_claims: &mut vec![EMPTY; BLOCKS],
                root: &mut [0; WIDTH],
                leaf: &mut [0; WIDTH],
                index: &mut [0; WIDTH],
                new_leaf: &mut [0; WIDTH],
                new_index: &mut [0; WIDTH],
                transfer: &mut [0; WIDTH],
            },
            budget,
        )
        .unwrap();
    match result {
        Outcome::Committed(commit) => commit.checkpoint,
        Outcome::Unchanged => panic!("creation must publish"),
    }
}

#[test]
fn multipage_root_create_grows_directory_after_reopening_large_index_growth() {
    let mut device = initial_image();
    let original = device.sectors.clone();
    let first = create_scaled(&mut device, "zzzz", BUDGET);
    let start = FIRST_FREE as u64;
    assert_eq!(first.generation, id(9));
    assert_eq!(first.root_lba, start + 4);
    use Event::{Flush, Write};
    assert_eq!(
        device.events,
        [
            Write(start + 3),
            Write(start),
            Write(start + 1),
            Write(start + 2),
            Write(start + 4),
            Flush,
            Write(0),
            Flush
        ]
    );
    let first_image = device.sectors.clone();
    let first_events = device.events.len();
    let mut name = [b'x'; 128];
    name[..9].copy_from_slice(b"file-0000");
    let name = core::str::from_utf8(&name).unwrap();
    let second = create_scaled(&mut device, name, BUDGET + 1);
    assert_eq!(second.generation, id(10));
    let second_start = start + 5;
    assert_eq!(second.root_lba, second_start + 4);
    assert_eq!(
        &device.events[first_events..],
        [
            Write(second_start + 3),
            Write(second_start),
            Write(second_start + 1),
            Write(second_start + 2),
            Write(second_start + 4),
            Flush,
            Write(1),
            Flush
        ]
    );
    for lba in
        (0..BLOCKS).filter(|&lba| lba != 1 && !(FIRST_FREE + 5..FIRST_FREE + 10).contains(&lba))
    {
        assert_eq!(
            device.sectors[lba], first_image[lba],
            "retained block {lba}"
        );
    }
    for (lba, expected) in original.iter().enumerate().take(FIRST_FREE).skip(2) {
        assert_eq!(&device.sectors[lba], expected, "initial block {lba}");
    }
    let recovered = recover(&mut device, &mut [0; WIDTH]).unwrap();
    assert_eq!(recovered.checkpoint, second);
    assert_eq!(recovered.other.unwrap(), first);
    let summary = scan_with_budget(&mut device, second, first, BUDGET + 1);
    assert_eq!(
        (
            summary.directories,
            summary.files,
            summary.file_bytes,
            summary.owned_blocks
        ),
        (1, FILES + 2, 0, FIRST_FREE as u64 + 4)
    );
    let prior = scan_with_budget(&mut device, first, second, BUDGET + 1);
    assert_eq!(
        (
            prior.directories,
            prior.files,
            prior.file_bytes,
            prior.owned_blocks
        ),
        (1, FILES + 1, 0, FIRST_FREE as u64 + 2)
    );
    let geometry = device.geometry();
    let root = Root::parse(
        geometry,
        second.root_lba,
        &device.sectors[second.root_lba as usize],
    )
    .unwrap();
    assert!(root.directory_extents().eq([
        extent(second_start as usize, second_start as usize + 2),
        extent(FIRST_LEAF + 1, FIRST_INDEX - 1),
        extent(FIRST_FREE, FIRST_FREE + 1)
    ]));
    assert!(root.index_extents().eq([
        extent(FIRST_INDEX, FIRST_INODE - 1),
        extent(FIRST_FREE + 1, FIRST_FREE + 2),
        extent(second_start as usize + 2, second_start as usize + 3)
    ]));
    let left = directory::Directory::parse(&device.sectors[second_start as usize]).unwrap();
    let right = directory::Directory::parse(&device.sectors[second_start as usize + 1]).unwrap();
    assert_eq!((left.entries().count(), right.entries().count()), (7, 14));
    let previous_leaf = directory::Directory::parse(&original[FIRST_LEAF]).unwrap();
    let mut expected = previous_leaf.entries();
    let first_entry = expected.next().unwrap();
    assert!(
        left.entries()
            .chain(right.entries())
            .eq(core::iter::once(first_entry)
                .chain(core::iter::once(Entry {
                    name,
                    inode: id((1_u64 << 63) + 10),
                    kind: Kind::File
                }))
                .chain(expected))
    );
    let event_count = device.events.len();
    {
        let mut owner = mount_with_budget(&mut device, BUDGET + 1);
        owner.register(id(1), OWNER).unwrap();
        let mut lookup = Lookup::new();
        for file in ["file-0000", name, "file-0019", "file-1014", "zzzz"] {
            let descriptor = owner
                .open(
                    id(1),
                    file,
                    Access::ReadOnly,
                    lookup.scratch_with_leaves((LEAVES + 1) as u32),
                )
                .unwrap();
            let mut bytes = [0x5a];
            assert_eq!(
                owner.read(
                    id(1),
                    descriptor,
                    &mut bytes,
                    lookup.scratch_with_leaves((LEAVES + 1) as u32),
                    ReadScratch {
                        inode: &mut [0; WIDTH],
                        sector: &mut [0; WIDTH],
                        limit: NonZeroU32::MIN
                    }
                ),
                Ok(0)
            );
            assert_eq!(bytes, [0x5a]);
            owner.close(id(1), descriptor).unwrap();
        }
        owner.remove(id(1)).unwrap();
    }
    assert_eq!(device.events.len(), event_count);
}
