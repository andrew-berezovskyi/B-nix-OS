//! Full 32 MiB streaming COW and fresh read-only recovery fixture.

use alloc::vec::Vec;
use bnix_gpt::{
    Geometry, Partition,
    block::{BlockDevice, Copies, partition::PartitionDevice},
};
use bnix_rootfs::{
    commit::WritableBlockDevice,
    directory::{self, Kind},
    file::{self, Credentials},
    file_write::{self, Outcome, StreamError, StreamRequest},
    inode::{self, Inode, Metadata},
    inode_index::{self, Entry},
    inventory::{DirectoryJob, Node},
    recover,
    space::Extent,
    volume::{self, RootDirectory},
    volume_read::{Limits, PathScratch, Reader as Volume},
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

const BLOCKS: u64 = 143_360;
const FIRST: u64 = 2048;
const LAST: u64 = 142_047;
const LENGTH: u64 = 32 * 1024 * 1024;
const DATA_BLOCKS: u64 = LENGTH / BYTES as u64;
const NEW: Extent = Extent {
    start: 66_769,
    end: 132_305,
};
const INODE: u64 = 132_305;
const INDEX: u64 = 132_306;
const ROOT: u64 = 132_307;
const OWNER: Credentials = Credentials {
    uid: 1001,
    gid: 2002,
};
const OLD: [Extent; 2] = [
    Extent {
        start: 34_000,
        end: 66_768,
    },
    Extent {
        start: 64,
        end: 32_832,
    },
];
const GUARDS: [(u64, u8); 4] = [(63, 0x47), (32_832, 0x48), (33_999, 0x49), (66_768, 0x4a)];
const PINS: [Extent; 4] = [
    Extent { start: 63, end: 64 },
    Extent {
        start: 32_832,
        end: 32_833,
    },
    Extent {
        start: 33_999,
        end: 34_000,
    },
    Extent {
        start: 66_768,
        end: 66_769,
    },
];
const EMPTY: Extent = Extent { start: 0, end: 0 };
const READ_BLOCKS: NonZeroU32 = NonZeroU32::new(32).unwrap();
const CHUNK: usize = BYTES * READ_BLOCKS.get() as usize;
type DeviceError = ReadError<&'static str>;

const fn id(value: u64) -> NonZeroU64 {
    NonZeroU64::new(value).unwrap()
}
const fn guid(kind: u8) -> [u8; 16] {
    [
        kind, 0, 0x39, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
    ]
}
fn old_byte(i: u64) -> u8 {
    (i * 31 + i / 257 * 17 + i / 1_048_576 * 113) as u8
}
fn new_byte(i: u64) -> u8 {
    (i * 23 + i / 257 * 11 + i / 1_048_576 * 7 + 145) as u8
}
const fn extent(lba: u64) -> Extent {
    Extent {
        start: lba,
        end: lba + 1,
    }
}

const CRC_TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < table.len() {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};
fn check_chunk(buffer: &[u8], offset: u64, new: bool, crc: &mut u32) -> Result<(), &'static str> {
    for (index, &value) in buffer.iter().enumerate() {
        let logical = offset + index as u64;
        if value
            != if new {
                new_byte(logical)
            } else {
                old_byte(logical)
            }
        {
            return Err("streaming payload differs");
        }
        *crc = (*crc >> 8) ^ CRC_TABLE[((*crc as u8) ^ value) as usize];
    }
    Ok(())
}

/// # Safety
/// Only the dedicated single-BSP QEMU fixture owns its fresh late endpoint,
/// BARs, DMA page and regular backing file. The reopen is read-only.
pub(crate) unsafe fn probe_hotplug_virtio_streaming(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    phase: &str,
) {
    let reopen = match phase {
        "commit" => false,
        "reopen" => true,
        _ => panic!("unknown streaming phase"),
    };
    let (bus, result) = if reopen {
        // SAFETY: the dedicated runner attaches this exact committed image read-only.
        unsafe { probe(tables, frames, reopen_fixture) }
    } else {
        // SAFETY: the runner owns the disposable write fixture until device reset.
        unsafe { probe_device(tables, frames, Access::BusMaster, commit_fixture) }
    };
    if result.is_none() {
        serial::line(format_args!(
            "BNIX_VIRTIO_STREAMING target=absent phase={phase} bus={bus:02x}"
        ));
        return;
    }
    let (controls, writes, flushes, source_calls) = if reopen {
        ("", 0, 0, 0)
    } else {
        (" denied=1 full=1 noop=1", DATA_BLOCKS + 4, 2, DATA_BLOCKS)
    };
    serial::line(format_args!(
        "BNIX_VIRTIO_STREAMING bdf={bus:02x}:00.0 phase={phase} slot=0 generation=13 root_lba={ROOT} previous_generation=12 previous_root=3 file_bytes={LENGTH} old_crc=6a64d240 new_crc=7843d678 old_extents=2 new_extents=1 guards=4 old_trees_match=1 file_match=1{controls} writes={writes} flushes={flushes} source_calls={source_calls} status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1"
    ));
}

fn partition(disk: &mut impl BlockDevice<Error = DeviceError>) -> Result<Partition, &'static str> {
    let mut scratch = GptScratch::new()?;
    let table = scratch
        .discover(disk)
        .map_err(|_| "streaming GPT invalid")?;
    if !matches!(table.copies, Copies::Matched)
        || table.header.disk_guid() != guid(0)
        || table.header.usable_lbas() != (34..=BLOCKS - 34)
    {
        return Err("streaming GPT identity differs");
    }
    let mut entries = table.table.iter();
    let entry = entries.next().ok_or("streaming partition absent")?;
    if entry.slot != 1
        || entry.unique_guid != guid(1)
        || entry.type_guid != guid(2)
        || entry.lbas() != (FIRST..=LAST)
        || entry.attributes != 0
        || entries.next().is_some()
    {
        return Err("streaming partition differs");
    }
    Ok(entry)
}
fn exact_sector<D: BlockDevice>(
    device: &mut D,
    lba: u64,
    expected: &[u8; BYTES],
) -> Result<(), &'static str> {
    let mut received = [0; BYTES];
    if device.read_blocks(lba..lba + 1, &mut received).ok() != Some(BYTES) || received != *expected
    {
        return Err("streaming predecessor metadata or guard changed");
    }
    Ok(())
}
fn verify_tree<D: BlockDevice>(
    device: &mut D,
    root_lba: u64,
    index_lba: u64,
    inode_lba: u64,
    extents: &[Extent],
) -> Result<(), &'static str> {
    let geometry = device.geometry();
    let mut sector = [0; BYTES];
    volume::encode(
        geometry,
        root_lba,
        RootDirectory {
            inode: id(1),
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o750,
        },
        &[extent(4)],
        &[extent(index_lba)],
        &mut sector,
    )
    .map_err(|_| "streaming root encoding")?;
    exact_sector(device, root_lba, &sector)?;
    directory::encode(
        id(1),
        &[directory::Entry {
            inode: id(9),
            kind: Kind::File,
            name: "report",
        }],
        &mut sector,
    )
    .map_err(|_| "streaming directory encoding")?;
    exact_sector(device, 4, &sector)?;
    inode_index::encode(
        geometry,
        index_lba,
        &[Entry {
            inode: id(9),
            metadata_lba: inode_lba,
        }],
        &mut sector,
    )
    .map_err(|_| "streaming index encoding")?;
    exact_sector(device, index_lba, &sector)?;
    inode::encode(
        geometry,
        inode_lba,
        Metadata {
            inode: id(9),
            len_bytes: LENGTH,
            uid: OWNER.uid,
            gid: OWNER.gid,
            mode: 0o640,
        },
        extents,
        &mut sector,
    )
    .map_err(|_| "streaming inode encoding")?;
    exact_sector(device, inode_lba, &sector)
}
fn verify<D: BlockDevice>(device: &mut D, published: bool) -> Result<(), &'static str>
where
    D::Error: core::fmt::Debug,
{
    let state = recover(device, &mut [0; BYTES]).map_err(|_| "streaming recovery failed")?;
    let (slot, generation, root, previous_generation, previous_root) = if published {
        (0, 13, ROOT, 12, 3)
    } else {
        (1, 12, 3, 7, 2)
    };
    if state.slot != slot
        || state.checkpoint.volume != guid(3)
        || state.checkpoint.generation.get() != generation
        || state.checkpoint.root_lba != root
        || !state.other.is_ok_and(|other| {
            other.volume == guid(3)
                && other.generation.get() == previous_generation
                && other.root_lba == previous_root
        })
    {
        return Err("streaming checkpoint identities differ");
    }
    verify_tree(device, 2, 5, 6, &OLD)?;
    verify_tree(device, 3, 5, 6, &OLD)?;
    for (lba, value) in GUARDS {
        exact_sector(device, lba, &[value; BYTES])?;
    }
    if published {
        verify_tree(device, ROOT, INDEX, INODE, &[NEW])?;
    }
    let mut old_inode_sector = [0; BYTES];
    if device.read_blocks(6..7, &mut old_inode_sector).ok() != Some(BYTES) {
        return Err("streaming old inode read");
    }
    let old_inode =
        Inode::parse(device.geometry(), 6, &old_inode_sector).map_err(|_| "streaming old inode")?;
    let mut chunk = Vec::new();
    chunk
        .try_reserve_exact(CHUNK)
        .map_err(|_| "streaming verification scratch")?;
    chunk.resize(CHUNK, 0);
    let mut transfer = [0; BYTES];
    let mut crc = u32::MAX;
    for offset in (0..LENGTH).step_by(CHUNK) {
        let result = file::read_at(
            device,
            &old_inode,
            OWNER,
            offset,
            &mut chunk,
            &mut transfer,
            READ_BLOCKS,
        );
        if !matches!(result, Ok(CHUNK)) {
            serial::line(format_args!(
                "BNIX_STREAMING_READ_FAILURE snapshot=old published={published} offset={offset} result={result:?}"
            ));
            return Err("streaming old payload read");
        }
        check_chunk(&chunk, offset, false, &mut crc)?;
    }
    if !crc != 0x6a64_d240 {
        return Err("streaming old CRC differs");
    }
    if !published {
        return Ok(());
    }
    // Read the selected file through a real authorized volume handle.
    let mut root_sector = [0; BYTES];
    let mut volume = Volume::open(device, guid(3), &mut root_sector)
        .map_err(|_| "streaming published volume")?;
    let handle = volume
        .open_path(
            "report",
            OWNER,
            PathScratch {
                extents: &mut [EMPTY; 1],
                index: &mut [None; 1],
                sector: &mut [0; BYTES],
                inode: &mut [0; BYTES],
            },
            Limits {
                directory_blocks: NonZeroU32::MIN,
                index_blocks: NonZeroU32::MIN,
                data_transfer: READ_BLOCKS,
            },
        )
        .map_err(|_| "streaming published handle")?;
    let mut inode_sector = [0; BYTES];
    crc = u32::MAX;
    for offset in (0..LENGTH).step_by(CHUNK) {
        let result = volume.read_open(
            &handle,
            offset,
            &mut chunk,
            &mut inode_sector,
            &mut transfer,
            READ_BLOCKS,
        );
        if !matches!(result, Ok(CHUNK)) {
            serial::line(format_args!(
                "BNIX_STREAMING_READ_FAILURE snapshot=published offset={offset} result={result:?}"
            ));
            return Err("streaming published payload read");
        }
        check_chunk(&chunk, offset, true, &mut crc)?;
    }
    let mut eof = [0x23; 1];
    if !crc != 0x7843_d678
        || volume
            .read_open(
                &handle,
                LENGTH,
                &mut eof,
                &mut inode_sector,
                &mut transfer,
                READ_BLOCKS,
            )
            .ok()
            != Some(0)
        || eof != [0x23]
    {
        return Err("streaming selected file CRC or EOF differs");
    }
    Ok(())
}

struct Generated {
    next: u64,
    calls: u64,
}
impl file_write::Source for Generated {
    type Error = &'static str;
    fn read_at(&mut self, offset: u64, output: &mut [u8]) -> Result<usize, Self::Error> {
        if offset != self.next
            || output.len() != BYTES
            || output.iter().any(|&value| value != 0)
            || offset + output.len() as u64 > LENGTH
        {
            return Err("unexpected generated source request");
        }
        for (i, byte) in output.iter_mut().enumerate() {
            *byte = new_byte(offset + i as u64);
        }
        self.next += output.len() as u64;
        self.calls += 1;
        Ok(output.len())
    }
}
fn apply<D: WritableBlockDevice>(
    device: &mut D,
    request: StreamRequest<'_>,
    source: &mut Generated,
    pinned: &[Extent],
) -> Result<Outcome, StreamError<D::Error, &'static str>> {
    file_write::write_at_streaming(
        device,
        request,
        source,
        pinned,
        file_write::StreamScratch {
            nodes: &mut [Node::default(); 2],
            jobs: &mut [DirectoryJob::default(); 1],
            current_claims: &mut [EMPTY; 12],
            previous_claims: &mut [EMPTY; 12],
            root: &mut [0; BYTES],
            leaf: &mut [0; BYTES],
            index: &mut [0; BYTES],
            inode: &mut [0; BYTES],
            new_index: &mut [0; BYTES],
            transfer: &mut [0; BYTES],
            stage: &mut [0; 2 * BYTES],
        },
        4,
        READ_BLOCKS,
    )
}
fn commit_fixture(adapter: &mut BlockConfiguration<ReadBus<'_>>) -> Result<(), &'static str> {
    let mut disk = WritableDisk::new(adapter, BLOCKS)?;
    let entry = partition(&mut disk)?;
    let geometry = Geometry::new(BYTES as u32, entry.last_lba - entry.first_lba + 1)
        .map_err(|_| "streaming geometry")?;
    let mut volume = OrderedDisk {
        disk,
        geometry,
        attempted: 0,
        completed: 0,
    };
    verify(&mut volume, false)?;
    let request = StreamRequest {
        volume: guid(3),
        generation: id(12),
        credentials: OWNER,
        name: "report",
        inode: id(9),
        offset: 0,
        length: LENGTH,
    };
    let mut source = Generated { next: 0, calls: 0 };
    let full = [
        PINS[0],
        PINS[1],
        PINS[2],
        PINS[3],
        Extent {
            start: NEW.start,
            end: geometry.block_count(),
        },
    ];
    if !matches!(
        apply(
            &mut volume,
            StreamRequest {
                credentials: Credentials {
                    uid: 1002,
                    gid: OWNER.gid
                },
                ..request
            },
            &mut source,
            &PINS
        ),
        Err(StreamError::File(file_write::Error::Denied))
    ) || !matches!(
        apply(
            &mut volume,
            StreamRequest {
                offset: u64::MAX,
                length: 0,
                ..request
            },
            &mut source,
            &PINS
        ),
        Ok(Outcome::Unchanged { length: LENGTH })
    ) || !matches!(
        apply(&mut volume, request, &mut source, &full),
        Err(StreamError::File(file_write::Error::Full))
    ) || source.calls != 0
        || volume.attempted != 0
        || volume.completed != 0
    {
        return Err("streaming mutation controls differed");
    }
    let result = apply(&mut volume, request, &mut source, &PINS).map_err(|error| {
        serial::line(format_args!("Streaming write: {error:?}"));
        "streaming publication failed"
    })?;
    if !matches!(result,Outcome::Committed{commit,bytes,length}if commit.slot==0&&commit.checkpoint.generation.get()==13&&commit.checkpoint.root_lba==ROOT&&bytes as u64==LENGTH&&length==LENGTH)
        || source.next != LENGTH
        || source.calls != DATA_BLOCKS
        || volume.attempted != DATA_BLOCKS + 6
        || volume.completed != DATA_BLOCKS + 6
    {
        return Err("streaming commit sequence differed");
    }
    verify(&mut volume, true)
}
fn reopen_fixture(reader: &mut Reader<'_, ReadBus<'_>>) -> Result<(), &'static str> {
    let mut disk = NativeBlocks::new(reader, BLOCKS)?;
    let entry = partition(&mut disk)?;
    let mut volume =
        PartitionDevice::new(&mut disk, entry).map_err(|_| "streaming partition view")?;
    verify(&mut volume, true)
}

struct OrderedDisk<'configuration, 'dma> {
    disk: WritableDisk<'configuration, 'dma>,
    geometry: Geometry,
    attempted: u64,
    completed: u64,
}
impl BlockDevice for OrderedDisk<'_, '_> {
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
impl WritableBlockDevice for OrderedDisk<'_, '_> {
    fn write_block(&mut self, lba: u64, sector: &[u8]) -> Result<usize, Self::Error> {
        self.attempted += 1;
        let expected = if self.completed < DATA_BLOCKS + 3 {
            Some(NEW.start + self.completed)
        } else if self.completed == DATA_BLOCKS + 4 {
            Some(0)
        } else {
            None
        };
        if expected != Some(lba) {
            return Err(ReadError::BufferLength);
        }
        let count = self.disk.write_sector(FIRST + lba, sector)?;
        if count == BYTES {
            self.completed += 1;
        }
        Ok(count)
    }
    fn flush(&mut self) -> Result<(), Self::Error> {
        self.attempted += 1;
        if ![DATA_BLOCKS + 3, DATA_BLOCKS + 5].contains(&self.completed) {
            return Err(ReadError::BufferLength);
        }
        self.disk.flush()?;
        self.completed += 1;
        Ok(())
    }
}
