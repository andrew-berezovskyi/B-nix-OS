//! Minimal probe of an exclusively owned, reset modern VirtIO common region.

use core::num::NonZeroU16;

use crate::{block::BarIo, registers::Common};

#[derive(Debug, Eq, PartialEq)]
pub enum Error<E> {
    Bus(E),
    InitialStatus(u8),
    QueueCount,
    QueueSelector,
    QueueSize(u16),
    QueueEnabled,
    Version1,
    SelectorRestore,
    ResetTimeout,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Evidence {
    pub queues: u16,
    pub queue_size: u16,
    pub feature_page_one: u32,
}

/// Inspect the common configuration of a fresh, exclusively owned device.
/// The caller maps a validated aperture before use, holds PCI MEM decode
/// during this call, and keeps bus mastering disabled. This never negotiates
/// features, enables a queue, or sets DRIVER_OK.
pub fn inspect<B: BarIo>(
    bus: &mut B,
    common: Common,
    reset_polls: NonZeroU16,
) -> Result<Evidence, Error<B::Error>> {
    let status = common.device_status;
    let initial = bus
        .read_u8(status.bar(), status.offset())
        .map_err(Error::Bus)?;
    if initial != 0 {
        return Err(Error::InitialStatus(initial));
    }
    let evidence = observe(bus, common);
    // The fresh device is owned. Run reset even on an observation error.
    bus.write_u8(status.bar(), status.offset(), 0)
        .map_err(Error::Bus)?;
    for _ in 0..reset_polls.get() {
        if bus
            .read_u8(status.bar(), status.offset())
            .map_err(Error::Bus)?
            == 0
        {
            return evidence;
        }
    }
    Err(Error::ResetTimeout)
}

fn observe<B: BarIo>(bus: &mut B, common: Common) -> Result<Evidence, Error<B::Error>> {
    let num_queues = common.num_queues;
    let queues = bus
        .read_le16(num_queues.bar(), num_queues.offset())
        .map_err(Error::Bus)?;
    let select = common
        .select(0, queues)
        .map_err(|_| Error::QueueCount)?
        .write()
        .register;
    if bus
        .read_le16(select.bar(), select.offset())
        .map_err(Error::Bus)?
        != 0
    {
        return Err(Error::QueueSelector);
    }
    let size = common.queue_size;
    let queue_size = bus
        .read_le16(size.bar(), size.offset())
        .map_err(Error::Bus)?;
    if !queue_size.is_power_of_two() || queue_size > 32768 {
        return Err(Error::QueueSize(queue_size));
    }
    let enable = common.queue_enable;
    if bus
        .read_le16(enable.bar(), enable.offset())
        .map_err(Error::Bus)?
        != 0
    {
        return Err(Error::QueueEnabled);
    }

    let selector = common.device_feature_select;
    let feature = common.device_feature;
    let original = bus
        .read_le32(selector.bar(), selector.offset())
        .map_err(Error::Bus)?;
    let page = (|| {
        bus.write_le32(selector.bar(), selector.offset(), 1)
            .map_err(Error::Bus)?;
        bus.read_le32(feature.bar(), feature.offset())
            .map_err(Error::Bus)
    })();
    // Restore even if page selection or reading the offered bits failed.
    bus.write_le32(selector.bar(), selector.offset(), original)
        .map_err(Error::Bus)?;
    if bus
        .read_le32(selector.bar(), selector.offset())
        .map_err(Error::Bus)?
        != original
    {
        return Err(Error::SelectorRestore);
    }
    let feature_page_one = page?;
    if feature_page_one & 1 == 0 {
        return Err(Error::Version1);
    }
    Ok(Evidence {
        queues,
        queue_size,
        feature_page_one,
    })
}
