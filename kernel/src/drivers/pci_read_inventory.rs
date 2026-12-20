//! VM-only inventory and nested reads over an exclusive read-only VirtIO disk.

use alloc::vec::Vec;
use bnix_gpt::{
    Partition,
    block::{BlockDevice, Copies, partition::PartitionDevice},
};
use bnix_rootfs::{
    Checkpoint,
    file::Credentials,
    inventory, recover,
    space::Extent,
    volume_read,
    volume_read::{Limits, OpenFile, PathScratch, Reader},
};
use bnix_vfs::{Descriptors, Error, ReadBackend, Seek};
use bnix_virtio_pci::read::Reader as VirtioReader;
use core::{cell::Cell, num::NonZeroU32};

use super::{
    BYTES, FrameAllocator, ReadBus, Tables,
    blocks::{GptScratch, NativeBlocks},
    probe, serial,
};

const BLOCK_COUNT: u64 = 4096;
const FIRST: u64 = 64;
const LAST: u64 = 2111;
const VOLUME: [u8; 16] = [7; 16];
const FILES: usize = 1000;
const CHILDREN: usize = 40;
const OWNED_BLOCKS: u64 = 1166;
const LEAF_BUDGET: u32 = 120;
const INDEX_BLOCKS: u32 = 38;
const DATA: u64 = FIRST + 1200;

const fn guid(kind: u8) -> [u8; 16] {
    [
        kind, 0, 0x36, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
    ]
}

/// Verify a complete bounded inventory and nested file or reject cross-branch aliasing.
///
/// # Safety
/// The caller owns a dedicated single-BSP q35 guest, initialized heap and
/// late-added modern VirtIO endpoint. The host supplies the stable, exclusive,
/// read-only fixture and does not reconfigure or remove the device.
pub(crate) unsafe fn probe_hotplug_virtio_inventory(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    profile: &str,
) {
    let alias = match profile {
        "matched" => false,
        "alias" => true,
        _ => panic!("unknown VirtIO inventory fixture profile"),
    };
    // SAFETY: The caller establishes exclusive ownership and read-only media.
    let (bus, result) = unsafe { probe(tables, frames, |reader| read_fixture(reader, alias)) };
    let Some(outcome) = result else {
        serial::line(format_args!(
            "BNIX_VIRTIO_INVENTORY target=absent bus={bus:02x}"
        ));
        return;
    };
    serial::line(format_args!(
        "BNIX_VIRTIO_INVENTORY bdf={bus:02x}:00.0 gpt=matched partition=1 first={FIRST} last={LAST} generation=2 {outcome} status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1",
    ));
}

fn read_fixture(
    reader: &mut VirtioReader<'_, ReadBus<'_>>,
    alias: bool,
) -> Result<&'static str, &'static str> {
    let attempted_data = Cell::new([0_usize; 2]);
    let observe = |lba| {
        if (DATA..DATA + 2).contains(&lba) {
            let mut counts = attempted_data.get();
            counts[(lba - DATA) as usize] += 1;
            attempted_data.set(counts);
        }
    };
    let mut disk = NativeBlocks::new(reader, BLOCK_COUNT)?;
    let entry = matched_partition(&mut disk)?;
    disk.trace_attempts(&observe);
    let mut partition =
        PartitionDevice::new(&mut disk, entry).map_err(|_| "invalid inventory partition view")?;
    let recovered = recover(&mut partition, &mut [0; BYTES]).map_err(|error| {
        serial::line(format_args!("Inventory fixture recovery: {error:?}"));
        "inventory fixture checkpoint recovery failed"
    })?;
    let checkpoint = recovered.checkpoint;
    let peer = recovered
        .other
        .map_err(|_| "inventory alternate checkpoint invalid")?;
    if recovered.slot != 1 || !known_checkpoint(checkpoint, 2, 3) || !known_checkpoint(peer, 1, 2) {
        return Err("unexpected inventory checkpoint identity");
    }

    let scan = inventory::scan(
        &mut partition,
        checkpoint,
        Some(peer),
        inventory::Scratch {
            nodes: &mut scratch_vec(FILES + CHILDREN, inventory::Node::default())?,
            jobs: &mut scratch_vec(CHILDREN, inventory::DirectoryJob::default())?,
            claims: &mut scratch_vec(1100, Extent { start: 0, end: 0 })?,
            root: &mut [0; BYTES],
            leaf: &mut [0; BYTES],
            inode: &mut [0; BYTES],
        },
        LEAF_BUDGET,
    );
    if attempted_data.get() != [0, 0] {
        return Err("inventory scan issued a data-sector read");
    }
    match (alias, scan) {
        (
            true,
            Err(inventory::Error::Overlap(Extent {
                start: 1700,
                end: 1702,
            })),
        ) => {
            return Ok("outcome=refused error=overlap start=1700 end=1702 data_reads=0");
        }
        (false, Ok(summary))
            if summary.directories == CHILDREN + 1
                && summary.files == FILES
                && summary.file_bytes == 2
                && summary.owned_blocks == OWNED_BLOCKS => {}
        (_, outcome) => {
            serial::line(format_args!("Inventory fixture scan: {outcome:?}"));
            return Err("unexpected inventory scan result");
        }
    }

    // The scan's temporary heap vectors ended at its call above. The nested
    // request now owns just its separately bounded index scratch.
    let mut root = [0; BYTES];
    let mut volume = Reader::open(&mut partition, VOLUME, &mut root).map_err(|error| {
        serial::line(format_args!("Inventory nested open: {error:?}"));
        "inventory nested reader refused"
    })?;
    if volume.checkpoint() != checkpoint {
        return Err("inventory selected checkpoint changed");
    }
    let mut index = scratch_vec(FILES + CHILDREN, None)?;
    let mut open = || {
        volume.open_path(
            "dir-00/dir-00",
            Credentials { uid: 0, gid: 0 },
            PathScratch {
                extents: &mut [Extent { start: 0, end: 0 }; 2],
                index: &mut index,
                sector: &mut [0; BYTES],
                inode: &mut [0; BYTES],
            },
            Limits {
                directory_blocks: NonZeroU32::new(4).unwrap(),
                index_blocks: NonZeroU32::new(INDEX_BLOCKS).unwrap(),
                data_transfer: NonZeroU32::MIN,
            },
        )
    };
    let mut first = Descriptors::<OpenFile, 1>::new();
    let mut peer = Descriptors::<OpenFile, 1>::new();
    for descriptors in [&mut first, &mut peer] {
        let file = open().map_err(|error| {
            serial::line(format_args!("Inventory nested path: {error:?}"));
            "inventory nested path lookup failed"
        })?;
        descriptors
            .insert(file)
            .map_err(|_| "inventory descriptor table full")?;
    }
    if attempted_data.get() != [0, 0] {
        return Err("opening an inventory descriptor read file data");
    }
    let mut backend = VolumeBackend {
        volume: &mut volume,
        inode: [0; BYTES],
        sector: [0; BYTES],
    };
    let mut output = [0x23; 2];
    if first.read_with(0, &mut output, &mut backend) != Ok(1)
        || output != [0xa5, 0x23]
        || first.seek_with(0, Seek::Current(0), &mut backend) != Ok(1)
        || peer.seek_with(0, Seek::Current(0), &mut backend) != Ok(0)
        || first.read_with(0, &mut output, &mut backend) != Ok(0)
        || first.close(0).is_none()
        || first.read_with(0, &mut output, &mut backend) != Err(Error::InvalidDescriptor)
    {
        return Err("inventory first descriptor did not preserve seek or close isolation");
    }
    output.fill(0x23);
    if peer.seek_with(0, Seek::End(-1), &mut backend) != Ok(0)
        || peer.read_with(0, &mut output, &mut backend) != Ok(1)
        || output != [0xa5, 0x23]
        || peer.close(0).is_none()
        || attempted_data.get() != [2, 0]
    {
        return Err("unexpected inventory peer payload or data-sector trace");
    }
    Ok(
        "outcome=matched directories=41 files=1000 file_bytes=2 owned_blocks=1166 vfs_fds=2 nested_bytes=2 data_reads=2",
    )
}

struct VolumeBackend<'a, 'device, 'root, D> {
    volume: &'a mut Reader<'device, 'root, D>,
    inode: [u8; BYTES],
    sector: [u8; BYTES],
}

impl<D: BlockDevice> ReadBackend<OpenFile> for VolumeBackend<'_, '_, '_, D> {
    type Error = volume_read::Error<D::Error>;

    fn length(&mut self, file: &mut OpenFile) -> Result<u64, Self::Error> {
        self.volume.open_length(file)
    }

    fn read_at(
        &mut self,
        file: &mut OpenFile,
        offset: u64,
        output: &mut [u8],
    ) -> Result<usize, Self::Error> {
        self.volume.read_open(
            file,
            offset,
            output,
            &mut self.inode,
            &mut self.sector,
            NonZeroU32::MIN,
        )
    }
}

fn matched_partition(disk: &mut NativeBlocks<'_, '_, '_>) -> Result<Partition, &'static str> {
    let mut gpt = GptScratch::new()?;
    let table = gpt.discover(disk).map_err(|error| {
        serial::line(format_args!("Inventory fixture GPT: {error:?}"));
        "inventory fixture GPT invalid"
    })?;
    if !matches!(table.copies, Copies::Matched)
        || table.header.disk_guid() != guid(0)
        || table.header.usable_lbas() != (34..=4062)
    {
        return Err("unexpected inventory fixture GPT identity");
    }
    let mut partitions = table.table.iter();
    let entry = partitions
        .next()
        .ok_or("inventory fixture partition missing")?;
    if entry.slot != 1
        || entry.type_guid != guid(2)
        || entry.unique_guid != guid(1)
        || entry.lbas() != (FIRST..=LAST)
        || entry.attributes != 0
        || partitions.next().is_some()
    {
        return Err("unexpected inventory fixture partition");
    }
    Ok(entry)
}

fn known_checkpoint(checkpoint: Checkpoint, generation: u64, root_lba: u64) -> bool {
    checkpoint.volume == VOLUME
        && checkpoint.generation.get() == generation
        && checkpoint.root_lba == root_lba
}

fn scratch_vec<T: Clone>(length: usize, value: T) -> Result<Vec<T>, &'static str> {
    let mut scratch = Vec::new();
    scratch
        .try_reserve_exact(length)
        .map_err(|_| "inventory scratch allocation failed")?;
    scratch.resize(length, value);
    Ok(scratch)
}
