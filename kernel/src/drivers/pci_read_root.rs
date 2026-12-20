//! VM-only read-only root checkpoint recovery on one GPT partition.

use bnix_gpt::block::{BlockDevice, Copies, partition::PartitionDevice};
use bnix_rootfs::{
    Checkpoint, CopyError, FormatError, Recovered, RecoveryError, recover, space::Extent,
    volume::Root,
};
use bnix_virtio_pci::read::Reader;

use super::{
    BYTES, FrameAllocator, ReadBus, Tables,
    blocks::{GptScratch, NativeBlocks},
    probe, serial,
};

const BLOCK_COUNT: u64 = 4096;
const FIRST: u64 = 64;
const LAST: u64 = 255;
const OLDER_ROOT: u64 = 8;
const NEWER_ROOT: u64 = 19;
const OLDER_GENERATION: u64 = 7;
const NEWER_GENERATION: u64 = 12;
const DISK_GUID: [u8; 16] = [
    0, 0, 0x28, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
];
const PARTITION_GUID: [u8; 16] = [
    1, 0, 0x28, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
];
const TYPE_GUID: [u8; 16] = [
    2, 0, 0x28, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
];
const VOLUME: [u8; 16] = [
    3, 0, 0x28, 0xb4, 0x69, 0x6e, 0, 0x40, 0x80, 0, 0, 0, 0, 0, 0, 1,
];

#[derive(Clone, Copy)]
enum Expected {
    Matched,
    Fallback,
    TypedFallback,
    Reject,
    Legacy,
}

/// Validate only checkpoint recovery through the read-only fixture.
///
/// # Safety
/// The caller owns the dedicated q35 one-BSP VM and exclusive late-added
/// read-only fixture. The kernel heap must already be initialized.
pub(crate) unsafe fn probe_hotplug_virtio_root_recovery(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    profile: &str,
) {
    let expected = match profile {
        "matched" => Expected::Matched,
        "fallback" => Expected::Fallback,
        "typed-fallback" => Expected::TypedFallback,
        "reject" => Expected::Reject,
        "legacy" => Expected::Legacy,
        _ => panic!("unknown VirtIO root recovery fixture profile"),
    };
    // SAFETY: The isolated late-added read-only endpoint is caller-owned.
    let (bus, result) =
        unsafe { probe(tables, frames, |reader| recover_fixture(reader, expected)) };
    if result.is_none() {
        serial::line(format_args!("BNIX_VIRTIO_ROOT target=absent bus={bus:02x}"));
        return;
    }

    let outcome = match expected {
        Expected::Matched => {
            "outcome=matched slot=1 generation=12 root_lba=19 bytes=512 root_match=1 other_generation=7"
        }
        Expected::Fallback => {
            "outcome=fallback slot=0 generation=7 root_lba=8 bytes=512 root_match=1 newer=root-checksum"
        }
        Expected::TypedFallback => {
            "outcome=typed-fallback slot=0 generation=7 root_lba=8 bytes=512 root_match=1 newer=root-checksum typed_root_valid=1"
        }
        Expected::Reject => "outcome=refused slot0=root-checksum slot1=root-checksum",
        Expected::Legacy => {
            "outcome=legacy-refused slot0=unsupported-version-0 slot1=unsupported-version-0"
        }
    };
    serial::line(format_args!(
        "BNIX_VIRTIO_ROOT bdf={bus:02x}:00.0 gpt=matched partition=1 first={FIRST} last={LAST} {outcome} status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1",
    ));
}

fn recover_fixture(
    reader: &mut Reader<'_, ReadBus<'_>>,
    expected: Expected,
) -> Result<(), &'static str> {
    let mut disk = NativeBlocks::new(reader, BLOCK_COUNT)?;
    let mut gpt = GptScratch::new()?;
    let table = gpt.discover(&mut disk).map_err(|error| {
        serial::line(format_args!("Root fixture GPT discovery: {error:?}"));
        "root fixture GPT invalid"
    })?;
    if !matches!(table.copies, Copies::Matched)
        || table.header.disk_guid() != DISK_GUID
        || table.header.usable_lbas() != (34..=4062)
    {
        return Err("unexpected root fixture GPT identity");
    }
    let mut partitions = table.table.iter();
    let entry = partitions.next().ok_or("root fixture partition missing")?;
    if entry.slot != 1
        || entry.type_guid != TYPE_GUID
        || entry.unique_guid != PARTITION_GUID
        || entry.lbas() != (FIRST..=LAST)
        || entry.attributes != 0
        || partitions.next().is_some()
    {
        return Err("unexpected root fixture partition");
    }

    let mut partition =
        PartitionDevice::new(&mut disk, entry).map_err(|_| "invalid root partition view")?;
    let mut sector = [0; BYTES];
    let (root_lba, multiplier, addition) = match (expected, recover(&mut partition, &mut sector)) {
        (
            Expected::Matched,
            Ok(Recovered {
                slot: 1,
                checkpoint,
                other: Ok(older),
            }),
        ) if expected_checkpoint(checkpoint, NEWER_GENERATION, NEWER_ROOT)
            && expected_checkpoint(older, OLDER_GENERATION, OLDER_ROOT) =>
        {
            (NEWER_ROOT, 61, 0x9d)
        }
        (
            Expected::Fallback | Expected::TypedFallback,
            Ok(Recovered {
                slot: 0,
                checkpoint,
                other: Err(CopyError::RootChecksum),
            }),
        ) if expected_checkpoint(checkpoint, OLDER_GENERATION, OLDER_ROOT) => {
            (OLDER_ROOT, 29, 0x47)
        }
        (
            Expected::Reject,
            Err(RecoveryError::BothInvalid(CopyError::RootChecksum, CopyError::RootChecksum)),
        ) => {
            return Ok(());
        }
        (
            Expected::Legacy,
            Err(RecoveryError::BothInvalid(
                CopyError::Format(FormatError::UnsupportedVersion(0)),
                CopyError::Format(FormatError::UnsupportedVersion(0)),
            )),
        ) => return Ok(()),
        (_, result) => {
            serial::line(format_args!("Root checkpoint recovery: {result:?}"));
            return Err("unexpected root checkpoint recovery");
        }
    };

    if matches!(expected, Expected::TypedFallback) {
        let count = partition
            .read_blocks(NEWER_ROOT..NEWER_ROOT + 1, &mut sector)
            .map_err(|_| "alternate root sector reread failed")?;
        if count != BYTES {
            return Err("alternate root transfer differs");
        }
        let alternate = Root::parse(partition.geometry(), NEWER_ROOT, &sector)
            .map_err(|_| "alternate root lost its valid inner checksum")?;
        if !alternate
            .directory_extents()
            .eq([Extent { start: 4, end: 6 }])
            || !alternate.index_extents().eq([Extent { start: 9, end: 11 }])
        {
            return Err("alternate typed root extents differ");
        }
    }

    let count = partition
        .read_blocks(root_lba..root_lba + 1, &mut sector)
        .map_err(|_| "selected root sector reread failed")?;
    if count != BYTES
        || !sector.iter().copied().enumerate().all(|(index, byte)| {
            byte == (index as u8)
                .wrapping_mul(multiplier)
                .wrapping_add(addition)
        })
    {
        return Err("selected root payload differs");
    }
    Ok(())
}

fn expected_checkpoint(checkpoint: Checkpoint, generation: u64, root: u64) -> bool {
    checkpoint.volume == VOLUME
        && checkpoint.generation.get() == generation
        && checkpoint.root_lba == root
}
