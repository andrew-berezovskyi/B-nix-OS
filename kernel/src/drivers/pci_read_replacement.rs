//! VM-only copy-on-write file replacement through a scoped VirtIO writer.

use bnix_gpt::{
    Geometry, Partition,
    block::{BlockDevice, Copies, partition::PartitionDevice},
};
use bnix_rootfs::{
    Checkpoint,
    commit::{WritableBlockDevice, publish_from},
    directory::{self, Kind},
    file::Credentials,
    inode, inode_index, recover,
    replacement::{self, OccupiedGeneration, Plan, Snapshot},
    space::Extent,
    volume::{self, RootDirectory},
    volume_read,
};
use bnix_virtio_pci::{
    block::BlockConfiguration,
    read::{Error as ReadError, Reader},
};
use core::{
    num::{NonZeroU32, NonZeroU64},
    ops::Range,
};

use super::{
    Access, BYTES, FrameAllocator, ReadBus, Tables,
    blocks::{GptScratch, NativeBlocks},
    probe, probe_device,
    root_commit::WritableDisk,
    serial,
};

const BLOCKS: u64 = 4096;
const FIRST: u64 = 64;
const LAST: u64 = 255;
const VOLUME_BLOCKS: u64 = LAST - FIRST + 1;
const CURRENT_RUN: [Extent; 1] = [Extent { start: 8, end: 14 }];
const PREVIOUS_RUN: [Extent; 1] = [Extent { start: 2, end: 8 }];
const FULL_PINS: [Extent; 1] = [Extent {
    start: 14,
    end: VOLUME_BLOCKS,
}];
const NAME: &str = "report";
const UID: u32 = 1001;
const GID: u32 = 2002;
const FILE: NonZeroU64 = NonZeroU64::new(9).unwrap();
const ROOT: NonZeroU64 = NonZeroU64::MIN;
const NEW_BYTES: usize = 700;
const PLACEMENT: replacement::Placement = replacement::Placement {
    data: Some(Extent { start: 14, end: 16 }),
    inode_lba: 16,
    index_lba: 17,
    root_lba: 18,
};
const ORDER: [Operation; 8] = [
    Operation::Write(14),
    Operation::Write(15),
    Operation::Write(16),
    Operation::Write(17),
    Operation::Write(18),
    Operation::Flush,
    Operation::Write(0),
    Operation::Flush,
];

type DeviceError = ReadError<&'static str>;

const fn guid(kind: u8) -> [u8; 16] {
    [
        kind, 0, 0x38, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
    ]
}

#[derive(Clone, Copy)]
struct Tree {
    root: u64,
    generation: u64,
    bytes: usize,
    multiplier: u8,
    addition: u8,
}

impl Tree {
    fn data(self, index: usize) -> u8 {
        (index as u8)
            .wrapping_mul(self.multiplier)
            .wrapping_add(self.addition)
    }

    fn inode(self) -> inode::Metadata {
        inode::Metadata {
            inode: FILE,
            len_bytes: self.bytes as u64,
            uid: UID,
            gid: GID,
            mode: 0o640,
        }
    }

    fn matches(self, checkpoint: Checkpoint) -> bool {
        checkpoint.volume == guid(3)
            && checkpoint.generation.get() == self.generation
            && checkpoint.root_lba == self.root
    }
}

const OLDER: Tree = Tree {
    root: 2,
    generation: 7,
    bytes: 600,
    multiplier: 11,
    addition: 0x65,
};
const CURRENT: Tree = Tree {
    root: 8,
    generation: 12,
    bytes: 600,
    multiplier: 17,
    addition: 0x42,
};
const NEW: Tree = Tree {
    root: 18,
    generation: 13,
    bytes: NEW_BYTES,
    multiplier: 41,
    addition: 0xa9,
};

/// Exercise only the dedicated disposable q35 replacement fixture.
///
/// # Safety
/// The caller supplies one BSP with initialized heap and an exclusive modern
/// late-added device. Only commit may use a newly created writable regular
/// image; reopen and full require read-only backing.
pub(crate) unsafe fn probe_hotplug_virtio_replacement(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    phase: &str,
) {
    let (bus, result) = match phase {
        // SAFETY: The caller isolates the disposable writable endpoint.
        "commit" => unsafe {
            probe_device(tables, frames, Access::BusMaster, |adapter| {
                commit_fixture(adapter).map(|()| None)
            })
        },
        // SAFETY: These phases use the caller's isolated read-only endpoint.
        "reopen" | "full" => unsafe { probe(tables, frames, |reader| read_fixture(reader, phase)) },
        _ => panic!("unknown VirtIO file replacement fixture phase"),
    };
    let Some(recovered_previous) = result else {
        serial::line(format_args!(
            "BNIX_VIRTIO_REPLACEMENT target=absent bus={bus:02x}"
        ));
        return;
    };
    if let Some(staged) = recovered_previous {
        let staged = u8::from(staged);
        serial::line(format_args!(
            "BNIX_VIRTIO_REPLACEMENT bdf={bus:02x}:00.0 phase=reopen partition=1 first={FIRST} last={LAST} slot=1 generation=12 root_lba=8 previous_generation=7 previous_root=2 bytes=600 old_trees_match=1 file_match=1 staged={staged} status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1",
        ));
        return;
    }
    let evidence = match phase {
        "commit" => {
            "slot=0 generation=13 root_lba=18 previous_generation=12 previous_root=8 bytes=700 old_trees_match=1 file_match=1 writes=6 flushes=2 order=data-inode-index-root-flush-checkpoint-flush"
        }
        "reopen" => {
            "slot=0 generation=13 root_lba=18 previous_generation=12 previous_root=8 bytes=700 old_trees_match=1 file_match=1"
        }
        "full" => {
            "slot=1 generation=12 root_lba=8 previous_generation=7 previous_root=2 old_trees_match=1 outcome=full writes=0 flushes=0 pins=1"
        }
        _ => unreachable!(),
    };
    serial::line(format_args!(
        "BNIX_VIRTIO_REPLACEMENT bdf={bus:02x}:00.0 phase={phase} partition=1 first={FIRST} last={LAST} {evidence} status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1",
    ));
}

fn commit_fixture(adapter: &mut BlockConfiguration<ReadBus<'_>>) -> Result<(), &'static str> {
    let mut disk = WritableDisk::new(adapter, BLOCKS)?;
    let partition = fixture_partition(&mut disk)?;
    let (current, previous, geometry) = {
        let mut view = PartitionDevice::new(&mut disk, partition)
            .map_err(|_| "invalid replacement partition view")?;
        let (current, previous) = verify_snapshot(&mut view, false)?;
        require_unwritten(&mut view)?;
        (current, previous, view.geometry())
    };
    let plan = Plan::new(geometry, allocation(current, previous, &[]), NEW.inode())
        .map_err(|_| "replacement planning failed")?;
    if plan.placement() != PLACEMENT {
        return Err("unexpected replacement placement");
    }

    let payload = core::array::from_fn::<_, NEW_BYTES, _>(|index| NEW.data(index));
    let index = index_sector(geometry, PLACEMENT.index_lba, PLACEMENT.inode_lba)?;
    let root = root_sector(geometry, NEW.root, 9, PLACEMENT.index_lba)?;
    let mut volume = ReplacementVolume {
        disk,
        geometry,
        next: 0,
    };
    let mut scratch = [0; 2 * BYTES];
    let staged = plan
        .stage(&mut volume, &payload, &mut scratch)
        .map_err(|error| {
            serial::line(format_args!("File replacement staging: {error:?}"));
            "replacement staging failed"
        })?;
    if staged.placement() != PLACEMENT || staged.inactive_slot() != 0 {
        return Err("replacement staged placement or checkpoint slot differs");
    }
    let written = volume
        .write_block(PLACEMENT.index_lba, &index)
        .map_err(|error| {
            serial::line(format_args!("File replacement index write: {error:?}"));
            "replacement index write failed"
        })?;
    if written != BYTES {
        return Err("replacement index write did not complete");
    }
    let pair = bnix_rootfs::publication_guard::Snapshot {
        slot: 1,
        current,
        previous,
    };
    let published = publish_from(
        &mut volume,
        geometry,
        pair,
        PLACEMENT.root_lba,
        &root,
        &mut scratch,
    )
    .map_err(|error| {
        serial::line(format_args!("File replacement publication: {error:?}"));
        "replacement publication failed"
    })?;
    if published.slot != 0 || !NEW.matches(published.checkpoint) || volume.next != ORDER.len() {
        return Err("replacement publication did not complete the exact sequence");
    }
    verify_snapshot(&mut volume, true)?;
    verify_file(&mut volume, NEW)
}

fn read_fixture(
    reader: &mut Reader<'_, ReadBus<'_>>,
    phase: &str,
) -> Result<Option<bool>, &'static str> {
    let mut disk = NativeBlocks::new(reader, BLOCKS)?;
    let partition = fixture_partition(&mut disk)?;
    let mut volume = PartitionDevice::new(&mut disk, partition)
        .map_err(|_| "invalid read-only replacement partition view")?;
    if phase == "reopen" {
        let (_, _, published) = inspect_snapshot(&mut volume)?;
        if published {
            verify_file(&mut volume, NEW)?;
            return Ok(None);
        }
        let staged = verify_unpublished(&mut volume)?;
        verify_file(&mut volume, CURRENT)?;
        return Ok(Some(staged));
    }
    let (current, previous) = verify_snapshot(&mut volume, false)?;
    require_unwritten(&mut volume)?;
    if !matches!(
        Plan::new(
            volume.geometry(),
            allocation(current, previous, &FULL_PINS),
            NEW.inode()
        ),
        Err(replacement::PlanError::Full)
    ) {
        return Err("replacement planner did not report exhausted reservations");
    }
    Ok(None)
}

pub(super) fn fixture_partition(
    disk: &mut impl BlockDevice<Error = DeviceError>,
) -> Result<Partition, &'static str> {
    let mut scratch = GptScratch::new()?;
    let table = scratch.discover(disk).map_err(|error| {
        serial::line(format_args!("File replacement GPT: {error:?}"));
        "replacement GPT invalid"
    })?;
    if !matches!(table.copies, Copies::Matched)
        || table.header.disk_guid() != guid(0)
        || table.header.usable_lbas() != (34..=4062)
    {
        return Err("unexpected replacement GPT identity");
    }
    let mut entries = table.table.iter();
    let entry = entries.next().ok_or("replacement partition missing")?;
    if entry.slot != 1
        || entry.type_guid != guid(2)
        || entry.unique_guid != guid(1)
        || entry.lbas() != (FIRST..=LAST)
        || entry.attributes != 0
        || entries.next().is_some()
    {
        return Err("unexpected replacement partition");
    }
    Ok(entry)
}

fn allocation(current: Checkpoint, previous: Checkpoint, pins: &[Extent]) -> Snapshot<'_> {
    Snapshot {
        current_slot: 1,
        current: OccupiedGeneration {
            checkpoint: current,
            reachable: &CURRENT_RUN,
        },
        previous: OccupiedGeneration {
            checkpoint: previous,
            reachable: &PREVIOUS_RUN,
        },
        pinned: pins,
    }
}

fn verify_snapshot(
    volume: &mut impl BlockDevice,
    published: bool,
) -> Result<(Checkpoint, Checkpoint), &'static str> {
    let (current, other, actual_published) = inspect_snapshot(volume)?;
    if actual_published == published {
        Ok((current, other))
    } else {
        Err("replacement checkpoint publication state differs")
    }
}

fn inspect_snapshot(
    volume: &mut impl BlockDevice,
) -> Result<(Checkpoint, Checkpoint, bool), &'static str> {
    let mut sector = [0; BYTES];
    let recovered = recover(volume, &mut sector).map_err(|_| "replacement recovery failed")?;
    let other = recovered
        .other
        .map_err(|_| "replacement alternate checkpoint refused")?;
    let published =
        recovered.slot == 0 && NEW.matches(recovered.checkpoint) && CURRENT.matches(other);
    let previous =
        recovered.slot == 1 && CURRENT.matches(recovered.checkpoint) && OLDER.matches(other);
    if !published && !previous {
        return Err("replacement checkpoint identities differ");
    }
    // Generation seven is no longer published after slot zero is replaced.
    // Its complete prior physical tree must remain byte-identical.
    verify_predecessor_trees(volume)?;
    Ok((recovered.checkpoint, other, published))
}

pub(super) fn verify_predecessor_trees(volume: &mut impl BlockDevice) -> Result<(), &'static str> {
    verify_old_tree(volume, OLDER)?;
    verify_old_tree(volume, CURRENT)
}

fn verify_old_tree(volume: &mut impl BlockDevice, tree: Tree) -> Result<(), &'static str> {
    let start = tree.root;
    let geometry = volume.geometry();
    let root = root_sector(geometry, start, start + 1, start + 2)?;
    let mut leaf = [0; BYTES];
    directory::encode(
        ROOT,
        &[directory::Entry {
            inode: FILE,
            kind: Kind::File,
            name: NAME,
        }],
        &mut leaf,
    )
    .map_err(|_| "replacement leaf encoding failed")?;
    let index = index_sector(geometry, start + 2, start + 3)?;
    let mut inode = [0; BYTES];
    inode::encode(
        geometry,
        start + 3,
        tree.inode(),
        &[Extent {
            start: start + 4,
            end: start + 6,
        }],
        &mut inode,
    )
    .map_err(|_| "replacement inode encoding failed")?;
    for (offset, expected) in [root, leaf, index, inode].iter().enumerate() {
        require_sector(volume, start + offset as u64, expected)?;
    }
    verify_payload_at(volume, tree, start + 4)
}

fn verify_payload_at(
    volume: &mut impl BlockDevice,
    tree: Tree,
    start: u64,
) -> Result<(), &'static str> {
    for block in 0..2 {
        let data = core::array::from_fn(|offset| {
            let position = block * BYTES + offset;
            if position < tree.bytes {
                tree.data(position)
            } else {
                0
            }
        });
        require_sector(volume, start + block as u64, &data)?;
    }
    Ok(())
}

fn verify_unpublished(volume: &mut impl BlockDevice) -> Result<bool, &'static str> {
    let data = PLACEMENT.data.expect("fixed replacement data extent");
    let mut first = [0; BYTES];
    if volume
        .read_blocks(data.start..data.start + 1, &mut first)
        .ok()
        != Some(BYTES)
    {
        return Err("replacement staged data read failed");
    }
    if first.iter().all(|&byte| byte == 0) {
        require_unwritten(volume)?;
        return Ok(false);
    }
    verify_payload_at(volume, NEW, data.start)?;
    let geometry = volume.geometry();
    let mut inode_sector = [0; BYTES];
    inode::encode(
        geometry,
        PLACEMENT.inode_lba,
        NEW.inode(),
        &[data],
        &mut inode_sector,
    )
    .map_err(|_| "replacement staged inode encoding failed")?;
    let index = index_sector(geometry, PLACEMENT.index_lba, PLACEMENT.inode_lba)?;
    let root = root_sector(geometry, NEW.root, 9, PLACEMENT.index_lba)?;
    require_sector(volume, PLACEMENT.inode_lba, &inode_sector)?;
    require_sector(volume, PLACEMENT.index_lba, &index)?;
    require_sector(volume, PLACEMENT.root_lba, &root)?;
    Ok(true)
}

fn root_sector(
    geometry: Geometry,
    lba: u64,
    leaf: u64,
    index: u64,
) -> Result<[u8; BYTES], &'static str> {
    let mut root = [0; BYTES];
    volume::encode(
        geometry,
        lba,
        RootDirectory {
            inode: ROOT,
            uid: UID,
            gid: GID,
            mode: 0o750,
        },
        &[Extent {
            start: leaf,
            end: leaf + 1,
        }],
        &[Extent {
            start: index,
            end: index + 1,
        }],
        &mut root,
    )
    .map_err(|_| "replacement root encoding failed")?;
    Ok(root)
}

fn index_sector(geometry: Geometry, lba: u64, inode: u64) -> Result<[u8; BYTES], &'static str> {
    let mut index = [0; BYTES];
    inode_index::encode(
        geometry,
        lba,
        &[inode_index::Entry {
            inode: FILE,
            metadata_lba: inode,
        }],
        &mut index,
    )
    .map_err(|_| "replacement index encoding failed")?;
    Ok(index)
}

fn require_unwritten(volume: &mut impl BlockDevice) -> Result<(), &'static str> {
    let blank = [0; BYTES];
    for lba in 14..=18 {
        require_sector(volume, lba, &blank)?;
    }
    Ok(())
}

fn require_sector(
    volume: &mut impl BlockDevice,
    lba: u64,
    expected: &[u8; BYTES],
) -> Result<(), &'static str> {
    let mut actual = [0; BYTES];
    if volume.read_blocks(lba..lba + 1, &mut actual).ok() != Some(BYTES) || actual != *expected {
        serial::line(format_args!(
            "File replacement sector fingerprint mismatch lba={lba}"
        ));
        return Err("replacement fixture sector differs");
    }
    Ok(())
}

fn verify_file(volume: &mut impl BlockDevice, tree: Tree) -> Result<(), &'static str> {
    let mut root = [0; BYTES];
    let mut reader = volume_read::Reader::open(volume, guid(3), &mut root)
        .map_err(|_| "replacement volume open failed")?;
    let mut output = [0; NEW_BYTES];
    let count = reader
        .read_file(
            volume_read::Request {
                credentials: Credentials { uid: UID, gid: GID },
                name: NAME,
                offset: 0,
            },
            &mut output,
            volume_read::Scratch {
                extents: &mut [Extent { start: 0, end: 0 }],
                sector: &mut [0; BYTES],
                inode: &mut [0; BYTES],
            },
            volume_read::Limits {
                directory_blocks: NonZeroU32::MIN,
                index_blocks: NonZeroU32::MIN,
                data_transfer: NonZeroU32::MIN,
            },
        )
        .map_err(|_| "replacement file read failed")?;
    if count != tree.bytes
        || !output[..count]
            .iter()
            .enumerate()
            .all(|(i, &byte)| byte == tree.data(i))
    {
        return Err("replacement file bytes differ");
    }
    Ok(())
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Operation {
    Write(u64),
    Flush,
}

struct ReplacementVolume<'configuration, 'dma> {
    disk: WritableDisk<'configuration, 'dma>,
    geometry: Geometry,
    next: usize,
}

impl BlockDevice for ReplacementVolume<'_, '_> {
    type Error = DeviceError;

    fn geometry(&self) -> Geometry {
        self.geometry
    }

    fn read_blocks(&mut self, lbas: Range<u64>, output: &mut [u8]) -> Result<usize, Self::Error> {
        if lbas.start >= lbas.end || lbas.end > self.geometry.block_count() {
            return Err(ReadError::BufferLength);
        }
        self.disk
            .read_blocks(FIRST + lbas.start..FIRST + lbas.end, output)
    }
}

impl WritableBlockDevice for ReplacementVolume<'_, '_> {
    fn write_block(&mut self, lba: u64, sector: &[u8]) -> Result<usize, Self::Error> {
        if ORDER.get(self.next) != Some(&Operation::Write(lba)) {
            return Err(ReadError::Bus("unexpected replacement write"));
        }
        let count = self.disk.write_sector(FIRST + lba, sector)?;
        if count == BYTES {
            self.next += 1;
        }
        Ok(count)
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        if ORDER.get(self.next) != Some(&Operation::Flush) {
            return Err(ReadError::Bus("unexpected replacement barrier"));
        }
        self.disk.flush()?;
        self.next += 1;
        Ok(())
    }
}
