//! Independent host-only 30-to-31-file root index growth oracle.
//!
//! The tag identifies synthetic fixture bytes. This module has no native
//! storage admission, executable runner, or hardware control path.

use super::{FIRST, SECTOR, checkpoint, geometry, guid, id, partition_image, sector};
use bnix_gpt::{
    Geometry, Partition,
    block::{BlockDevice, Copies, discover},
};
use bnix_rootfs::{
    Checkpoint,
    commit::WritableBlockDevice,
    directory::{self, Entry, Kind},
    file::{Access, Credentials},
    inode::{self, Metadata},
    inode_index::{self, Entry as IndexEntry},
    inventory,
    mounted::{MountedVolume, OwnershipSummary, ReadScratch},
    namespace_edit::{self, Creation, Outcome},
    publication_guard::Snapshot,
    recover, root_checksum,
    space::Extent,
    volume::{self, RootDirectory},
    volume_read::{Limits, PathScratch},
    writable_mount::{LookupScratch, WritableMount},
};
use std::{
    io::Write,
    num::NonZeroU32,
    ops::Range,
    process::{Command, Stdio},
};

const TAG: u8 = 0x41;
const LAST: u64 = 2047;
const TOTAL: u64 = 4096;
const OWNER: Credentials = Credentials {
    uid: 1001,
    gid: 2002,
};
const EMPTY: Extent = Extent { start: 0, end: 0 };
const CREATED: u64 = (1_u64 << 63) | 13;
const NEW_NAME: &str = "zzzz";
const INITIAL_SHA256: &str = "5c9d1697e8da4adabe68c6099e91232a975d2a111eaf975b045946e194cb92b6";
const PUBLISHED_SHA256: &str = "f40e6e14ae1646440e2c77686bdf96fdd70f8daa6224a83fe046212ea73da22e";
const PUBLISHED_ROOT_CRC: u32 = 0x5c27_1829;

fn extent(start: u64, end: u64) -> Extent {
    Extent { start, end }
}
fn root_identity() -> RootDirectory {
    RootDirectory {
        inode: id(1),
        uid: OWNER.uid,
        gid: OWNER.gid,
        mode: 0o750,
    }
}
fn metadata(inode: u64) -> Metadata {
    Metadata {
        inode: id(inode),
        len_bytes: 0,
        uid: OWNER.uid,
        gid: OWNER.gid,
        mode: 0o640,
    }
}
fn file(name: &str, inode: u64) -> Entry<'_> {
    Entry {
        name,
        inode: id(inode),
        kind: Kind::File,
    }
}
fn index(inode: u64, lba: u64) -> IndexEntry {
    IndexEntry {
        inode: id(inode),
        metadata_lba: lba,
    }
}
fn names() -> Vec<String> {
    (0..30).map(|ordinal| format!("f{ordinal:03}")).collect()
}

// Construct both images independently from the v1 record encoders. The
// mounted mutation, allocation and publication implementation is not used
// to derive the expected bytes or their exact relative LBAs.
fn images() -> (Vec<u8>, Vec<u8>) {
    let g = geometry(LAST);
    let mut initial = partition_image(TAG, LAST);
    let names = names();
    let entries: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(ordinal, name)| file(name, 10 + ordinal as u64))
        .collect();
    directory::encode(id(1), &entries[..15], sector(&mut initial, 4)).unwrap();
    directory::encode(id(1), &entries[15..], sector(&mut initial, 5)).unwrap();
    inode_index::encode(g, 6, &[index(10, 10)], sector(&mut initial, 6)).unwrap();
    let remainder: Vec<_> = (11..40).map(|inode| index(inode, inode)).collect();
    inode_index::encode(g, 7, &remainder, sector(&mut initial, 7)).unwrap();
    for inode in 10..40 {
        inode::encode(g, inode, metadata(inode), &[], sector(&mut initial, inode)).unwrap();
    }
    for (slot, generation, root) in [(0, 7, 2), (1, 12, 3)] {
        volume::encode(
            g,
            root,
            root_identity(),
            &[extent(4, 6)],
            &[extent(6, 8)],
            sector(&mut initial, root),
        )
        .unwrap();
        checkpoint(&mut initial, g, guid(TAG, 3), slot, generation, root).unwrap();
    }
    let mut expected = initial.clone();
    let mut leaf = entries[15..].to_vec();
    leaf.push(file(NEW_NAME, CREATED));
    directory::encode(id(1), &leaf, sector(&mut expected, 40)).unwrap();
    let first_index: Vec<_> = (11..26).map(|inode| index(inode, inode)).collect();
    inode_index::encode(g, 41, &first_index, sector(&mut expected, 41)).unwrap();
    let mut second_index: Vec<_> = (26..40).map(|inode| index(inode, inode)).collect();
    second_index.push(index(CREATED, 43));
    inode_index::encode(g, 42, &second_index, sector(&mut expected, 42)).unwrap();
    inode::encode(g, 43, metadata(CREATED), &[], sector(&mut expected, 43)).unwrap();
    volume::encode(
        g,
        44,
        root_identity(),
        &[extent(4, 5), extent(40, 41)],
        &[extent(6, 7), extent(41, 43)],
        sector(&mut expected, 44),
    )
    .unwrap();
    checkpoint(&mut expected, g, guid(TAG, 3), 0, 13, 44).unwrap();
    (initial, expected)
}

#[derive(Debug, Eq, PartialEq)]
enum Event {
    Write(u64),
    Flush,
}

/// A memory-only backend over an explicit bounded region of the synthetic GPT
/// image. Events record absolute disk sectors so the oracle covers translation.
struct Memory<'a> {
    bytes: &'a mut [u8],
    first: u64,
    blocks: u64,
    events: Vec<Event>,
}
impl<'a> Memory<'a> {
    fn whole(bytes: &'a mut [u8]) -> Self {
        assert_eq!(bytes.len(), TOTAL as usize * SECTOR);
        Self {
            bytes,
            first: 0,
            blocks: TOTAL,
            events: Vec::new(),
        }
    }
    fn partition(bytes: &'a mut [u8], partition: Partition) -> Self {
        assert_eq!(bytes.len(), TOTAL as usize * SECTOR);
        assert_eq!(partition.lbas(), FIRST..=LAST);
        Self {
            bytes,
            first: partition.first_lba,
            blocks: partition.last_lba - partition.first_lba + 1,
            events: Vec::new(),
        }
    }
    fn span(&self, range: Range<u64>, length: usize) -> Result<Range<usize>, &'static str> {
        if range.start >= range.end || range.end > self.blocks {
            return Err("fixture block bounds");
        }
        let start = (self.first + range.start) as usize * SECTOR;
        let end = (self.first + range.end) as usize * SECTOR;
        if end > self.bytes.len() || end - start != length {
            return Err("fixture transfer length");
        }
        Ok(start..end)
    }
}
impl BlockDevice for Memory<'_> {
    type Error = &'static str;
    fn geometry(&self) -> Geometry {
        Geometry::new(SECTOR as u32, self.blocks).unwrap()
    }
    fn read_blocks(&mut self, range: Range<u64>, output: &mut [u8]) -> Result<usize, Self::Error> {
        output.copy_from_slice(&self.bytes[self.span(range, output.len())?]);
        Ok(output.len())
    }
}
impl WritableBlockDevice for Memory<'_> {
    fn write_block(&mut self, lba: u64, data: &[u8]) -> Result<usize, Self::Error> {
        if data.len() != SECTOR {
            return Err("fixture write length");
        }
        let span = self.span(
            lba..lba.checked_add(1).ok_or("fixture LBA overflow")?,
            data.len(),
        )?;
        self.bytes[span].copy_from_slice(data);
        self.events.push(Event::Write(self.first + lba));
        Ok(data.len())
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.events.push(Event::Flush);
        Ok(())
    }
}

fn partition(image: &mut [u8]) -> Partition {
    let mut device = Memory::whole(image);
    let mut primary = [0; 128 * 128];
    let mut backup = [0; 128 * 128];
    let table = discover(&mut device, &mut [0; SECTOR], &mut primary, &mut backup).unwrap();
    assert_eq!(table.copies, Copies::Matched);
    assert_eq!(table.header.disk_guid(), guid(TAG, 0));
    assert_eq!(table.header.usable_lbas(), 34..=4062);
    let mut entries = table.table.iter();
    let partition = entries.next().unwrap();
    assert_eq!(
        (
            partition.slot,
            partition.type_guid,
            partition.unique_guid,
            partition.attributes
        ),
        (1, guid(TAG, 2), guid(TAG, 1), 0)
    );
    assert_eq!(partition.lbas(), FIRST..=LAST);
    assert!(entries.next().is_none());
    partition
}

fn snapshot(device: &mut Memory<'_>) -> Snapshot {
    let state = recover(device, &mut [0; SECTOR]).unwrap();
    Snapshot {
        slot: state.slot,
        current: state.checkpoint,
        previous: state.other.unwrap(),
    }
}
fn scan(device: &mut Memory<'_>, selected: Checkpoint, peer: Checkpoint) -> inventory::Summary {
    inventory::scan(
        device,
        selected,
        Some(peer),
        inventory::Scratch {
            nodes: &mut [inventory::Node::default(); 32],
            jobs: &mut [inventory::DirectoryJob::default(); 1],
            claims: &mut [EMPTY; 64],
            root: &mut [0; SECTOR],
            leaf: &mut [0; SECTOR],
            inode: &mut [0; SECTOR],
        },
        8,
    )
    .unwrap()
}
fn verify_inventory(image: &mut [u8], published: bool) -> Snapshot {
    let p = partition(image);
    let mut device = Memory::partition(image, p);
    assert_eq!(device.geometry(), geometry(LAST));
    let state = snapshot(&mut device);
    assert_eq!(state.current.volume, guid(TAG, 3));
    assert_eq!(state.previous.volume, guid(TAG, 3));
    let expected = if published {
        (0, 13, 44, 12, 3, 31, 40)
    } else {
        (1, 12, 3, 7, 2, 30, 38)
    };
    let selected = scan(&mut device, state.current, state.previous);
    let retained = scan(&mut device, state.previous, state.current);
    assert_eq!(
        (
            state.slot,
            state.current.generation.get(),
            state.current.root_lba,
            state.previous.generation.get(),
            state.previous.root_lba,
            selected.files,
            selected.owned_blocks
        ),
        expected
    );
    assert_eq!((selected.directories, selected.file_bytes), (1, 0));
    assert_eq!(
        (
            retained.directories,
            retained.files,
            retained.file_bytes,
            retained.owned_blocks
        ),
        (1, 30, 0, 38)
    );
    assert!(device.events.is_empty());
    state
}

fn sha256(image: &[u8]) -> String {
    let mut child = Command::new("sha256sum")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(image).unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(result.status.success());
    String::from_utf8(result.stdout)
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .to_owned()
}

#[test]
fn root_index_growth_oracle_exact_bytes_and_retained_inventories() {
    let (mut initial, mut expected) = images();
    assert_eq!(initial.len(), TOTAL as usize * SECTOR);
    assert_eq!(expected.len(), initial.len());
    let changed: Vec<_> = initial
        .chunks_exact(SECTOR)
        .zip(expected.chunks_exact(SECTOR))
        .enumerate()
        .filter_map(|(lba, (old, new))| (old != new).then_some(lba))
        .collect();
    assert_eq!(changed, [64, 104, 105, 106, 107, 108]);
    let before = verify_inventory(&mut initial, false);
    let after = verify_inventory(&mut expected, true);
    assert_eq!(after.previous, before.current);
    let g = geometry(LAST);
    let root = volume::Root::parse(g, 44, sector(&mut expected, 44)).unwrap();
    assert_eq!(root.directory, root_identity());
    assert!(root.directory_extents().eq([extent(4, 5), extent(40, 41)]));
    assert!(root.index_extents().eq([extent(6, 7), extent(41, 43)]));
    let leaf = directory::Directory::parse(sector(&mut expected, 40)).unwrap();
    assert_eq!(leaf.entries().count(), 16);
    assert_eq!(leaf.lookup(NEW_NAME).unwrap(), file(NEW_NAME, CREATED));
    let first = inode_index::Index::parse(g, 41, sector(&mut expected, 41)).unwrap();
    assert!(
        first
            .entries()
            .eq((11..26).map(|inode| index(inode, inode)))
    );
    let second = inode_index::Index::parse(g, 42, sector(&mut expected, 42)).unwrap();
    assert!(
        second.entries().eq((26..40)
            .map(|inode| index(inode, inode))
            .chain(std::iter::once(index(CREATED, 43))))
    );
    let inode = inode::Inode::parse(g, 43, sector(&mut expected, 43)).unwrap();
    assert_eq!(inode.metadata(), metadata(CREATED));
    assert_eq!(inode.extents().count(), 0);
    assert_eq!(
        after.current.root_checksum,
        root_checksum(sector(&mut expected, 44))
    );
    assert_eq!(sha256(&initial), INITIAL_SHA256);
    assert_eq!(sha256(&expected), PUBLISHED_SHA256);
    assert_eq!(after.current.root_checksum, PUBLISHED_ROOT_CRC);
}

/// Report the first differing byte instead of dumping the entire 2 MiB image.
fn assert_image_eq(actual: &[u8], expected: &[u8]) {
    assert_eq!(actual.len(), expected.len());
    let difference = actual
        .iter()
        .zip(expected)
        .position(|(left, right)| left != right);
    assert_eq!(difference, None, "complete fixture image differs");
}

#[test]
fn root_index_growth_oracle_matches_actual_portable_publication_and_reopen() {
    let (mut actual, expected) = images();
    let before = verify_inventory(&mut actual, false);
    let p = partition(&mut actual);
    let published;
    {
        let mut device = Memory::partition(&mut actual, p);
        {
            let mut mounted = WritableMount::<_, 2, 2>::mount(
                &mut device,
                guid(TAG, 3),
                &mut [0; SECTOR],
                inventory::Scratch {
                    nodes: &mut [inventory::Node::default(); 32],
                    jobs: &mut [inventory::DirectoryJob::default(); 1],
                    claims: &mut [EMPTY; 64],
                    root: &mut [0; SECTOR],
                    leaf: &mut [0; SECTOR],
                    inode: &mut [0; SECTOR],
                },
                8,
            )
            .unwrap();
            assert_eq!(mounted.checkpoint(), before.current);
            mounted.register(id(1), OWNER).unwrap();
            let result = mounted
                .create_name(
                    id(1),
                    NEW_NAME,
                    Creation::File { mode: 0o640 },
                    &[],
                    namespace_edit::Scratch {
                        nodes: &mut [inventory::Node::default(); 32],
                        jobs: &mut [inventory::DirectoryJob::default(); 1],
                        current_claims: &mut [EMPTY; 64],
                        previous_claims: &mut [EMPTY; 64],
                        root: &mut [0; SECTOR],
                        leaf: &mut [0; SECTOR],
                        index: &mut [0; SECTOR],
                        new_leaf: &mut [0; SECTOR],
                        new_index: &mut [0; SECTOR],
                        transfer: &mut [0; SECTOR],
                    },
                    8,
                )
                .unwrap();
            let Outcome::Committed(commit) = result else {
                panic!("fixture must publish")
            };
            assert_eq!(
                (
                    commit.slot,
                    commit.checkpoint.generation,
                    commit.checkpoint.root_lba
                ),
                (0, id(13), 44)
            );
            published = commit.checkpoint;
            let descriptor = mounted
                .open(
                    id(1),
                    NEW_NAME,
                    Access::ReadOnly,
                    LookupScratch {
                        root: &mut [0; SECTOR],
                        path: PathScratch {
                            extents: &mut [EMPTY; 8],
                            index: &mut [None; 64],
                            sector: &mut [0; SECTOR],
                            inode: &mut [0; SECTOR],
                        },
                        limits: limits(),
                    },
                )
                .unwrap();
            mounted.close(id(1), descriptor).unwrap();
            mounted.remove(id(1)).unwrap();
            assert_eq!(mounted.ownership(), OwnershipSummary::default());
            let release = mounted.finish_release().unwrap();
            assert_eq!(release.last_verified_checkpoint, published);
            assert!(!release.recovery_required);
        }
        use Event::{Flush, Write};
        assert_eq!(
            device.events,
            [
                Write(107),
                Write(104),
                Write(105),
                Write(106),
                Write(108),
                Flush,
                Write(64),
                Flush
            ]
        );
    }
    assert_image_eq(&actual, &expected);
    let after = verify_inventory(&mut actual, true);
    assert_eq!(after.current, published);
    assert_eq!(after.previous, before.current);
    let p = partition(&mut actual);
    {
        let mut device = Memory::partition(&mut actual, p);
        {
            let mut root = [0; SECTOR];
            let mut mounted = MountedVolume::<_, 2, 2>::mount(
                &mut device,
                guid(TAG, 3),
                &mut root,
                inventory::Scratch {
                    nodes: &mut [inventory::Node::default(); 32],
                    jobs: &mut [inventory::DirectoryJob::default(); 1],
                    claims: &mut [EMPTY; 64],
                    root: &mut [0; SECTOR],
                    leaf: &mut [0; SECTOR],
                    inode: &mut [0; SECTOR],
                },
                8,
            )
            .unwrap();
            assert_eq!(mounted.checkpoint(), published);
            mounted.register(id(1), OWNER).unwrap();
            for name in names()
                .iter()
                .map(String::as_str)
                .chain(std::iter::once(NEW_NAME))
            {
                let descriptor = mounted
                    .open(
                        id(1),
                        name,
                        PathScratch {
                            extents: &mut [EMPTY; 8],
                            index: &mut [None; 64],
                            sector: &mut [0; SECTOR],
                            inode: &mut [0; SECTOR],
                        },
                        limits(),
                    )
                    .unwrap();
                let mut data = [0x5a];
                assert_eq!(
                    mounted.read(
                        id(1),
                        descriptor,
                        &mut data,
                        ReadScratch {
                            inode: &mut [0; SECTOR],
                            sector: &mut [0; SECTOR],
                            limit: NonZeroU32::MIN
                        }
                    ),
                    Ok(0)
                );
                assert_eq!(data, [0x5a]);
                mounted.close(id(1), descriptor).unwrap();
            }
            mounted.remove(id(1)).unwrap();
            assert_eq!(mounted.ownership(), OwnershipSummary::default());
            assert_eq!(
                mounted.finish_release().unwrap().last_verified_checkpoint,
                published
            );
        }
        assert!(device.events.is_empty());
    }
    assert_image_eq(&actual, &expected);
}

fn limits() -> Limits {
    Limits {
        directory_blocks: NonZeroU32::new(2).unwrap(),
        index_blocks: NonZeroU32::new(3).unwrap(),
        data_transfer: NonZeroU32::MIN,
    }
}
