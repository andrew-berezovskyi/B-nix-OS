//! VM-only two-barrier root publication and fresh read-only recovery.

use bnix_gpt::{
    Geometry, Partition,
    block::{BlockDevice, Copies, partition::PartitionDevice},
};
use bnix_rootfs::{
    Checkpoint,
    commit::{WritableBlockDevice, publish},
    recover,
};
use bnix_virtio_pci::{
    block::BlockConfiguration,
    read::{Error as ReadError, Reader, Writer},
};
use core::{num::NonZeroU16, ops::Range};

use super::{
    Access, BYTES, FrameAllocator, RESET_ATTEMPTS, ReadBus, Tables,
    blocks::{GptScratch, NativeBlocks, fixture_geometry, read_batch},
    probe, probe_device, serial,
};

const BLOCK_COUNT: u64 = 4096;
const FIRST: u64 = 64;
const LAST: u64 = 255;
const OLDER_ROOT: u64 = 8;
const PREVIOUS_ROOT: u64 = 19;
const NEW_ROOT: u64 = 27;
const OLDER_GENERATION: u64 = 7;
const PREVIOUS_GENERATION: u64 = 12;
const NEW_GENERATION: u64 = 13;
const INACTIVE_SLOT: u8 = 0;
const OLDER: (u8, u8) = (29, 0x47);
const PREVIOUS: (u8, u8) = (61, 0x9d);
const NEW: (u8, u8) = (73, 0xc1);
const DISK_GUID: [u8; 16] = [
    0, 0, 0x29, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
];
const PARTITION_GUID: [u8; 16] = [
    1, 0, 0x29, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
];
const TYPE_GUID: [u8; 16] = [
    2, 0, 0x29, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
];
const VOLUME: [u8; 16] = [
    3, 0, 0x29, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
];

type DeviceError = ReadError<&'static str>;

/// Publish one root through two real barriers or reopen the same fixture read-only.
///
/// # Safety
/// Use only the dedicated single-BSP q35 VM and exclusive late-added device
/// backed by the new disposable regular file. The kernel heap must be ready.
pub(crate) unsafe fn probe_hotplug_virtio_root_commit(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    phase: &str,
) {
    let (bus, result) = match phase {
        // SAFETY: The caller isolates the new disposable writable image.
        "commit" => unsafe { probe_device(tables, frames, Access::BusMaster, commit_fixture) },
        // SAFETY: The caller reopens the same image as read-only.
        "reopen" => unsafe { probe(tables, frames, reopen_fixture) },
        _ => panic!("unknown VirtIO root commit fixture phase"),
    };
    if result.is_none() {
        serial::line(format_args!(
            "BNIX_VIRTIO_ROOT_COMMIT target=absent bus={bus:02x}"
        ));
        return;
    }
    let evidence = if phase == "commit" {
        "writes=2 flushes=2 order=root-flush-checkpoint-flush"
    } else {
        "root_match=1"
    };
    serial::line(format_args!(
        "BNIX_VIRTIO_ROOT_COMMIT bdf={bus:02x}:00.0 phase={phase} partition=1 first={FIRST} last={LAST} slot={INACTIVE_SLOT} generation={NEW_GENERATION} root_lba={NEW_ROOT} previous_generation={PREVIOUS_GENERATION} previous_root={PREVIOUS_ROOT} previous_roots_match=1 {evidence} status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1",
    ));
}

fn commit_fixture(adapter: &mut BlockConfiguration<ReadBus<'_>>) -> Result<(), &'static str> {
    let layout = adapter.bus_mut().queue.layout();
    let polls = NonZeroU16::new(u16::MAX).unwrap();
    let writer = Writer::start(adapter, layout, RESET_ATTEMPTS, polls).map_err(|error| {
        serial::line(format_args!("Root publication initialization: {error:?}"));
        "writable root fixture refused"
    })?;
    let config = writer.block_config();
    let block = config
        .read(0..1)
        .map_err(|_| "root fixture block size unavailable")?;
    let geometry = fixture_geometry(block.bytes(), config.block_count(), BLOCK_COUNT)?;
    let mut disk = WritableDisk { writer, geometry };
    let partition = fixture_partition(&mut disk)?;
    let geometry = Geometry::new(BYTES as u32, partition.last_lba - partition.first_lba + 1)
        .map_err(|_| "invalid writable root partition geometry")?;
    let mut volume = RootVolume {
        disk,
        geometry,
        first_lba: partition.first_lba,
        next: Next::Root,
    };
    let mut scratch = [0; BYTES];
    verify_snapshot(&mut volume, &mut scratch, false)?;

    let root = core::array::from_fn::<_, BYTES, _>(|index| pattern(NEW, index));
    let committed = publish(&mut volume, NEW_ROOT, &root, &mut scratch).map_err(|error| {
        serial::line(format_args!("Root publication: {error:?}"));
        "root publication failed"
    })?;
    if volume.next != Next::Complete
        || committed.slot != INACTIVE_SLOT
        || !known_checkpoint(committed.checkpoint, NEW_GENERATION, NEW_ROOT)
    {
        return Err("root publication did not complete the exact sequence");
    }
    verify_snapshot(&mut volume, &mut scratch, true)
}

fn reopen_fixture(reader: &mut Reader<'_, ReadBus<'_>>) -> Result<(), &'static str> {
    let mut disk = NativeBlocks::new(reader, BLOCK_COUNT)?;
    let partition = fixture_partition(&mut disk)?;
    let mut volume =
        PartitionDevice::new(&mut disk, partition).map_err(|_| "invalid root partition view")?;
    verify_snapshot(&mut volume, &mut [0; BYTES], true)
}

fn fixture_partition(
    device: &mut impl BlockDevice<Error = DeviceError>,
) -> Result<Partition, &'static str> {
    let mut scratch = GptScratch::new()?;
    let table = scratch.discover(device).map_err(|error| {
        serial::line(format_args!("Root publication GPT: {error:?}"));
        "root publication GPT invalid"
    })?;
    if !matches!(table.copies, Copies::Matched)
        || table.header.disk_guid() != DISK_GUID
        || table.header.usable_lbas() != (34..=4062)
    {
        return Err("unexpected root publication GPT identity");
    }
    let mut partitions = table.table.iter();
    let entry = partitions
        .next()
        .ok_or("root publication partition missing")?;
    if entry.slot != 1
        || entry.type_guid != TYPE_GUID
        || entry.unique_guid != PARTITION_GUID
        || entry.lbas() != (FIRST..=LAST)
        || entry.attributes != 0
        || partitions.next().is_some()
    {
        return Err("unexpected root publication partition");
    }
    Ok(entry)
}

fn verify_snapshot<D: BlockDevice>(
    volume: &mut D,
    sector: &mut [u8; BYTES],
    published: bool,
) -> Result<(), &'static str>
where
    D::Error: core::fmt::Debug,
{
    let recovered = recover(volume, sector).map_err(|error| {
        serial::line(format_args!("Root publication recovery: {error:?}"));
        "root publication did not recover a checkpoint"
    })?;
    let other = recovered
        .other
        .map_err(|_| "root publication alternate checkpoint invalid")?;
    let valid = if published {
        recovered.slot == INACTIVE_SLOT
            && known_checkpoint(recovered.checkpoint, NEW_GENERATION, NEW_ROOT)
            && known_checkpoint(other, PREVIOUS_GENERATION, PREVIOUS_ROOT)
    } else {
        recovered.slot == 1
            && known_checkpoint(recovered.checkpoint, PREVIOUS_GENERATION, PREVIOUS_ROOT)
            && known_checkpoint(other, OLDER_GENERATION, OLDER_ROOT)
    };
    if !valid {
        return Err("unexpected root publication checkpoint identity");
    }

    let replacement = if published { NEW } else { (0, 0) };
    for (lba, recipe) in [
        (OLDER_ROOT, OLDER),
        (PREVIOUS_ROOT, PREVIOUS),
        (NEW_ROOT, replacement),
    ] {
        let read = volume
            .read_blocks(lba..lba + 1, sector)
            .map_err(|_| "root publication sector read failed")?;
        if read != BYTES
            || !sector
                .iter()
                .copied()
                .enumerate()
                .all(|(index, byte)| byte == pattern(recipe, index))
        {
            return Err("root publication sector fingerprint differs");
        }
    }
    Ok(())
}

fn known_checkpoint(checkpoint: Checkpoint, generation: u64, root: u64) -> bool {
    checkpoint.volume == VOLUME
        && checkpoint.generation.get() == generation
        && checkpoint.root_lba == root
}

fn pattern((multiplier, addition): (u8, u8), index: usize) -> u8 {
    (index as u8)
        .wrapping_mul(multiplier)
        .wrapping_add(addition)
}

struct WritableDisk<'configuration, 'dma> {
    writer: Writer<'configuration, ReadBus<'dma>>,
    geometry: Geometry,
}

impl BlockDevice for WritableDisk<'_, '_> {
    type Error = DeviceError;

    fn geometry(&self) -> Geometry {
        self.geometry
    }

    fn read_blocks(&mut self, lbas: Range<u64>, data: &mut [u8]) -> Result<usize, Self::Error> {
        read_batch(self.geometry, lbas, data, |lba, sector| {
            self.writer.read(lba..lba + 1, sector)
        })
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Next {
    Root,
    RootFlush,
    Checkpoint,
    CheckpointFlush,
    Complete,
}

struct RootVolume<'configuration, 'dma> {
    disk: WritableDisk<'configuration, 'dma>,
    geometry: Geometry,
    first_lba: u64,
    next: Next,
}

impl BlockDevice for RootVolume<'_, '_> {
    type Error = DeviceError;

    fn geometry(&self) -> Geometry {
        self.geometry
    }

    fn read_blocks(&mut self, lbas: Range<u64>, data: &mut [u8]) -> Result<usize, Self::Error> {
        if lbas.start >= lbas.end || lbas.end > self.geometry.block_count() {
            return Err(ReadError::BufferLength);
        }
        // The verified GPT entry bounds the translated range to this disk.
        self.disk
            .read_blocks(self.first_lba + lbas.start..self.first_lba + lbas.end, data)
    }
}

impl WritableBlockDevice for RootVolume<'_, '_> {
    fn write_block(&mut self, lba: u64, sector: &[u8]) -> Result<usize, Self::Error> {
        let next = match (self.next, lba) {
            (Next::Root, NEW_ROOT) => Next::RootFlush,
            (Next::Checkpoint, 0) => Next::CheckpointFlush,
            _ => return Err(ReadError::Bus("unexpected root publication write")),
        };
        if lba >= self.geometry.block_count() || sector.len() != BYTES {
            return Err(ReadError::BufferLength);
        }
        let absolute = self.first_lba + lba;
        let count = self
            .disk
            .writer
            .write_volatile(absolute..absolute + 1, sector)?;
        if count == BYTES {
            self.next = next;
        }
        Ok(count)
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        let next = match self.next {
            Next::RootFlush => Next::Checkpoint,
            Next::CheckpointFlush => Next::Complete,
            _ => return Err(ReadError::Bus("unexpected root publication barrier")),
        };
        self.disk.writer.flush()?;
        self.next = next;
        Ok(())
    }
}
