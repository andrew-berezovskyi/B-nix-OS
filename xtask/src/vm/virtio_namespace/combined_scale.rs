//! Independent ordinary-media wire oracle for a large report and multipage namespace.

// The portable image test checks the same paired inventory contract as the
// explicitly selected read-only service, against independently encoded sectors.
#[cfg(test)]
#[path = "../../../../kernel/src/drivers/pci_storage_native/shape/layout.rs"]
mod layout;
#[cfg(test)]
mod patch_plan;
#[cfg(test)]
#[path = "../../../../kernel/src/drivers/pci_storage_native/shape/snapshot_reads.rs"]
mod snapshot_reads;
#[cfg(test)]
#[path = "../../../../kernel/src/drivers/pci_storage_native/shape/wire.rs"]
mod wire;

use super::*;
use bnix_rootfs::{
    directory::{self, Entry, Kind},
    file::Credentials,
    inode, inode_index,
    space::Extent,
    volume::{self, RootDirectory},
};
use std::path::Path;

#[cfg(test)]
use bnix_gpt::block::{self, BlockDevice, Copies};
#[cfg(test)]
use bnix_rootfs::{
    inventory, recover,
    volume_read::{Limits, PathScratch, Reader},
};
#[cfg(test)]
use layout::contract::{self, Tree};
#[cfg(test)]
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    num::NonZeroU32,
    ops::Range,
    time::{SystemTime, UNIX_EPOCH},
};

const TAG: u8 = 0x43;
const DISK_BLOCKS: usize = 143_360;
const PARTITION_BLOCKS: u64 = 131_072;
const LAST: u64 = FIRST + PARTITION_BLOCKS - 1;
const WIDTH: usize = SECTOR;
const FILES: usize = 1015;
const LENGTH: usize = 32 * 1024 * 1024;
const HALF: usize = LENGTH / 2;
const OFFSET: usize = HALF - 2;
const PATCH: &[u8; 5] = b"RANGE";
const LEAF: u64 = 4;
const INDEX: u64 = 55;
const METADATA: u64 = 90;
const FREE: u64 = METADATA + FILES as u64;
const OWNER: Credentials = Credentials {
    uid: 1001,
    gid: 2002,
};
#[cfg(test)]
const EMPTY: Extent = Extent { start: 0, end: 0 };
const OLD_DATA: [Extent; 2] = [extent(70_000, 102_768), extent(2_000, 34_768)];
const GUARDS: [(u64, u8); 4] = [(1999, 0x47), (34768, 0x48), (69999, 0x49), (102768, 0x4a)];
const NEW_INODE: u64 = (1 << 63) | 10;
#[cfg(test)]
const INITIAL_CRC: u32 = 0x6a64_d240;
#[cfg(test)]
const PUBLISHED_CRC: u32 = 0x514c_1624;
const INITIAL_SHA256: &str = "ce19f5bad0733387959eb475650d4158d476f40a51be8437e9130f7e1c9b4033";
const PATCHED_SHA256: &str = "d2441c22406b8e2521f377c4294c5a978b48b1f5a35d5bfda41729ea60f5b459";
const CREATED_SHA256: &str = "1441b39a1c09f8a33dc6c76d6c93bd10544eeed555e6b085a1c1164d46636d27";

/// Every boot uses its own private regular file. No phase accepts a device
/// path, imports an existing image, or expects any guest modifications.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CombinedPhase {
    Initial,
    Patched,
    Created,
    RetainedName,
    InitialName,
    MaskedLeft,
    MaskedRight,
    RetainedSource,
    ActivePatch,
    WrongTag,
}

impl CombinedPhase {
    pub(crate) fn sha256(self) -> Option<&'static str> {
        Some(match self {
            Self::Initial => INITIAL_SHA256,
            Self::MaskedLeft => "71b3acf96a1c9d24ee655f5969e9361324716a2de6bccdc4ab69a4621c359910",
            Self::MaskedRight => "5f48b6e2adf2ec8d983b5b5587aab0b60bfe4d951e50d010abb33c5ac7cb17e1",
            Self::RetainedSource => {
                "8ad7c01837670b8db2b16d55c44ed5e822975e31ee02e28028e8580bf74778f3"
            }
            Self::ActivePatch => "0a9c3ebdf9f8c9c719280f749dfe88f61c338f30844ee3cfa94d8ea1fcd75f9f",
            Self::Patched => PATCHED_SHA256,
            Self::Created => CREATED_SHA256,
            Self::InitialName => "7f679b5021baff270eb21e9bae5bcc13cb3bcf1211dcf244d05dedead847dc5c",
            Self::RetainedName => {
                "ac112ee45daa0683e555eb552c2a32aa9299f2aa8233ffd088bf8fc2742da0db"
            }
            Self::WrongTag => "d78e248e029321ac733bfb04633f20ef3b7d4669177f557e40d369942408fe4f",
        })
    }

    pub(in crate::vm) fn create(self, output: &Path) -> Result<super::super::virtio_write::Disk> {
        // A different disk GUID also changes the derived partition GUID.
        // Both GPT copies and all inner volume sectors remain well-formed.
        let mut image = initial_image(if self == Self::WrongTag { 0x42 } else { TAG });
        if matches!(
            self,
            Self::Patched
                | Self::Created
                | Self::RetainedName
                | Self::RetainedSource
                | Self::ActivePatch
        ) {
            expected_patch(&mut image);
        }
        if matches!(self, Self::Created | Self::RetainedName) {
            expected_create(&mut image);
        }
        if matches!(self, Self::RetainedName | Self::InitialName) {
            alternate_retained_leaf(sector(&mut image, 54));
        }
        // Flip only a byte the prospective five-byte patch would hide.
        // Source validation must precede projection onto either fragment.
        match self {
            Self::MaskedLeft | Self::RetainedSource => sector(&mut image, 102_767)[510] ^= 1,
            Self::ActivePatch => sector(&mut image, 1106)[2] ^= 1,
            Self::MaskedRight => sector(&mut image, 2_000)[2] ^= 1,
            _ => {}
        }
        let mut reference = Vec::new();
        reference.try_reserve_exact(image.len())?;
        reference.extend_from_slice(&image);
        super::super::virtio_write::Disk::create_with_geometry(
            output,
            &image,
            reference,
            DISK_BLOCKS,
        )
    }
}

const fn extent(start: u64, end: u64) -> Extent {
    Extent { start, end }
}
fn geometry() -> Geometry {
    Geometry::new(WIDTH as u32, PARTITION_BLOCKS).unwrap()
}
fn root_meta() -> RootDirectory {
    RootDirectory {
        inode: id(1),
        uid: OWNER.uid,
        gid: OWNER.gid,
        mode: 0o750,
    }
}
fn fixture_byte(index: usize, patched: bool) -> u8 {
    if patched && (OFFSET..OFFSET + PATCH.len()).contains(&index) {
        return PATCH[index - OFFSET];
    }
    (index * 31 + index / 257 * 17 + index / 1_048_576 * 113) as u8
}
fn file_metadata(identity: u64, length: u64) -> inode::Metadata {
    inode::Metadata {
        inode: id(identity),
        len_bytes: length,
        uid: OWNER.uid,
        gid: OWNER.gid,
        mode: 0o640,
    }
}
fn names() -> Vec<String> {
    (0..FILES - 1)
        .map(|ordinal| format!("f{ordinal:04}"))
        .collect()
}
fn initial_directory(names: &[String]) -> Vec<Entry<'_>> {
    let mut rows: Vec<_> = names
        .iter()
        .enumerate()
        .map(|(ordinal, name)| Entry {
            name,
            inode: id(10 + ordinal as u64),
            kind: Kind::File,
        })
        .collect();
    rows.push(Entry {
        name: "report",
        inode: id(2),
        kind: Kind::File,
    });
    rows
}
fn initial_index() -> Vec<inode_index::Entry> {
    let mut rows = vec![inode_index::Entry {
        inode: id(2),
        metadata_lba: METADATA,
    }];
    rows.extend((0..FILES - 1).map(|ordinal| inode_index::Entry {
        inode: id(10 + ordinal as u64),
        metadata_lba: METADATA + 1 + ordinal as u64,
    }));
    rows
}
fn root(image: &mut [u8], lba: u64, directories: &[Extent], indexes: &[Extent]) {
    volume::encode(
        geometry(),
        lba,
        root_meta(),
        directories,
        indexes,
        sector(image, lba),
    )
    .unwrap();
}
fn slot(image: &mut [u8], slot: u64, generation: u64, root_lba: u64) {
    checkpoint(image, geometry(), guid(TAG, 3), slot, generation, root_lba).unwrap();
}

fn initial_image(disk_tag: u8) -> Vec<u8> {
    assert_eq!(FREE, 1105);
    let mut image = partitioned_image(DISK_BLOCKS, FIRST, LAST, guid(disk_tag, 0), guid(TAG, 2));
    let names = names();
    for (page, records) in initial_directory(&names).chunks(20).enumerate() {
        directory::encode(id(1), records, sector(&mut image, LEAF + page as u64)).unwrap();
    }
    let entries = initial_index();
    for (page, records) in entries.chunks(29).enumerate() {
        let lba = INDEX + page as u64;
        inode_index::encode(geometry(), lba, records, sector(&mut image, lba)).unwrap();
    }
    for entry in entries {
        let report = entry.inode == id(2);
        inode::encode(
            geometry(),
            entry.metadata_lba,
            file_metadata(entry.inode.get(), if report { LENGTH as u64 } else { 0 }),
            if report { &OLD_DATA } else { &[] },
            sector(&mut image, entry.metadata_lba),
        )
        .unwrap();
    }
    for (index, lba) in [(0, 2), (1, 3)] {
        root(
            &mut image,
            lba,
            &[extent(LEAF, INDEX)],
            &[extent(INDEX, METADATA)],
        );
        slot(&mut image, index, 7 + index, lba);
    }
    for (lba, value) in GUARDS {
        sector(&mut image, lba).fill(value);
    }
    for (fragment, range) in OLD_DATA.into_iter().enumerate() {
        for lba in range.start..range.end {
            for (position, byte) in sector(&mut image, lba).iter_mut().enumerate() {
                *byte = fixture_byte(
                    fragment * HALF + (lba - range.start) as usize * WIDTH + position,
                    false,
                );
            }
        }
    }
    image
}

fn expected_patch(image: &mut [u8]) {
    let old_last: [u8; WIDTH] = sector(image, OLD_DATA[0].end - 1).try_into().unwrap();
    let old_first: [u8; WIDTH] = sector(image, OLD_DATA[1].start).try_into().unwrap();
    sector(image, 1105).copy_from_slice(&old_last);
    sector(image, 1106).copy_from_slice(&old_first);
    sector(image, 1105)[WIDTH - 2..].copy_from_slice(&PATCH[..2]);
    sector(image, 1106)[..3].copy_from_slice(&PATCH[2..]);
    inode::encode(
        geometry(),
        1107,
        file_metadata(2, LENGTH as u64),
        &[
            extent(70000, 102767),
            extent(1105, 1107),
            extent(2001, 34768),
        ],
        sector(image, 1107),
    )
    .unwrap();
    let mut rows = initial_index();
    rows[0].metadata_lba = 1107;
    inode_index::encode(geometry(), 1108, &rows[..29], sector(image, 1108)).unwrap();
    root(
        image,
        1109,
        &[extent(4, 55)],
        &[extent(1108, 1109), extent(56, 90)],
    );
    slot(image, 0, 9, 1109);
}

// Generation 10 uses leaf 1110. Only generation 9 still uses leaf 54.
// Re-encode a valid sorted page with identical inode and extent ownership.
fn alternate_retained_leaf(page: &mut [u8]) {
    let names = names();
    let mut rows = initial_directory(&names);
    rows[1000].name = "f1000a";
    directory::encode(id(1), &rows[1000..], page).unwrap();
}

fn expected_create(image: &mut [u8]) {
    let names = names();
    let directory = initial_directory(&names);
    let mut rows = directory[1000..].to_vec();
    rows.push(Entry {
        name: "zzzz",
        inode: id(NEW_INODE),
        kind: Kind::File,
    });
    directory::encode(id(1), &rows, sector(image, 1110)).unwrap();
    let index = initial_index();
    let mut rows = index[986..].to_vec();
    rows.push(inode_index::Entry {
        inode: id(NEW_INODE),
        metadata_lba: 1113,
    });
    assert_eq!(rows.len(), 30);
    inode_index::encode(geometry(), 1111, &rows[..15], sector(image, 1111)).unwrap();
    inode_index::encode(geometry(), 1112, &rows[15..], sector(image, 1112)).unwrap();
    inode::encode(
        geometry(),
        1113,
        file_metadata(NEW_INODE, 0),
        &[],
        sector(image, 1113),
    )
    .unwrap();
    root(
        image,
        1114,
        &[extent(4, 54), extent(1110, 1111)],
        &[extent(1108, 1109), extent(56, 89), extent(1111, 1113)],
    );
    slot(image, 1, 10, 1114);
}

#[cfg(test)]
struct Media {
    file: File,
    first: u64,
    geometry: Geometry,
}
#[cfg(test)]
impl BlockDevice for Media {
    type Error = io::Error;
    fn geometry(&self) -> Geometry {
        self.geometry
    }
    fn read_blocks(&mut self, range: Range<u64>, output: &mut [u8]) -> io::Result<usize> {
        assert!(range.start < range.end && range.end <= self.geometry.block_count());
        assert_eq!(output.len(), (range.end - range.start) as usize * WIDTH);
        self.file
            .seek(SeekFrom::Start((self.first + range.start) * WIDTH as u64))?;
        self.file.read_exact(output)?;
        Ok(output.len())
    }
}
#[cfg(test)]
fn open_media(path: &Path, whole: bool) -> Media {
    assert!(fs::symlink_metadata(path).unwrap().is_file());
    let file = File::open(path).unwrap();
    assert_eq!(file.metadata().unwrap().len(), (DISK_BLOCKS * WIDTH) as u64);
    Media {
        file,
        first: if whole { 0 } else { FIRST },
        geometry: if whole {
            Geometry::new(WIDTH as u32, DISK_BLOCKS as u64).unwrap()
        } else {
            geometry()
        },
    }
}
#[cfg(test)]
fn verify_gpt(path: &Path) -> bnix_gpt::Partition {
    let mut disk = open_media(path, true);
    let mut primary = [0; 128 * 128];
    let mut backup = [0; 128 * 128];
    let table = block::discover(&mut disk, &mut [0; WIDTH], &mut primary, &mut backup).unwrap();
    assert!(matches!(table.copies, Copies::Matched));
    assert_eq!(table.header.disk_guid(), guid(TAG, 0));
    assert_eq!(table.header.usable_lbas(), 34..=143326);
    let mut entries = table.table.iter();
    let entry = entries.next().unwrap();
    assert_eq!(
        (
            entry.slot,
            entry.unique_guid,
            entry.type_guid,
            entry.lbas(),
            entry.attributes
        ),
        (1, guid(TAG, 1), guid(TAG, 2), FIRST..=LAST, 0)
    );
    assert!(entries.next().is_none());
    entry
}
#[cfg(test)]
struct ExpectedTree {
    generation: u64,
    root: u64,
    files: usize,
    claims: usize,
}
#[cfg(test)]
fn verify_pair(path: &Path, current: ExpectedTree, peer: ExpectedTree) -> contract::Scratch {
    let generation = current.generation;
    let (mut disk, resources) = checked_inventories(path, current, peer);
    wire::inspect(&mut disk, generation).unwrap();
    resources
}

#[cfg(test)]
fn checked_inventories(
    path: &Path,
    current: ExpectedTree,
    peer: ExpectedTree,
) -> (Media, contract::Scratch) {
    let mut disk = open_media(path, false);
    let state = recover(&mut disk, &mut [0; WIDTH]).unwrap();
    let previous = state.other.unwrap();
    assert_eq!(
        (
            state.slot,
            state.checkpoint.generation.get(),
            state.checkpoint.root_lba,
            previous.generation.get(),
            previous.root_lba
        ),
        (
            1 ^ ((current.generation - 8) & 1) as u8,
            current.generation,
            current.root,
            peer.generation,
            peer.root
        )
    );
    assert_eq!(
        (state.checkpoint.volume, previous.volume),
        (guid(TAG, 3), guid(TAG, 3))
    );
    let resources = contract::resources(current.generation);
    let [active, retained] = [
        (state.checkpoint, previous, current.files, current.claims),
        (previous, state.checkpoint, peer.files, peer.claims),
    ]
    .map(|(selected, other, file_count, claim_count)| {
        let mut nodes = vec![inventory::Node::default(); resources.planner.nodes];
        let mut extents = vec![EMPTY; resources.planner.claims];
        let mut sector = [0; WIDTH];
        let summary = inventory::scan(
            &mut disk,
            selected,
            Some(other),
            inventory::Scratch {
                nodes: &mut nodes,
                jobs: &mut [inventory::DirectoryJob::default(); 1],
                claims: &mut extents,
                root: &mut sector,
                leaf: &mut [0; WIDTH],
                inode: &mut [0; WIDTH],
            },
            resources.scan,
        )
        .unwrap();
        let expected_index_pages = 35 + u64::from(selected.generation.get() >= 10);
        assert_eq!(
            (
                summary.directories,
                summary.files,
                summary.file_bytes,
                summary.owned_blocks,
                summary.extent_count
            ),
            (
                1,
                file_count,
                LENGTH as u64,
                4 + 51 + expected_index_pages + file_count as u64 + 65536,
                claim_count
            )
        );
        // scan leaves its validated root sector intact and emits a sorted
        // used prefix. The other checkpoint retains a separate claims bank.
        assert!(summary.extent_count <= extents.len());
        extents.truncate(summary.extent_count);
        Tree {
            point: selected,
            sector,
            summary,
            claims: extents,
        }
    });
    contract::check_pair(disk.geometry(), state.slot, &active, &retained, &resources)
        .expect("combined recovered inventory contract");
    (disk, resources)
}
#[cfg(test)]
fn logical_crc(path: &Path, scratch: &contract::Scratch, patched: bool, created: bool) -> u32 {
    let mut disk = open_media(path, false);
    let mut root = [0; WIDTH];
    let mut reader = Reader::open(&mut disk, guid(TAG, 3), &mut root).unwrap();
    // Match the native read-only owner's fallible index reservation. Bind the
    // slice to the validated record count even if the allocator rounds up.
    let mut index = Vec::new();
    index.try_reserve_exact(scratch.lookup).unwrap();
    index.resize(scratch.lookup, None);
    let allocation = (index.as_ptr(), index.capacity());
    let mut extents = [EMPTY; 8];
    let mut sector = [0; WIDTH];
    let mut inode = [0; WIDTH];
    let transfer = NonZeroU32::new(32).unwrap();
    let limits = || Limits {
        directory_blocks: scratch.path.directory_blocks,
        index_blocks: scratch.path.index_blocks,
        data_transfer: transfer,
    };
    // Lookup loads the complete ordered index, including empty files. An
    // undersized slice must fail even though the report is record zero.
    let mut open_report = |index: &mut [Option<inode_index::Entry>], budget| {
        reader.open_path(
            "report",
            OWNER,
            PathScratch {
                extents: &mut extents,
                index,
                sector: &mut sector,
                inode: &mut inode,
            },
            budget,
        )
    };
    assert!(matches!(
        open_report(&mut index[..scratch.lookup - 1], limits()),
        Err(bnix_rootfs::volume_read::Error::ScratchSize)
    ));
    let mut short_directory = limits();
    short_directory.directory_blocks =
        NonZeroU32::new(short_directory.directory_blocks.get() - 1).unwrap();
    let mut short_index = limits();
    short_index.index_blocks = NonZeroU32::new(short_index.index_blocks.get() - 1).unwrap();
    for short in [short_directory, short_index] {
        assert!(matches!(
            open_report(&mut index, short),
            Err(bnix_rootfs::volume_read::Error::Budget)
        ));
    }
    let handle = open_report(&mut index, limits()).unwrap();
    assert_eq!(
        (handle.inode_id(), handle.len_bytes()),
        (id(2), LENGTH as u64)
    );
    assert!(index.iter().all(Option::is_some));
    println!(
        "lookup records={} capacity={} bytes={} directory={} index={} short=ScratchSize",
        index.len(),
        index.capacity(),
        core::mem::size_of_val(index.as_slice()),
        scratch.path.directory_blocks,
        scratch.path.index_blocks,
    );
    let mut crc = u32::MAX;
    let mut buffer = [0; 16 * 1024];
    for offset in (0..LENGTH).step_by(buffer.len()) {
        assert_eq!(
            reader
                .read_open(
                    &handle,
                    offset as u64,
                    &mut buffer,
                    &mut inode,
                    &mut sector,
                    transfer
                )
                .unwrap(),
            buffer.len()
        );
        for (position, &byte) in buffer.iter().enumerate() {
            assert_eq!(byte, fixture_byte(offset + position, patched));
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
            }
        }
    }
    buffer.fill(0xa5);
    assert_eq!(
        reader
            .read_open(
                &handle,
                LENGTH as u64,
                &mut buffer,
                &mut inode,
                &mut sector,
                transfer
            )
            .unwrap(),
        0
    );
    assert_eq!(buffer, [0xa5; 16 * 1024]);
    // Validate names at both ends of the ordered namespace and the new
    // generated identity through independent fresh reader lookups.
    for name in ["f0000", "f1013", "zzzz"] {
        let result = reader.open_path(
            name,
            OWNER,
            PathScratch {
                extents: &mut extents,
                index: &mut index,
                sector: &mut sector,
                inode: &mut inode,
            },
            limits(),
        );
        if name == "zzzz" && !created {
            assert!(matches!(
                result,
                Err(bnix_rootfs::volume_read::Error::Missing)
            ));
        } else {
            let empty = result.unwrap();
            assert_eq!(empty.len_bytes(), 0);
            if name == "zzzz" {
                assert_eq!(empty.inode_id(), id(NEW_INODE));
            }
            let mut byte = [0xa5];
            assert_eq!(
                reader
                    .read_open(&empty, 0, &mut byte, &mut inode, &mut sector, transfer)
                    .unwrap(),
                0
            );
            assert_eq!(byte, [0xa5]);
        }
    }
    assert_eq!((index.as_ptr(), index.capacity()), allocation);
    !crc
}
#[cfg(test)]
fn full_compare(path: &Path, expected: &[u8]) -> String {
    let mut file = File::open(path).unwrap();
    let mut buffer = [0; 64 * 1024];
    assert_eq!(file.metadata().unwrap().len(), expected.len() as u64);
    for chunk in expected.chunks(buffer.len()) {
        file.read_exact(&mut buffer[..chunk.len()]).unwrap();
        assert_eq!(&buffer[..chunk.len()], chunk);
    }
    assert_eq!(file.read(&mut buffer[..1]).unwrap(), 0);
    let output = std::process::Command::new("sha256sum")
        .arg(path)
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout)
        .unwrap()
        .split_ascii_whitespace()
        .next()
        .unwrap()
        .to_string()
}
#[cfg(test)]
fn publish_expected(
    path: &Path,
    file: &mut File,
    image: &mut [u8],
    order: &[u64],
    checkpoint: u64,
    encode: impl FnOnce(&mut [u8]),
) {
    let before = recover(&mut open_media(path, false), &mut [0; WIDTH]).unwrap();
    assert_eq!(u64::from(before.slot), checkpoint ^ 1);
    let retained = before.other.unwrap();
    let previous: [u8; WIDTH] = sector(image, checkpoint).try_into().unwrap();
    let old: Vec<[u8; WIDTH]> = order
        .iter()
        .chain(core::iter::once(&checkpoint))
        .map(|&lba| sector(image, lba).try_into().unwrap())
        .collect();
    encode(image);
    for (&lba, prior) in order.iter().chain(core::iter::once(&checkpoint)).zip(old) {
        assert_ne!(sector(image, lba), &prior);
    }
    let mut write = |lba| {
        file.seek(SeekFrom::Start((FIRST + lba) * WIDTH as u64))
            .unwrap();
        file.write_all(sector(image, lba)).unwrap();
    };
    for &lba in order {
        write(lba);
        // Read each staged prefix through a new descriptor. No prefix can
        // publish a generation or replace either retained checkpoint.
        let cut = recover(&mut open_media(path, false), &mut [0; WIDTH]).unwrap();
        assert_eq!(cut.slot, before.slot);
        assert_eq!(cut.checkpoint, before.checkpoint);
        assert_eq!(cut.other.unwrap(), retained);
    }
    file.sync_all().unwrap();
    // Exercise a torn generation, root identity and record checksum. Some
    // prefix lengths can produce the complete new record if the suffix is
    // identical. Only genuinely mixed records must fail checksum validation.
    let next: [u8; WIDTH] = sector(image, checkpoint).try_into().unwrap();
    let mut rejected = 0;
    for prefix in [25, 33, 60, 61, 62, 63] {
        let mut torn = previous;
        torn[..prefix].copy_from_slice(&next[..prefix]);
        if torn == previous || torn == next {
            continue;
        }
        file.seek(SeekFrom::Start((FIRST + checkpoint) * WIDTH as u64))
            .unwrap();
        file.write_all(&torn).unwrap();
        file.sync_all().unwrap();
        let cut = recover(&mut open_media(path, false), &mut [0; WIDTH]).unwrap();
        assert_eq!(cut.slot, before.slot);
        assert_eq!(cut.checkpoint, before.checkpoint);
        assert!(matches!(
            cut.other,
            Err(bnix_rootfs::CopyError::Format(
                bnix_rootfs::FormatError::Checksum
            ))
        ));
        let mut observed = [0; WIDTH];
        file.seek(SeekFrom::Start((FIRST + checkpoint) * WIDTH as u64))
            .unwrap();
        file.read_exact(&mut observed).unwrap();
        assert_eq!(observed, torn);
        rejected += 1;
    }
    assert!(rejected >= 3);
    println!("slot={checkpoint} staged={} mixed={rejected}", order.len());
    let patched = before.checkpoint.generation.get() == 9;
    let expected = if patched { PUBLISHED_CRC } else { INITIAL_CRC };
    let prior_scratch = contract::resources(before.checkpoint.generation.get());
    assert_eq!(logical_crc(path, &prior_scratch, patched, false), expected);
    file.seek(SeekFrom::Start((FIRST + checkpoint) * WIDTH as u64))
        .unwrap();
    file.write_all(sector(image, checkpoint)).unwrap();
    file.sync_all().unwrap();
}

// Damage only the private image after its complete three-generation oracle
// has passed. Readers reopen read-only and must never repair either copy.
#[cfg(test)]
fn verify_scale_fallback(path: &Path, file: &mut File, image: &mut [u8]) {
    use bnix_rootfs::{CopyError, RecoveryError, volume_read};
    let flip = |file: &mut File, image: &mut [u8], lba: u64| {
        let block = sector(image, lba);
        let offset = if lba == 1 { 60 } else { WIDTH - 1 };
        block[offset] ^= 1;
        file.seek(SeekFrom::Start((FIRST + lba) * WIDTH as u64))
            .unwrap();
        file.write_all(block).unwrap();
        file.sync_all().unwrap();
    };
    // Gen 10 occupies slot 1. Corrupt its record and then, independently,
    // its root. Gen 9 must retain the RANGE patch but not the new name.
    for lba in [1, 1114] {
        flip(file, image, lba);
        let state = recover(&mut open_media(path, false), &mut [0; WIDTH]).unwrap();
        assert_eq!(
            (
                state.slot,
                state.checkpoint.generation,
                state.checkpoint.root_lba
            ),
            (0, id(9), 1109)
        );
        assert_eq!(state.checkpoint.volume, guid(TAG, 3));
        if lba == 1 {
            assert!(matches!(
                state.other,
                Err(CopyError::Format(bnix_rootfs::FormatError::Checksum))
            ));
        } else {
            assert!(matches!(state.other, Err(CopyError::RootChecksum)));
        }
        let scratch = contract::resources(state.checkpoint.generation.get());
        assert_eq!(logical_crc(path, &scratch, true, false), PUBLISHED_CRC);
        assert_ne!(full_compare(path, image), CREATED_SHA256);
        if lba == 1114 {
            flip(file, image, 1109);
            assert!(matches!(
                recover(&mut open_media(path, false), &mut [0; WIDTH]),
                Err(RecoveryError::BothInvalid(
                    CopyError::RootChecksum,
                    CopyError::RootChecksum
                ))
            ));
            assert!(matches!(
                Reader::open(&mut open_media(path, false), guid(TAG, 3), &mut [0; WIDTH]),
                Err(volume_read::Error::Recovery(RecoveryError::BothInvalid(
                    CopyError::RootChecksum,
                    CopyError::RootChecksum
                )))
            ));
            assert_ne!(full_compare(path, image), CREATED_SHA256);
            flip(file, image, 1109);
        }
        flip(file, image, lba);
        assert_eq!(full_compare(path, image), CREATED_SHA256);
    }
}

#[test]
fn combined_scale_gpt_regular_image_matches_independent_wire_and_inventories() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "bnix-combined-scale-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir(&directory).unwrap();
    let path = directory.join("combined.raw");
    println!("disposable={}", path.display());
    let mut image = initial_image(TAG);
    let mut file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    file.write_all(&image).unwrap();
    file.sync_all().unwrap();
    verify_gpt(&path);
    let scratch = verify_pair(
        &path,
        ExpectedTree {
            generation: 8,
            root: 3,
            files: FILES,
            claims: 1021,
        },
        ExpectedTree {
            generation: 7,
            root: 2,
            files: FILES,
            claims: 1021,
        },
    );
    assert_eq!(logical_crc(&path, &scratch, false, false), INITIAL_CRC);
    let initial = full_compare(&path, &image);
    assert_eq!(Some(initial.as_str()), CombinedPhase::Initial.sha256());
    publish_expected(
        &path,
        &mut file,
        &mut image,
        &[1105, 1106, 1107, 1108, 1109],
        0,
        expected_patch,
    );
    let scratch = verify_pair(
        &path,
        ExpectedTree {
            generation: 9,
            root: 1109,
            files: FILES,
            claims: 1023,
        },
        ExpectedTree {
            generation: 8,
            root: 3,
            files: FILES,
            claims: 1021,
        },
    );
    assert_eq!(logical_crc(&path, &scratch, true, false), PUBLISHED_CRC);
    let patched = full_compare(&path, &image);
    assert_eq!(Some(patched.as_str()), CombinedPhase::Patched.sha256());
    publish_expected(
        &path,
        &mut file,
        &mut image,
        &[1113, 1110, 1111, 1112, 1114],
        1,
        expected_create,
    );
    let scratch = verify_pair(
        &path,
        ExpectedTree {
            generation: 10,
            root: 1114,
            files: FILES + 1,
            claims: 1026,
        },
        ExpectedTree {
            generation: 9,
            root: 1109,
            files: FILES,
            claims: 1023,
        },
    );
    assert_eq!(logical_crc(&path, &scratch, true, true), PUBLISHED_CRC);
    let created = full_compare(&path, &image);
    assert_eq!(Some(created.as_str()), CombinedPhase::Created.sha256());
    verify_scale_fallback(&path, &mut file, &mut image);
    println!("initial={initial} patched={patched} created={created}");
    drop(file);
    fs::remove_file(&path).unwrap();
    fs::remove_dir(directory).unwrap();
}

#[test]
fn combined_scale_scratch_reservations_measure_actual_public_types() {
    use core::mem::size_of;
    fn charge<T>(count: usize) -> usize {
        count
            .checked_mul(size_of::<T>())
            .unwrap()
            .max(16)
            .checked_next_power_of_two()
            .unwrap()
    }
    assert_eq!(
        (
            size_of::<inventory::Node>(),
            size_of::<inventory::DirectoryJob>(),
            size_of::<Extent>(),
            size_of::<Option<inode_index::Entry>>()
        ),
        (16, 32, 16, 16)
    );
    let guard = 4 * charge::<u64>((PARTITION_BLOCKS as usize).div_ceil(64));
    let initial_nodes = charge::<inventory::Node>(FILES);
    let grown_nodes = charge::<inventory::Node>(FILES + 1);
    let jobs = charge::<inventory::DirectoryJob>(1);
    let initial_claims = charge::<Extent>(1021);
    let patched_claims = charge::<Extent>(1023);
    let grown_claims = charge::<Extent>(1026);
    let index = charge::<Option<inode_index::Entry>>(FILES + 1);
    assert_eq!(
        (
            guard,
            initial_nodes,
            grown_nodes,
            jobs,
            initial_claims,
            patched_claims,
            grown_claims,
            index
        ),
        (65536, 16384, 16384, 32, 16384, 16384, 32768, 16384)
    );
    let driver = grown_nodes + jobs + grown_claims;
    let backend = grown_nodes + jobs + 2 * grown_claims + index;
    println!(
        "actual sizes: Node={} DirectoryJob={} Extent={} Option<Entry>={}; guard={guard} initial_claims={initial_claims} patched_claims={patched_claims} grown_claims={grown_claims} driver={driver} backend={backend} combined={} arena=262144",
        size_of::<inventory::Node>(),
        size_of::<inventory::DirectoryJob>(),
        size_of::<Extent>(),
        size_of::<Option<inode_index::Entry>>(),
        guard + driver + backend
    );
    assert_eq!(guard + driver + backend, 213056);
    // Once the planner borrows the driver's banks, even two full grown
    // claim banks fit alongside the index and guard. This excludes other
    // kernel owners and fragmentation. Native admission still needs a run.
    assert_eq!(guard + backend, 163872);
}

#[test]
fn combined_scale_new_regular_fixture_guid_control_is_immutable() {
    let directory = std::env::temp_dir().join(format!(
        "bnix-combined-control-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&directory).unwrap();
    let phase = CombinedPhase::WrongTag;
    let disk = phase.create(&directory).unwrap();
    disk.verify_committed().unwrap();
    let expected = initial_image(0x42);
    let digest = full_compare(disk.path(), &expected);
    let mut whole = open_media(disk.path(), true);
    let mut primary = [0; 128 * 128];
    let mut backup = [0; 128 * 128];
    let table = block::discover(&mut whole, &mut [0; WIDTH], &mut primary, &mut backup).unwrap();
    assert!(matches!(table.copies, Copies::Matched));
    assert_eq!(table.header.disk_guid(), guid(0x42, 0));
    let path = disk.path().to_owned();
    drop(whole);
    drop(disk);
    fs::remove_file(&path).unwrap();
    fs::remove_dir(path.parent().unwrap()).unwrap();
    fs::remove_dir(directory).unwrap();
    assert_eq!(phase.sha256(), Some(digest.as_str()));
}

#[test]
fn combined_scale_prospective_patch_requires_intact_pair_and_all_staged_bytes() {
    use bnix_rootfs::publication_guard::Counts;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path =
        std::env::temp_dir().join(format!("bnix-precommit-{}-{nonce}.raw", std::process::id()));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)
        .unwrap();
    let mut image = initial_image(TAG);
    let previous: [u8; WIDTH] = sector(&mut image, 0).try_into().unwrap();
    expected_patch(&mut image);
    let next: [u8; WIDTH] = sector(&mut image, 0).try_into().unwrap();
    sector(&mut image, 0).copy_from_slice(&previous);
    file.write_all(&image).unwrap();
    file.sync_all().unwrap();
    let prefix = Counts {
        writes: 5,
        flushes: 1,
        commits: 0,
    };
    let rejected = Err("combined-wire");
    // A complete image cannot substitute for the acknowledged root barrier.
    // Reject before any sector read, even for valid-looking proposed bytes.
    let mut reader = open_media(&path, false);
    for writes in (0..=7).chain([u64::MAX]) {
        for flushes in [0, 1, 2, u64::MAX] {
            for commits in [0, 1, u64::MAX] {
                let counts = Counts {
                    writes,
                    flushes,
                    commits,
                };
                if counts != prefix {
                    assert_eq!(
                        wire::before_patch_commit(&mut reader, counts, 0, &next),
                        rejected
                    );
                }
            }
        }
    }
    assert_eq!(reader.file.stream_position().unwrap(), 0);
    reader.geometry = Geometry::new(WIDTH as u32, PARTITION_BLOCKS + 1).unwrap();
    assert_eq!(
        wire::before_patch_commit(&mut reader, prefix, 0, &next),
        rejected
    );
    assert_eq!(reader.file.stream_position().unwrap(), 0);
    drop(reader);
    let check = |slot, candidate: &[u8; WIDTH]| {
        wire::before_patch_commit(&mut open_media(&path, false), prefix, slot, candidate)
    };
    assert_eq!(check(0, &next), Ok(()));
    assert_eq!(check(1, &next), rejected);
    assert_eq!(check(0, &previous), rejected);
    let mut torn = next;
    torn[60] ^= 1;
    assert_eq!(check(0, &torn), rejected);
    let mut overwrite = |lba, bytes: &[u8]| {
        file.seek(SeekFrom::Start((FIRST + lba) * WIDTH as u64))
            .unwrap();
        file.write_all(bytes).unwrap();
        file.sync_all().unwrap();
    };
    for (lba, offset) in [
        (0, 60),
        (1, 60),
        (2, 0),
        (3, 0),
        (54, 4),
        (90, 30),
        (1105, 0),
        (1105, WIDTH - 1),
        (1106, 0),
        (1106, WIDTH - 1),
        (1107, 32),
        (1108, 31),
        (1109, 30),
    ] {
        let page = sector(&mut image, lba);
        page[offset] ^= 1;
        overwrite(lba, page);
        assert_eq!(check(0, &next), rejected, "block {lba} byte {offset}");
        page[offset] ^= 1;
        overwrite(lba, page);
    }
    // The staged bytes still match the independent oracle. Source bytes
    // hidden under the edit are needed to reopen the retained report.
    for (lba, offset) in [(102767, WIDTH - 2), (2000, 2)] {
        let page = sector(&mut image, lba);
        page[offset] ^= 1;
        overwrite(lba, page);
        assert_eq!(check(0, &next), Err("combined-report-source"));
        page[offset] ^= 1;
        overwrite(lba, page);
    }
    assert_eq!(check(0, &next), Ok(()));
    full_compare(&path, &image);
    overwrite(0, &next);
    assert_eq!(check(0, &next), rejected);
    wire::inspect(&mut open_media(&path, false), 9).unwrap();
    // After slot zero changes, generation eight is still a recovery root.
    // Its two replaced sectors are invisible to a generation-nine file read.
    for (lba, offset, reason) in [
        (102_767, WIDTH - 2, "combined-report-source"),
        (2_000, 2, "combined-report-source"),
        (1105, WIDTH - 2, "combined-wire"),
        (1106, 2, "combined-wire"),
    ] {
        let page = sector(&mut image, lba);
        page[offset] ^= 1;
        overwrite(lba, page);
        assert_eq!(
            wire::inspect(&mut open_media(&path, false), 9),
            Err(reason),
            "corrupted report boundary at {lba}"
        );
        page[offset] ^= 1;
        overwrite(lba, page);
    }
    wire::inspect(&mut open_media(&path, false), 9).unwrap();
    drop(file);
    fs::remove_file(path).unwrap();
}

#[test]
fn combined_scale_wire_requires_exact_metadata_beyond_both_ownership_scans() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory = std::env::temp_dir().join(format!(
        "bnix-combined-metadata-{}-{nonce}",
        std::process::id()
    ));
    fs::create_dir(&directory).unwrap();
    let path = directory.join("metadata.raw");
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)
        .unwrap();
    let mut initial = initial_image(TAG);
    expected_patch(&mut initial);
    expected_create(&mut initial);
    file.write_all(&initial).unwrap();
    file.sync_all().unwrap();
    let rescan = || {
        checked_inventories(
            &path,
            ExpectedTree {
                generation: 10,
                root: 1114,
                files: FILES + 1,
                claims: 1026,
            },
            ExpectedTree {
                generation: 9,
                root: 1109,
                files: FILES,
                claims: 1023,
            },
        )
        .0
    };
    let mut disk = rescan();
    wire::inspect(&mut disk, 10).unwrap();
    drop(disk);

    // Every case edits one sector of this disposable, newly created image.
    // Restore that sector before the next observation; compare the entire
    // resulting regular file to the original oracle after the final case.
    let mut reject = |lba: u64, candidate: [u8; WIDTH], valid_inventory: bool| {
        let original = sector(&mut initial, lba);
        assert_ne!(candidate.as_slice(), original);
        let offset = (FIRST + lba) * WIDTH as u64;
        file.seek(SeekFrom::Start(offset)).unwrap();
        file.write_all(&candidate).unwrap();
        file.sync_all().unwrap();
        let mut observed = if valid_inventory {
            rescan()
        } else {
            open_media(&path, false)
        };
        assert_eq!(wire::inspect(&mut observed, 10), Err("combined-wire"));
        drop(observed);
        file.seek(SeekFrom::Start(offset)).unwrap();
        file.write_all(original).unwrap();
        file.sync_all().unwrap();
    };

    // A valid selected leaf with a different final name leaves the inode
    // associations, file totals and physical claims identical.
    let names = names();
    let leaves = initial_directory(&names);
    let mut rows = leaves[1000..].to_vec();
    rows.push(Entry {
        name: "zzzy",
        inode: id(NEW_INODE),
        kind: Kind::File,
    });
    let mut page = [0; WIDTH];
    directory::encode(id(1), &rows, &mut page).unwrap();
    reject(1110, page, true);

    // The selected root uses 1110. Only the retained generation still
    // references the old final directory page at 54.
    alternate_retained_leaf(&mut page);
    reject(54, page, true);

    // A correctly encoded empty inode can have the wrong credentials.
    let mut empty = file_metadata(10, 0);
    empty.uid += 1;
    inode::encode(geometry(), 91, empty, &[], &mut page).unwrap();
    reject(91, page, true);

    // Check the canonical byte predicate separately from the parser's own
    // padding rule. This case makes no successful inventory assertion.
    inode::encode(
        geometry(),
        1113,
        file_metadata(NEW_INODE, 0),
        &[],
        &mut page,
    )
    .unwrap();
    assert_eq!(page[WIDTH - 1], 0);
    page[WIDTH - 1] = 1;
    assert!(matches!(
        inode::Inode::parse(geometry(), 1113, &page),
        Err(inode::Error::Header)
    ));
    reject(1113, page, false);
    drop(file);
    verify_gpt(&path);
    let mut disk = rescan();
    wire::inspect(&mut disk, 10).unwrap();
    drop(disk);
    assert_eq!(full_compare(&path, &initial), CREATED_SHA256);
    fs::remove_file(&path).unwrap();
    fs::remove_dir(directory).unwrap();
}
