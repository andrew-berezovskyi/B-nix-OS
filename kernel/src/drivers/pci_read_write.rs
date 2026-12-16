//! VM-only single-sector WRITE/FLUSH and fresh-device readback.

use bnix_virtio_pci::{
    block::BlockConfiguration,
    read::{Reader, Writer},
};
use core::num::NonZeroU16;

use super::{
    Access, BYTES, FrameAllocator, RESET_ATTEMPTS, ReadBus, Tables, probe, probe_device, serial,
};

const BLOCKS: u64 = 4096;
const LBA: u64 = 7;
const LEFT: (u8, u8) = (17, 0x61);
const OLD: (u8, u8) = (31, 0x72);
const NEW: (u8, u8) = (53, 0x91);
const RIGHT: (u8, u8) = (47, 0x83);

/// Run one phase of the dedicated disposable persistence fixture.
///
/// # Safety
/// The caller isolates the exclusive device on the single-BSP q35 profile.
/// The host must attach only the new disposable image by late insertion.
/// Reopen uses the same image with readonly backing in a new QEMU process.
pub(crate) unsafe fn probe_hotplug_virtio_write(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    phase: &str,
) {
    let (bus, result) = match phase {
        // SAFETY: The caller establishes the dedicated disposable device.
        "commit" => unsafe { probe_device(tables, frames, Access::BusMaster, commit) },
        // SAFETY: The caller establishes the read-only reopen profile.
        "reopen" => unsafe { probe(tables, frames, reopen) },
        _ => panic!("unknown VirtIO WRITE fixture phase"),
    };
    if result.is_none() {
        serial::line(format_args!(
            "BNIX_VIRTIO_WRITE target=absent bus={bus:02x}"
        ));
        return;
    }
    let teardown =
        "status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
    let evidence = if phase == "commit" {
        "fingerprint=1 write_status=0 flush_status=0"
    } else {
        "matches=1"
    };
    serial::line(format_args!(
        "BNIX_VIRTIO_WRITE bdf={bus:02x}:00.0 phase={phase} lba={LBA} bytes={BYTES} guards=2 {evidence} {teardown}",
    ));
}

fn commit(adapter: &mut BlockConfiguration<ReadBus<'_>>) -> Result<(), &'static str> {
    let layout = adapter.bus_mut().queue.layout();
    let polls = NonZeroU16::new(u16::MAX).unwrap();
    let mut writer = Writer::start(adapter, layout, RESET_ATTEMPTS, polls).map_err(|error| {
        serial::line(format_args!("VirtIO WRITE initialization: {error:?}"));
        "VirtIO WRITE initialization refused"
    })?;
    if writer.block_config().block_count() != BLOCKS {
        return Err("unexpected writable fixture capacity");
    }
    verify_fingerprint(OLD, |lba, output| {
        writer.read(lba..lba + 1, output).map_err(|error| {
            serial::line(format_args!("VirtIO WRITE preflight READ: {error:?}"));
            "preflight sector read failed"
        })
    })?;
    let payload = core::array::from_fn::<_, BYTES, _>(|index| pattern(NEW, index));
    writer
        .write_and_flush(LBA..LBA + 1, &payload)
        .map_err(|error| {
            serial::line(format_args!("VirtIO WRITE or FLUSH completion: {error:?}"));
            "WRITE/FLUSH did not complete successfully"
        })
}

fn reopen(reader: &mut Reader<'_, ReadBus<'_>>) -> Result<(), &'static str> {
    if reader.block_config().block_count() != BLOCKS {
        return Err("unexpected reopened fixture capacity");
    }
    verify_fingerprint(NEW, |lba, output| {
        reader.read(lba..lba + 1, output).map_err(|error| {
            serial::line(format_args!("VirtIO WRITE reopen READ: {error:?}"));
            "reopen sector read failed"
        })
    })
}

fn verify_fingerprint(
    middle: (u8, u8),
    mut read: impl FnMut(u64, &mut [u8]) -> Result<usize, &'static str>,
) -> Result<(), &'static str> {
    let mut output = [0; BYTES];
    for (lba, recipe) in [(LBA - 1, LEFT), (LBA, middle), (LBA + 1, RIGHT)] {
        if read(lba, &mut output)? != BYTES
            || !output
                .iter()
                .copied()
                .enumerate()
                .all(|(index, byte)| byte == pattern(recipe, index))
        {
            serial::line(format_args!(
                "VirtIO WRITE fixture fingerprint mismatch lba={lba}"
            ));
            return Err("unexpected fixture fingerprint");
        }
    }
    Ok(())
}

fn pattern((multiplier, addition): (u8, u8), index: usize) -> u8 {
    (index as u8)
        .wrapping_mul(multiplier)
        .wrapping_add(addition)
}
