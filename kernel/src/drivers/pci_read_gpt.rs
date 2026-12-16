//! Read-only GPT discovery over one temporary native VirtIO queue.

use bnix_gpt::{
    Error as GptError,
    block::{self, BlockDevice, Copies, CopyError, DiscoveryError, partition::PartitionDevice},
};
use bnix_virtio_pci::read::Reader;

use super::{
    BYTES, FrameAllocator, ReadBus, Tables,
    blocks::{GptScratch, NativeBlocks},
    probe, serial,
};

const GPT_FIXTURE_BLOCKS: u64 = 4096;
const FIRST: u64 = 64;
const LAST: u64 = 255;
const RELATIVE: u64 = 7;
const DISK_GUID: [u8; 16] = [
    0, 0, 0x21, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
];
const UNIQUE_GUID: [u8; 16] = [
    1, 0, 0x21, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
];
const TYPE_GUID: [u8; 16] = [
    0xaf, 0x3d, 0xc6, 0x0f, 0x83, 0x84, 0x72, 0x47, 0x8e, 0x79, 0x3d, 0x69, 0xd8, 0x47, 0x7d, 0xe4,
];

#[derive(Clone, Copy, Eq, PartialEq)]
enum Expected {
    Matched,
    Backup,
    Reject,
}

/// Validate the independent disposable GPT fixture.
///
/// # Safety
/// The same exclusive one-BSP QEMU configuration as the native sector probe
/// applies. The kernel heap must already be initialized.
pub(crate) unsafe fn probe_hotplug_virtio_gpt(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    profile: &str,
) {
    let expected = match profile {
        "matched" => Expected::Matched,
        "backup" => Expected::Backup,
        "reject" => Expected::Reject,
        _ => panic!("unknown VirtIO GPT fixture profile"),
    };
    // SAFETY: The caller establishes exclusive fixture ownership.
    let (bus, reads) = unsafe { probe(tables, frames, |reader| discover(reader, expected)) };
    let Some(reads) = reads else {
        serial::line(format_args!("BNIX_VIRTIO_GPT target=absent bus={bus:02x}"));
        return;
    };
    let teardown =
        "status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
    match expected {
        Expected::Matched | Expected::Backup => {
            let copies = if expected == Expected::Matched {
                "matched"
            } else {
                "backup-only primary=header-crc"
            };
            serial::line(format_args!(
                "BNIX_VIRTIO_GPT bdf={bus:02x}:00.0 copies={copies} partition=1 first={FIRST} last={LAST} relative_lba={RELATIVE} bytes={BYTES} reads={reads} bounds_rejected=1 {teardown}",
            ));
        }
        Expected::Reject => serial::line(format_args!(
            "BNIX_VIRTIO_GPT bdf={bus:02x}:00.0 copies=rejected primary=header-crc backup=header-crc reads={reads} {teardown}",
        )),
    }
}

fn discover(reader: &mut Reader<'_, ReadBus<'_>>, expected: Expected) -> Result<u64, &'static str> {
    let mut parent = NativeBlocks::new(reader, GPT_FIXTURE_BLOCKS)?;
    let mut scratch = GptScratch::new()?;
    let result = scratch.discover(&mut parent);
    let discovered = match result {
        Ok(table) => table,
        Err(DiscoveryError::BothInvalid {
            primary: CopyError::Format(GptError::HeaderCrc),
            backup: CopyError::Format(GptError::HeaderCrc),
        }) if expected == Expected::Reject && parent.reads() == 2 => return Ok(parent.reads()),
        Err(error) => {
            serial::line(format_args!("GPT discovery: {error:?}"));
            return Err("GPT copy validation differs");
        }
    };

    if !matches!(
        (expected, discovered.copies),
        (Expected::Matched, Copies::Matched)
            | (
                Expected::Backup,
                Copies::BackupOnly {
                    primary: CopyError::Format(GptError::HeaderCrc)
                }
            )
    ) {
        return Err("unexpected GPT copy selection");
    }
    if discovered.header.disk_guid() != DISK_GUID || discovered.header.usable_lbas() != (34..=4062)
    {
        return Err("unexpected GPT disk metadata");
    }
    let mut partitions = discovered.table.iter();
    let partition = partitions.next().ok_or("GPT fixture partition missing")?;
    if partition.slot != 1
        || partition.type_guid != TYPE_GUID
        || partition.unique_guid != UNIQUE_GUID
        || partition.lbas() != (FIRST..=LAST)
        || partition.attributes != 0
        || partitions.next().is_some()
    {
        return Err("unexpected GPT partition metadata");
    }

    let mut data = [0; BYTES];
    let before_partition = parent.reads();
    {
        let mut view =
            PartitionDevice::new(&mut parent, partition).map_err(|_| "invalid partition view")?;
        let capacity = view.geometry().block_count();
        if view.read_blocks(capacity..capacity + 1, &mut data)
            != Err(block::partition::Error::ReadRange)
        {
            return Err("partition bounds were not enforced");
        }
        let bytes = view
            .read_blocks(RELATIVE..RELATIVE + 1, &mut data)
            .map_err(|_| "partition read failed")?;
        if bytes != BYTES
            || !data
                .iter()
                .copied()
                .enumerate()
                .all(|(index, byte)| byte == (index as u8).wrapping_mul(37).wrapping_add(0xa7))
        {
            return Err("partition-relative payload differs");
        }
    }

    let expected_reads = match expected {
        Expected::Matched => 67,
        Expected::Backup => 35,
        Expected::Reject => return Err("damaged GPT was accepted"),
    };
    if parent.reads() != before_partition + 1 || parent.reads() != expected_reads {
        return Err("unexpected physical sector count");
    }
    Ok(parent.reads())
}
