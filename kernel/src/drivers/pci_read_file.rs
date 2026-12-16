//! VM-only 32 MiB regular-file read and permission check over VirtIO.

use alloc::vec::Vec;
use bnix_gpt::{
    Partition,
    block::{BlockDevice, Copies, partition::PartitionDevice},
};
use bnix_rootfs::{
    file::{self, Credentials},
    inode::Inode,
    space::Extent,
};
use bnix_virtio_pci::read::Reader;
use core::num::NonZeroU32;

use super::{
    BYTES, FrameAllocator, ReadBus, Tables,
    blocks::{GptScratch, NativeBlocks},
    probe, serial,
};

const BLOCK_COUNT: u64 = 73_728;
const FIRST: u64 = 2048;
const LAST: u64 = 71_679;
const INODE_LBA: u64 = 8;
const INODE_ID: u64 = 0x1_0000_0434;
const FILE_BYTES: usize = 32 * 1024 * 1024;
const DATA_READS: u64 = (FILE_BYTES / BYTES) as u64;
const READ_BLOCKS: NonZeroU32 = NonZeroU32::new(32).unwrap();
const CHUNK: usize = BYTES * READ_BLOCKS.get() as usize;
const FILE_CRC: u32 = 0x6a64_d240;
const EXTENTS: [Extent; 2] = [
    Extent {
        start: 35_000,
        end: 67_768,
    },
    Extent {
        start: 64,
        end: 32_832,
    },
];
const GUARDS: [(u64, u8); 4] = [(63, 0x47), (32_832, 0x48), (34_999, 0x49), (67_768, 0x4a)];
const DISK_GUID: [u8; 16] = [
    0, 0, 0x34, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
];
const PARTITION_GUID: [u8; 16] = [
    1, 0, 0x34, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
];
const TYPE_GUID: [u8; 16] = [
    2, 0, 0x34, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
];

/// Verify file data and deny a different identity before publishing DMA.
///
/// # Safety
/// Run only with the dedicated single-BSP QEMU environment. The host owns
/// the new disposable read-only file and exclusive late-added PCI device.
pub(crate) unsafe fn probe_hotplug_virtio_file_read(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
) {
    // SAFETY: The fixture and PCI device are isolated by the caller.
    let (bus, result) = unsafe { probe(tables, frames, verify_fixture) };
    if result.is_none() {
        serial::line(format_args!("BNIX_VIRTIO_FILE target=absent bus={bus:02x}"));
        return;
    }
    serial::line(format_args!(
        "BNIX_VIRTIO_FILE bdf={bus:02x}:00.0 gpt=matched partition=1 first={FIRST} last={LAST} inode_lba={INODE_LBA} bytes={FILE_BYTES} crc32={FILE_CRC:08x} extents=2 data_reads={DATA_READS} guards=4 denied=1 denied_reads=0 status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1",
    ));
}

fn verify_fixture(reader: &mut Reader<'_, ReadBus<'_>>) -> Result<(), &'static str> {
    let mut disk = NativeBlocks::new(reader, BLOCK_COUNT)?;
    let partition = fixture_partition(&mut disk)?;
    let mut inode_sector = [0; BYTES];
    let geometry = {
        let mut volume =
            PartitionDevice::new(&mut disk, partition).map_err(|_| "invalid file partition")?;
        let count = volume
            .read_blocks(INODE_LBA..INODE_LBA + 1, &mut inode_sector)
            .map_err(|_| "file fixture inode read failed")?;
        if count != BYTES {
            return Err("file fixture inode transfer was short");
        }
        volume.geometry()
    };
    let inode = Inode::parse(geometry, INODE_LBA, &inode_sector).map_err(|error| {
        serial::line(format_args!("File fixture inode: {error:?}"));
        "invalid file fixture inode"
    })?;
    let meta = inode.metadata();
    if meta.inode.get() != INODE_ID
        || meta.len_bytes != FILE_BYTES as u64
        || meta.uid != 1001
        || meta.gid != 2002
        || meta.mode != 0o440
        || !inode.extents().eq(EXTENTS)
    {
        return Err("unexpected file fixture inode identity");
    }

    let mut sector = [0; BYTES];
    let before = disk.read_attempts();
    {
        let mut volume =
            PartitionDevice::new(&mut disk, partition).map_err(|_| "invalid file partition")?;
        let mut denied = [0xa5; 32];
        let result = file::read_at(
            &mut volume,
            &inode,
            Credentials {
                uid: 1003,
                gid: 2004,
            },
            0,
            &mut denied,
            &mut sector,
            READ_BLOCKS,
        );
        if result != Err(file::Error::Denied) || denied != [0xa5; 32] {
            return Err("file fixture authorization did not deny");
        }
    }
    if disk.read_attempts() != before {
        return Err("denied read attempted a physical transfer");
    }

    let pre_data = disk.reads();
    {
        let mut volume =
            PartitionDevice::new(&mut disk, partition).map_err(|_| "invalid file partition")?;
        verify_payload(&mut volume, &inode, &mut sector)?;
    }
    if disk.reads() - pre_data != DATA_READS || disk.read_attempts() - before != DATA_READS {
        return Err("unexpected physical command count for file");
    }
    let mut volume =
        PartitionDevice::new(&mut disk, partition).map_err(|_| "invalid file partition")?;
    for (lba, byte) in GUARDS {
        let count = volume
            .read_blocks(lba..lba + 1, &mut sector)
            .map_err(|_| "file fixture guard read failed")?;
        if count != BYTES || sector != [byte; BYTES] {
            return Err("file fixture guard differs");
        }
    }
    Ok(())
}

fn fixture_partition(disk: &mut NativeBlocks<'_, '_, '_>) -> Result<Partition, &'static str> {
    let mut scratch = GptScratch::new()?;
    let table = scratch.discover(disk).map_err(|error| {
        serial::line(format_args!("File fixture GPT: {error:?}"));
        "invalid file fixture GPT"
    })?;
    if !matches!(table.copies, Copies::Matched)
        || table.header.disk_guid() != DISK_GUID
        || table.header.usable_lbas() != (34..=73_694)
    {
        return Err("unexpected file fixture GPT identity");
    }
    let mut partitions = table.table.iter();
    let entry = partitions.next().ok_or("file fixture partition missing")?;
    if entry.slot != 1
        || entry.type_guid != TYPE_GUID
        || entry.unique_guid != PARTITION_GUID
        || entry.lbas() != (FIRST..=LAST)
        || entry.attributes != 0
        || partitions.next().is_some()
    {
        return Err("unexpected file fixture partition");
    }
    Ok(entry)
}

fn verify_payload<D: BlockDevice>(
    device: &mut D,
    inode: &Inode<'_>,
    sector: &mut [u8],
) -> Result<(), &'static str>
where
    D::Error: core::fmt::Debug,
{
    let mut output = Vec::new();
    output
        .try_reserve_exact(CHUNK)
        .map_err(|_| "file read buffer allocation failed")?;
    output.resize(CHUNK, 0);
    let mut crc = u32::MAX;
    for offset in (0..FILE_BYTES).step_by(CHUNK) {
        let count = file::read_at(
            device,
            inode,
            Credentials {
                uid: 1003,
                gid: 2002,
            },
            offset as u64,
            &mut output,
            sector,
            READ_BLOCKS,
        )
        .map_err(|error| {
            serial::line(format_args!(
                "File fixture transfer offset={offset}: {error:?}"
            ));
            "file fixture read failed"
        })?;
        if count != CHUNK {
            return Err("file fixture was truncated");
        }
        for (within, &byte) in output.iter().enumerate() {
            let index = offset + within;
            let expected = (index * 31 + index / 257 * 17 + index / 1_048_576 * 113) as u8;
            if byte != expected {
                return Err("file fixture payload differs");
            }
            crc = (crc >> 8) ^ CRC_TABLE[((crc as u8) ^ byte) as usize];
        }
    }
    if !crc != FILE_CRC {
        return Err("file fixture CRC differs");
    }
    Ok(())
}

// Reflected CRC-32/ISO-HDLC, matching the archive and root metadata codec.
const CRC_TABLE: [u32; 256] = {
    let mut table = [0; 256];
    let mut index = 0;
    while index != table.len() {
        let mut crc = index as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = (crc >> 1) ^ (0xedb8_8320 & (crc & 1).wrapping_neg());
            bit += 1;
        }
        table[index] = crc;
        index += 1;
    }
    table
};
