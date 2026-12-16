//! VM-only named-file reads through the recovered read-only root volume.

use bnix_gpt::block::{Copies, partition::PartitionDevice};
use bnix_rootfs::{
    file::Credentials,
    space::Extent,
    volume_read::{Error, Limits, Reader, Request, Scratch},
};
use bnix_virtio_pci::read::Reader as VirtioReader;
use core::{cell::Cell, num::NonZeroU32};

use super::{
    BYTES, FrameAllocator, ReadBus, Tables,
    blocks::{GptScratch, NativeBlocks},
    probe, serial,
};

const BLOCK_COUNT: u64 = 4096;
const FIRST: u64 = 64;
const LAST: u64 = 255;
const ALLOWED: Credentials = Credentials {
    uid: 1003,
    gid: 2002,
};
const DENIED: Credentials = Credentials {
    uid: 2002,
    gid: 1001,
};
const UNCHANGED: [u8; 12] = [0x23; 12];
const CONTENT: [u8; 12] = [
    0x33, 0x33, 0xb7, 0xb7, 0xb7, 0xb7, 0xb7, 0xb7, 0xb7, 0xb7, 0xb7, 0xb7,
];
const LOOKUP: [u64; 5] = [68, 69, 70, 71, 72];

const fn guid(kind: u8) -> [u8; 16] {
    [
        kind, 0, 0x35, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
    ]
}

#[derive(Clone, Copy)]
enum Profile {
    Matched,
    Alias,
}

/// Verify name lookup, permission rejection and fragmented data on GPT.
///
/// # Safety
/// The caller owns the dedicated single-BSP q35 probe with initialized heap
/// and an exclusive late-added modern VirtIO endpoint backed by a stable
/// read-only fixture. The host may not reconfigure it during this call.
pub(crate) unsafe fn probe_hotplug_virtio_volume(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    profile: &str,
) {
    let profile = match profile {
        "matched" => Profile::Matched,
        "alias" => Profile::Alias,
        _ => panic!("unknown VirtIO volume fixture profile"),
    };
    // SAFETY: The caller supplies the exclusive late-added read-only device.
    let (bus, result) = unsafe { probe(tables, frames, |reader| read_fixture(reader, profile)) };
    let Some((generation, outcome)) = result else {
        serial::line(format_args!(
            "BNIX_VIRTIO_VOLUME target=absent bus={bus:02x}"
        ));
        return;
    };
    serial::line(format_args!(
        "BNIX_VIRTIO_VOLUME bdf={bus:02x}:00.0 gpt=matched partition=1 first={FIRST} last={LAST} generation={generation} denied=1 denied_reads=0 missing=1 {outcome} status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1",
    ));
}

fn read_fixture(
    reader: &mut VirtioReader<'_, ReadBus<'_>>,
    profile: Profile,
) -> Result<(u64, &'static str), &'static str> {
    let attempts = Cell::new(([0; 7], 0_usize));
    let observe = |lba| {
        let (mut sectors, count) = attempts.get();
        if let Some(slot) = sectors.get_mut(count) {
            *slot = lba;
        }
        attempts.set((sectors, count.saturating_add(1)));
    };
    let mut disk = NativeBlocks::new(reader, BLOCK_COUNT)?;
    let mut gpt = GptScratch::new()?;
    let table = gpt.discover(&mut disk).map_err(|error| {
        serial::line(format_args!("Volume fixture GPT discovery: {error:?}"));
        "volume fixture GPT invalid"
    })?;
    if !matches!(table.copies, Copies::Matched)
        || table.header.disk_guid() != guid(0)
        || table.header.usable_lbas() != (34..=4062)
    {
        return Err("unexpected volume fixture GPT identity");
    }
    let mut partitions = table.table.iter();
    let entry = partitions
        .next()
        .ok_or("volume fixture partition missing")?;
    if entry.slot != 1
        || entry.type_guid != guid(2)
        || entry.unique_guid != guid(1)
        || entry.lbas() != (FIRST..=LAST)
        || entry.attributes != 0
        || partitions.next().is_some()
    {
        return Err("unexpected volume fixture partition");
    }

    disk.trace_attempts(&observe);
    let mut partition =
        PartitionDevice::new(&mut disk, entry).map_err(|_| "invalid volume partition view")?;
    let mut root = [0; BYTES];
    let mut volume = Reader::open(&mut partition, guid(3), &mut root).map_err(|error| {
        serial::line(format_args!("Volume fixture open: {error:?}"));
        "volume fixture open failed"
    })?;
    let selected = volume.checkpoint();
    if selected.generation.get() != 12
        || selected.root_lba != 3
        || !attempted(&attempts, &[64, 66, 65, 67, 67], &[])
    {
        return Err("unexpected volume checkpoint or recovery command trace");
    }

    let mut output = UNCHANGED;
    if read_named(&mut volume, DENIED, "report", &mut output) != Err(Error::Denied)
        || output != UNCHANGED
        || attempts.take().1 != 0
    {
        return Err("denied volume search performed I/O or altered output");
    }
    if read_named(&mut volume, ALLOWED, "missing", &mut output) != Err(Error::Missing)
        || output != UNCHANGED
        || !attempted(&attempts, &LOOKUP[..2], &[])
    {
        return Err("missing file search issued unexpected I/O or altered output");
    }

    let result = read_named(&mut volume, ALLOWED, "report", &mut output);
    let outcome = match profile {
        Profile::Matched
            if result == Ok(CONTENT.len())
                && output == CONTENT
                && attempted(&attempts, &LOOKUP, &[75, 73]) =>
        {
            "outcome=matched bytes=12 fragment_reads=2"
        }
        Profile::Alias
            if result == Err(Error::BadReference)
                && output == UNCHANGED
                && attempted(&attempts, &LOOKUP, &[]) =>
        {
            "outcome=refused error=bad-reference fragment_reads=0 output_unchanged=1"
        }
        _ => {
            serial::line(format_args!(
                "Volume fixture read: {result:?} attempts={:?}",
                attempts.get()
            ));
            return Err("unexpected volume file result or command trace");
        }
    };
    Ok((selected.generation.get(), outcome))
}

fn attempted(trace: &Cell<([u64; 7], usize)>, metadata: &[u64], fragments: &[u64]) -> bool {
    let (sectors, count) = trace.get();
    let expected_count = metadata.len() + fragments.len();
    let matches = count == expected_count
        && sectors
            .get(..count)
            .is_some_and(|seen| seen.iter().eq(metadata.iter().chain(fragments)));
    if matches {
        trace.take();
    }
    matches
}

fn read_named<D: bnix_gpt::block::BlockDevice>(
    volume: &mut Reader<'_, '_, D>,
    credentials: Credentials,
    name: &str,
    output: &mut [u8; 12],
) -> Result<usize, Error<D::Error>> {
    volume.read_file(
        Request {
            credentials,
            name,
            offset: 510,
        },
        output,
        Scratch {
            extents: &mut [Extent { start: 0, end: 0 }; 1],
            sector: &mut [0; BYTES],
            inode: &mut [0; BYTES],
        },
        Limits {
            directory_blocks: NonZeroU32::new(2).unwrap(),
            index_blocks: NonZeroU32::new(2).unwrap(),
            data_transfer: NonZeroU32::MIN,
        },
    )
}
