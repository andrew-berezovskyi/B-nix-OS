//! VM-only FLUSH through the exclusive native VirtIO block fixture.

use bnix_virtio_pci::{
    block::{BarIo, BlockConfiguration},
    read::{Flusher, StartError},
};
use core::num::NonZeroU16;

use super::{
    Access, FrameAllocator, QUEUE_SIZE, RESET_ATTEMPTS, ReadBus, Tables, probe_device, serial,
};

#[derive(Clone, Copy)]
enum Expected {
    Complete,
    ReadOnly,
}

/// Verify one actual FLUSH completion, or refuse the read-only control.
///
/// # Safety
/// Apply the same one-BSP exclusive q35 endpoint contract as the native
/// sector probe. The host must supply only the new disposable raw fixture.
pub(crate) unsafe fn probe_hotplug_virtio_flush(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    profile: &str,
) {
    let (expected, access) = match profile {
        "valid" => (Expected::Complete, Access::BusMaster),
        "readonly" => (Expected::ReadOnly, Access::MmioOnly),
        _ => panic!("unknown VirtIO FLUSH fixture profile"),
    };
    // SAFETY: The caller supplies the exclusive disposable QEMU endpoint.
    let (bus, result) = unsafe {
        probe_device(tables, frames, access, |adapter| {
            flush_fixture(adapter, expected)
        })
    };
    if result.is_none() {
        serial::line(format_args!(
            "BNIX_VIRTIO_FLUSH target=absent bus={bus:02x}"
        ));
        return;
    }
    let teardown =
        "status=0 bme_disabled=1 mem_disabled=1 bars_restored=1 mmio_unmapped=1 frames_restored=1";
    match expected {
        Expected::Complete => serial::line(format_args!(
            "BNIX_VIRTIO_FLUSH bdf={bus:02x}:00.0 result=complete queue={QUEUE_SIZE} used_status=0 sector_writes=0 {teardown}",
        )),
        Expected::ReadOnly => serial::line(format_args!(
            "BNIX_VIRTIO_FLUSH bdf={bus:02x}:00.0 result=read-only queue_inactive=1 sector_writes=0 {teardown}",
        )),
    }
}

fn flush_fixture(
    adapter: &mut BlockConfiguration<ReadBus<'_>>,
    expected: Expected,
) -> Result<(), &'static str> {
    let layout = adapter.bus_mut().queue.flush_layout();
    let polls = NonZeroU16::new(u16::MAX).unwrap();
    match (
        expected,
        Flusher::start(adapter, layout, RESET_ATTEMPTS, polls),
    ) {
        (Expected::Complete, Ok(mut flusher)) => flusher.flush().map_err(|error| {
            serial::line(format_args!("VirtIO FLUSH completion: {error:?}"));
            "VirtIO FLUSH did not complete successfully"
        }),
        (Expected::ReadOnly, Err(StartError::ReadOnlyDevice)) => verify_queue_inactive(adapter),
        (_, Err(StartError::MissingFlush)) => Err("device did not offer VIRTIO_BLK_F_FLUSH"),
        (_, Err(error)) => {
            serial::line(format_args!("VirtIO FLUSH initialization: {error:?}"));
            Err("unexpected VirtIO FLUSH initialization result")
        }
        (Expected::ReadOnly, Ok(_)) => Err("writable endpoint used for read-only FLUSH control"),
    }
}

fn verify_queue_inactive(
    adapter: &mut BlockConfiguration<ReadBus<'_>>,
) -> Result<(), &'static str> {
    let common = adapter.registers().common;
    let bus = adapter.bus_mut();
    let queues = bus.read_le16(common.num_queues.bar(), common.num_queues.offset())?;
    let selection = common
        .select(0, queues)
        .map_err(|_| "missing FLUSH fixture queue")?
        .write();
    bus.write_le16(
        selection.register.bar(),
        selection.register.offset(),
        selection.value,
    )?;
    let selected = bus.read_le16(selection.register.bar(), selection.register.offset())?;
    let enabled = bus.read_le16(common.queue_enable.bar(), common.queue_enable.offset())?;
    if selected == 0 && enabled == 0 {
        Ok(())
    } else {
        Err("read-only FLUSH control queue was active")
    }
}
