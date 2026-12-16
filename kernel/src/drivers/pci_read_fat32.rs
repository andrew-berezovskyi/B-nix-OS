//! VM-only FAT32 file reads over native VirtIO and a matched GPT ESP.

use bnix_fat32::{Error as FatError, FormatError, Limits, ShortName, Volume};
use bnix_gpt::block::{Copies, partition::PartitionDevice};
use bnix_virtio_pci::read::Reader;

use super::{
    BYTES, FrameAllocator, ReadBus, Tables,
    blocks::{GptScratch, NativeBlocks},
    probe, serial,
};

const FAT_FIXTURE_BLOCKS: u64 = 73_728;
const FIRST: u64 = 2048;
const LAST: u64 = 71_679;
const FILE: &str = "EVIDENCE.BIN";
const FILE_BYTES: usize = 1101;
const FILL: u8 = 0xcc;
const ESP_GUID: [u8; 16] = [
    0x28, 0x73, 0x2a, 0xc1, 0x1f, 0xf8, 0xd2, 0x11, 0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b,
];

#[derive(Clone, Copy, Eq, PartialEq)]
enum Expected {
    Valid,
    Corrupt,
}

/// Validate a known-good FAT32 payload or its specific mirrored-chain error.
///
/// # Safety
/// The same exclusive one-BSP QEMU configuration as the native sector probe
/// applies. The kernel heap must already be initialized.
pub(crate) unsafe fn probe_hotplug_virtio_fat32(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    profile: &str,
) {
    let expected = match profile {
        "valid" => Expected::Valid,
        "corrupt" => Expected::Corrupt,
        _ => panic!("unknown VirtIO FAT32 fixture profile"),
    };
    // SAFETY: The caller establishes exclusive fixture ownership.
    let (bus, result) = unsafe { probe(tables, frames, |reader| read_esp(reader, expected)) };
    if result.is_none() {
        serial::line(format_args!(
            "BNIX_VIRTIO_FAT32 target=absent bus={bus:02x}"
        ));
        return;
    }
    let teardown =
        "status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
    match expected {
        Expected::Valid => serial::line(format_args!(
            "BNIX_VIRTIO_FAT32 bdf={bus:02x}:00.0 copies=matched first={FIRST} last={LAST} file={FILE} bytes={FILE_BYTES} matches=1 {teardown}",
        )),
        Expected::Corrupt => serial::line(format_args!(
            "BNIX_VIRTIO_FAT32 bdf={bus:02x}:00.0 copies=matched first={FIRST} last={LAST} file={FILE} error=fat-mirror output_untouched=1 {teardown}",
        )),
    }
}

fn read_esp(reader: &mut Reader<'_, ReadBus<'_>>, expected: Expected) -> Result<(), &'static str> {
    let mut device = NativeBlocks::new(reader, FAT_FIXTURE_BLOCKS)?;
    let mut gpt = GptScratch::new()?;
    let discovered = gpt.discover(&mut device).map_err(|error| {
        serial::line(format_args!("FAT32 fixture GPT discovery: {error:?}"));
        "FAT32 fixture GPT invalid"
    })?;
    if !matches!(discovered.copies, Copies::Matched) {
        return Err("FAT32 fixture GPT copies differ");
    }
    let mut partitions = discovered.table.iter();
    let esp = partitions.next().ok_or("FAT32 fixture partition missing")?;
    if esp.slot != 1
        || esp.type_guid != ESP_GUID
        || esp.lbas() != (FIRST..=LAST)
        || partitions.next().is_some()
    {
        return Err("unexpected FAT32 fixture partition");
    }
    let mut partition =
        PartitionDevice::new(&mut device, esp).map_err(|_| "invalid FAT32 partition view")?;
    let mut scratch = [0; BYTES];
    let mut volume = Volume::mount(&mut partition, &mut scratch).map_err(|error| {
        serial::line(format_args!("FAT32 fixture boot record: {error:?}"));
        "FAT32 fixture boot record invalid"
    })?;
    let mut output = [FILL; FILE_BYTES + 13];
    let limits = Limits {
        root_clusters: 1.try_into().unwrap(),
        file_clusters: 3.try_into().unwrap(),
    };
    let name = ShortName::parse(FILE).expect("fixed valid FAT32 file name");
    let result = volume.read_root_file(name, &mut output, &mut scratch, limits);
    match (expected, result) {
        (Expected::Valid, Ok(FILE_BYTES)) => {
            let (data, tail) = output.split_at(FILE_BYTES);
            if data
                .iter()
                .copied()
                .enumerate()
                .all(|(index, byte)| byte == (index as u8).wrapping_mul(41).wrapping_add(0xb3))
                && tail.iter().all(|&byte| byte == FILL)
            {
                return Ok(());
            }
            Err("FAT32 fixture payload differs")
        }
        (Expected::Corrupt, Err(FatError::Format(FormatError::FatMirror)))
            if output.iter().all(|&byte| byte == FILL) =>
        {
            Ok(())
        }
        (_, result) => {
            serial::line(format_args!("FAT32 fixture read: {result:?}"));
            Err("unexpected FAT32 fixture outcome")
        }
    }
}
