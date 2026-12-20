//! VM-only inventory and nested reads over an exclusive read-only VirtIO disk.

use alloc::vec::Vec;
use bnix_gpt::{
    Partition,
    block::{Copies, partition::PartitionDevice},
};
use bnix_rootfs::{
    Checkpoint,
    file::Credentials,
    inventory,
    mounted::{Error as MountOperationError, MountError, MountedVolume, ReadScratch},
    recover,
    space::Extent,
    volume_read,
    volume_read::{Limits, PathScratch},
};
use bnix_vfs::{Error, Seek};
use bnix_virtio_pci::read::Reader as VirtioReader;
use core::{
    cell::Cell,
    num::{NonZeroU32, NonZeroU64},
};

use super::{
    BYTES, FrameAllocator, ReadBus, Tables,
    blocks::{GptScratch, NativeBlocks},
    probe_with_context, serial,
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
    let (bus, result) = unsafe {
        probe_with_context(tables, frames, |reader, tables, frames| {
            read_fixture(reader, alias, tables, frames)
        })
    };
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
    tables: &Tables,
    frames: &mut FrameAllocator<'_>,
) -> Result<&'static str, &'static str> {
    let attempted_data = Cell::new([0_usize; 2]);
    let total_reads = Cell::new(0_usize);
    let observe = |lba| {
        total_reads.set(total_reads.get() + 1);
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

    let mut root = [0; BYTES];
    let mounted = MountedVolume::<_, 3, 1>::mount(
        &mut partition,
        VOLUME,
        &mut root,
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
        return Err("inventory mount issued a data-sector read");
    }
    let mut volume = match (alias, mounted) {
        (
            true,
            Err(MountError::Inventory(inventory::Error::Overlap(Extent {
                start: 1700,
                end: 1702,
            }))),
        ) => return Ok("outcome=refused error=overlap start=1700 end=1702 data_reads=0"),
        (false, Ok(volume)) => volume,
        (_, Err(error)) => {
            serial::line(format_args!("Inventory fixture mount: {error:?}"));
            return Err("unexpected inventory mount failure");
        }
        (true, Ok(_)) => return Err("overlapping inventory was mounted"),
    };
    let summary = volume.summary();
    if volume.checkpoint() != checkpoint
        || summary.directories != CHILDREN + 1
        || summary.files != FILES
        || summary.file_bytes != 2
        || summary.owned_blocks != OWNED_BLOCKS
    {
        return Err("unexpected mounted inventory identity or summary");
    }

    let first = NonZeroU64::new(1).unwrap();
    let peer = NonZeroU64::new(2).unwrap();
    let denied = NonZeroU64::new(3).unwrap();
    let mut index = scratch_vec(FILES + CHILDREN, None)?;
    let mut open = |owner: &mut MountedVolume<'_, '_, _, 3, 1>, process, path| {
        owner.open(
            process,
            path,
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
    volume
        .register(
            denied,
            Credentials {
                uid: 1000,
                gid: 1000,
            },
        )
        .map_err(|_| "inventory denied caller registration failed")?;
    let before_denial = total_reads.get();
    if open(&mut volume, denied, "dir-00/dir-00")
        != Err(MountOperationError::Lookup(volume_read::Error::Denied))
        || open(&mut volume, peer, "dir-00/dir-00") != Err(MountOperationError::UnknownProcess)
        || total_reads.get() != before_denial
        || volume.remove(denied).is_err()
    {
        return Err("inventory denied or unknown caller performed a read");
    }
    for process in [first, peer] {
        volume
            .register(process, Credentials { uid: 0, gid: 0 })
            .map_err(|_| "inventory caller registration failed")?;
        if open(&mut volume, process, "dir-00/dir-00") != Ok(0) {
            return Err("inventory nested path lookup failed");
        }
    }
    let before_full = total_reads.get();
    if open(&mut volume, first, "dir-00/dir-00") != Err(MountOperationError::DescriptorLimit)
        || total_reads.get() != before_full
        || attempted_data.get() != [0, 0]
    {
        return Err("opening a full or invalid inventory descriptor read data");
    }
    let read = |owner: &mut MountedVolume<'_, '_, _, 3, 1>, process, output: &mut [u8]| {
        owner.read(
            process,
            0,
            output,
            ReadScratch {
                inode: &mut [0; BYTES],
                sector: &mut [0; BYTES],
                limit: NonZeroU32::MIN,
            },
        )
    };
    let mut output = [0x23; 2];
    if read(&mut volume, first, &mut output) != Ok(1)
        || output != [0xa5, 0x23]
        || volume.seek(first, 0, Seek::Current(0)) != Ok(1)
        || volume.seek(peer, 0, Seek::Current(0)) != Ok(0)
        || read(&mut volume, first, &mut output) != Ok(0)
        || volume.close(first, 0).is_err()
        || read(&mut volume, first, &mut output)
            != Err(MountOperationError::Descriptor(Error::InvalidDescriptor))
        || volume.remove(first).is_err()
        || read(&mut volume, first, &mut output) != Err(MountOperationError::UnknownProcess)
    {
        return Err("inventory first caller did not preserve seek or close isolation");
    }
    output.fill(0x23);
    if volume.seek(peer, 0, Seek::End(-1)) != Ok(0)
        || read(&mut volume, peer, &mut output) != Ok(1)
        || output != [0xa5, 0x23]
        || volume.remove(peer).is_err()
        || read(&mut volume, peer, &mut output) != Err(MountOperationError::UnknownProcess)
        || attempted_data.get() != [2, 0]
    {
        return Err("unexpected inventory peer payload, cleanup or data-sector trace");
    }
    crate::process::persistent_vfs_test::run(tables, frames, &mut volume, &mut index, &total_reads);
    if attempted_data.get() != [4, 0] {
        return Err("persistent Ring 3 reads did not issue exactly two more physical data reads");
    }
    serial::line(format_args!("BNIX_PERSISTENT_VFS_DATA reads=2 exact=1"));
    Ok(
        "outcome=matched directories=41 files=1000 file_bytes=2 owned_blocks=1166 mounted=1 vfs_fds=2 nested_bytes=2 data_reads=2 denied=1 denied_reads=0 process_cleanup=1",
    )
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
