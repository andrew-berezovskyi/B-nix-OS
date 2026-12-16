//! Typed offsets for the baseline modern VirtIO PCI register set.

use core::marker::PhantomData;

use super::{Notify, Region, Transport};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Bounds,
    Alignment,
    QueueIndex,
    QueueSize,
    Notify,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReadOnly;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReadWrite;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WriteOnly;

/// A register address expressed relative to its validated memory BAR.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Register<T, A> {
    bar: u8,
    offset: u64,
    marker: PhantomData<(T, A)>,
}

impl<T, A> Register<T, A> {
    pub fn bar(&self) -> u8 {
        self.bar
    }

    pub fn offset(&self) -> u64 {
        self.offset
    }

    pub const fn width(&self) -> usize {
        size_of::<T>()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RegisterPair<A> {
    pub low: Register<u32, A>,
    pub high: Register<u32, A>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Write<T, A> {
    pub register: Register<T, A>,
    pub value: T,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Common {
    pub device_feature_select: Register<u32, ReadWrite>,
    pub device_feature: Register<u32, ReadOnly>,
    pub driver_feature_select: Register<u32, ReadWrite>,
    pub driver_feature: Register<u32, ReadWrite>,
    pub msix_config: Register<u16, ReadWrite>,
    pub num_queues: Register<u16, ReadOnly>,
    pub device_status: Register<u8, ReadWrite>,
    pub config_generation: Register<u8, ReadOnly>,
    queue_select: Register<u16, ReadWrite>,
    pub queue_size: Register<u16, ReadWrite>,
    pub queue_msix_vector: Register<u16, ReadWrite>,
    pub queue_enable: Register<u16, ReadWrite>,
    pub queue_notify_off: Register<u16, ReadOnly>,
    pub queue_desc: RegisterPair<ReadWrite>,
    pub queue_driver: RegisterPair<ReadWrite>,
    pub queue_device: RegisterPair<ReadWrite>,
}

impl Common {
    fn new(region: Region) -> Result<Self, Error> {
        Ok(Self {
            device_feature_select: at(region, 0)?,
            device_feature: at(region, 4)?,
            driver_feature_select: at(region, 8)?,
            driver_feature: at(region, 12)?,
            msix_config: at(region, 16)?,
            num_queues: at(region, 18)?,
            device_status: at(region, 20)?,
            config_generation: at(region, 21)?,
            queue_select: at(region, 22)?,
            queue_size: at(region, 24)?,
            queue_msix_vector: at(region, 26)?,
            queue_enable: at(region, 28)?,
            queue_notify_off: at(region, 30)?,
            queue_desc: pair(region, 32)?,
            queue_driver: pair(region, 40)?,
            queue_device: pair(region, 48)?,
        })
    }

    /// Prepare selector data. The MMIO owner must serialize accesses to the
    /// selector and all queue-relative fields for every transaction.
    pub fn select(self, index: u16, num_queues: u16) -> Result<QueueSelection, Error> {
        if index >= num_queues {
            return Err(Error::QueueIndex);
        }
        Ok(QueueSelection {
            register: self.queue_select,
            index,
        })
    }

    /// Plan the size write for a selected, disabled split queue.
    pub fn size(self, requested: u16, advertised: u16) -> Result<Write<u16, ReadWrite>, Error> {
        if !requested.is_power_of_two() || requested > 32768 || requested > advertised {
            return Err(Error::QueueSize);
        }
        Ok(Write {
            register: self.queue_size,
            value: requested,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QueueSelection {
    register: Register<u16, ReadWrite>,
    index: u16,
}

impl QueueSelection {
    pub fn write(self) -> Write<u16, ReadWrite> {
        Write {
            register: self.register,
            value: self.index,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Device(Region);

impl Device {
    pub fn read_u8(self, offset: u64) -> Result<Register<u8, ReadOnly>, Error> {
        at(self.0, offset)
    }

    pub fn read_u16(self, offset: u64) -> Result<Register<u16, ReadOnly>, Error> {
        at(self.0, offset)
    }

    pub fn read_u32(self, offset: u64) -> Result<Register<u32, ReadOnly>, Error> {
        at(self.0, offset)
    }

    pub fn read_u64(self, offset: u64) -> Result<RegisterPair<ReadOnly>, Error> {
        pair(self.0, offset)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Registers {
    pub common: Common,
    /// The eventual MMIO read has the interrupt acknowledgement side effect.
    pub isr: Register<u8, ReadOnly>,
    pub device: Option<Device>,
    notify: Notify,
}

impl Registers {
    /// Derive register metadata without performing any I/O.
    pub fn new(transport: Transport) -> Result<Self, Error> {
        Ok(Self {
            common: Common::new(transport.common)?,
            isr: at(transport.isr, 0)?,
            device: transport.device.map(Device),
            notify: transport.notify,
        })
    }

    /// Plan a baseline 16-bit notify write using the value read from
    /// queue_notify_off after selecting this queue. The device must use
    /// ordinary queue index notifications with no notification features.
    pub fn notify(
        self,
        selection: QueueSelection,
        queue_notify_off: u16,
    ) -> Result<Write<u16, WriteOnly>, Error> {
        let region = self.notify.region();
        let offset = self
            .notify
            .offset(queue_notify_off)
            .map_err(|_| Error::Notify)?;
        Ok(Write {
            register: at(region, offset - region.offset)?,
            value: selection.index,
        })
    }
}

fn at<T, A>(region: Region, relative: u64) -> Result<Register<T, A>, Error> {
    let bytes = size_of::<T>() as u64;
    if relative
        .checked_add(bytes)
        .is_none_or(|end| end > region.bytes)
    {
        return Err(Error::Bounds);
    }
    let offset = region.offset.checked_add(relative).ok_or(Error::Bounds)?;
    if !offset.is_multiple_of(bytes) {
        return Err(Error::Alignment);
    }
    Ok(Register {
        bar: region.bar,
        offset,
        marker: PhantomData,
    })
}

fn pair<A>(region: Region, relative: u64) -> Result<RegisterPair<A>, Error> {
    let high = relative.checked_add(4).ok_or(Error::Bounds)?;
    Ok(RegisterPair {
        low: at(region, relative)?,
        high: at(region, high)?,
    })
}
