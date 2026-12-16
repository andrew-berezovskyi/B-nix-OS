//! Byte-snapshot to modern VirtIO block initialization adapter.

use core::{num::NonZeroU16, ops::Range};

use bnix_virtio_block::{
    SplitQueue,
    init::{BlockSnapshot, ConfigurationIo, Features},
    queue::{QueueError, SplitState},
};

use crate::{
    Bar, Transport,
    registers::{self, Registers},
};

/// Exclusive, ordered access to the discovered function's mapped memory BARs.
/// Each call performs exactly one access of the named width. The implementer
/// owns all MMIO safety, lifetime, mapping and endian conversion.
pub trait BarIo {
    type Error;

    fn read_u8(&mut self, bar: u8, offset: u64) -> Result<u8, Self::Error>;

    fn read_le16(&mut self, bar: u8, offset: u64) -> Result<u16, Self::Error>;

    fn read_le32(&mut self, bar: u8, offset: u64) -> Result<u32, Self::Error>;

    fn write_u8(&mut self, bar: u8, offset: u64, value: u8) -> Result<(), Self::Error>;

    fn write_le16(&mut self, bar: u8, offset: u64, value: u16) -> Result<(), Self::Error>;

    fn write_le32(&mut self, bar: u8, offset: u64, value: u32) -> Result<(), Self::Error>;
}

#[derive(Debug, Eq, PartialEq)]
pub enum Error<E> {
    Discovery(crate::Error),
    Register(registers::Error),
    BlockDeviceId,
    MissingDeviceConfig,
    WritableDevice,
    ResetTimeout,
    FeaturePage,
    UnstableConfig,
    Queue(QueueError),
    QueueStatus(u8),
    QueueEnabled(u16),
    QueueReadback,
    Bus(E),
}

pub struct ConfiguredQueue<const SLOTS: usize> {
    pub state: SplitState<SLOTS>,
    pub notification: registers::Write<u16, registers::WriteOnly>,
}

pub struct BlockConfiguration<B> {
    bus: B,
    registers: Registers,
    snapshot_attempts: NonZeroU16,
}

impl<B: BarIo> BlockConfiguration<B> {
    /// Validate the snapshot and offsets before making any bus access.
    pub fn discover(
        config: &[u8],
        bars: [Bar; 6],
        bus: B,
        snapshot_attempts: NonZeroU16,
    ) -> Result<Self, Error<B::Error>> {
        let transport = Transport::discover(config, bars).map_err(Error::Discovery)?;
        // Transitional block device or modern device ID 0x1040 + type 2.
        if !matches!(u16::from_le_bytes([config[2], config[3]]), 0x1001 | 0x1042) {
            return Err(Error::BlockDeviceId);
        }
        let registers = Registers::new(transport).map_err(Error::Register)?;
        let device = registers.device.ok_or(Error::MissingDeviceConfig)?;
        device.read_u64(0).map_err(Error::Register)?;
        Ok(Self {
            bus,
            registers,
            snapshot_attempts,
        })
    }

    pub fn registers(&self) -> Registers {
        self.registers
    }

    /// Borrow the exclusive bus for device operations at validated offsets.
    pub fn bus_mut(&mut self) -> &mut B {
        &mut self.bus
    }

    /// Reset the function and bound acknowledgement polling. On an error
    /// the DMA owner must quarantine any device-visible storage.
    pub fn reset(&mut self, attempts: NonZeroU16) -> Result<(), Error<B::Error>> {
        self.write_status(0)?;
        for _ in 0..attempts.get() {
            if self.read_status()? == 0 {
                return Ok(());
            }
        }
        Err(Error::ResetTimeout)
    }

    /// Configure request queue zero during the initializer's setup callback,
    /// after reset has been acknowledged and FEATURES_OK has been accepted.
    /// The owner supplies initialized DMA storage, retains it on every failure
    /// until reset is acknowledged, and sends no notification before DRIVER_OK.
    pub fn configure_split_queue<const SLOTS: usize>(
        &mut self,
        requested: u16,
        addresses: [u64; 3],
        aperture: Range<u64>,
    ) -> Result<ConfiguredQueue<SLOTS>, Error<B::Error>> {
        const INITIALIZING: u8 = 11;
        const STATUS_BITS: u8 = 0xcf;
        let status = self.read_status()?;
        if status & STATUS_BITS != INITIALIZING {
            return Err(Error::QueueStatus(status));
        }
        let common = self.registers.common;
        let num_queues = self.read16(common.num_queues)?;
        let selection = common.select(0, num_queues).map_err(Error::Register)?;
        let select = selection.write();
        self.write16(select.register, select.value)?;
        let enabled = self.read16(common.queue_enable)?;
        if enabled != 0 {
            return Err(Error::QueueEnabled(enabled));
        }

        let advertised = self.read16(common.queue_size)?;
        let queue = SplitQueue::new(advertised, requested)
            .map_err(|error| Error::Queue(QueueError::Block(error)))?;
        let state = SplitState::new(queue, addresses, aperture).map_err(Error::Queue)?;
        let initial_notify = self.read16(common.queue_notify_off)?;
        self.registers
            .notify(selection, initial_notify)
            .map_err(Error::Register)?;

        self.write16(common.queue_size, requested)?;
        if self.read16(common.queue_size)? != requested {
            return Err(Error::QueueReadback);
        }
        let regions = [common.queue_desc, common.queue_driver, common.queue_device];
        for (pair, address) in regions.into_iter().zip(addresses) {
            self.write32(pair.low, address as u32)?;
            self.write32(pair.high, (address >> 32) as u32)?;
        }
        for (pair, address) in regions.into_iter().zip(addresses) {
            let low = self.read32(pair.low)?;
            let high = self.read32(pair.high)?;
            if u64::from(low) | (u64::from(high) << 32) != address {
                return Err(Error::QueueReadback);
            }
        }
        let queue_notify_off = self.read16(common.queue_notify_off)?;
        let notification = self
            .registers
            .notify(selection, queue_notify_off)
            .map_err(Error::Register)?;
        let status = self.read_status()?;
        if status & STATUS_BITS != INITIALIZING {
            return Err(Error::QueueStatus(status));
        }
        self.write16(common.queue_enable, 1)?;
        if self.read16(common.queue_enable)? != 1 {
            return Err(Error::QueueReadback);
        }
        Ok(ConfiguredQueue {
            state,
            notification,
        })
    }

    fn read16<A>(&mut self, register: registers::Register<u16, A>) -> Result<u16, Error<B::Error>> {
        self.bus
            .read_le16(register.bar(), register.offset())
            .map_err(Error::Bus)
    }

    fn write16(
        &mut self,
        register: registers::Register<u16, registers::ReadWrite>,
        value: u16,
    ) -> Result<(), Error<B::Error>> {
        self.bus
            .write_le16(register.bar(), register.offset(), value)
            .map_err(Error::Bus)
    }

    fn read32<A>(&mut self, register: registers::Register<u32, A>) -> Result<u32, Error<B::Error>> {
        self.bus
            .read_le32(register.bar(), register.offset())
            .map_err(Error::Bus)
    }

    fn write32(
        &mut self,
        register: registers::Register<u32, registers::ReadWrite>,
        value: u32,
    ) -> Result<(), Error<B::Error>> {
        self.bus
            .write_le32(register.bar(), register.offset(), value)
            .map_err(Error::Bus)
    }
}

impl<B: BarIo> ConfigurationIo for BlockConfiguration<B> {
    type Error = Error<B::Error>;

    fn read_status(&mut self) -> Result<u8, Self::Error> {
        let register = self.registers.common.device_status;
        self.bus
            .read_u8(register.bar(), register.offset())
            .map_err(Error::Bus)
    }

    fn write_status(&mut self, status: u8) -> Result<(), Self::Error> {
        let register = self.registers.common.device_status;
        self.bus
            .write_u8(register.bar(), register.offset(), status)
            .map_err(Error::Bus)
    }

    fn read_device_features(&mut self, page: u32) -> Result<u32, Self::Error> {
        if page > 1 {
            return Err(Error::FeaturePage);
        }
        let selector = self.registers.common.device_feature_select;
        let register = self.registers.common.device_feature;
        self.bus
            .write_le32(selector.bar(), selector.offset(), page)
            .map_err(Error::Bus)?;
        self.bus
            .read_le32(register.bar(), register.offset())
            .map_err(Error::Bus)
    }

    fn write_driver_features(&mut self, page: u32, bits: u32) -> Result<(), Self::Error> {
        if page > 1 {
            return Err(Error::FeaturePage);
        }
        let selector = self.registers.common.driver_feature_select;
        let register = self.registers.common.driver_feature;
        self.bus
            .write_le32(selector.bar(), selector.offset(), page)
            .map_err(Error::Bus)?;
        self.bus
            .write_le32(register.bar(), register.offset(), bits)
            .map_err(Error::Bus)
    }

    fn read_block_snapshot(&mut self, features: Features) -> Result<BlockSnapshot, Self::Error> {
        let device = self.registers.device.ok_or(Error::MissingDeviceConfig)?;
        let generation = self.registers.common.config_generation;
        let capacity = device.read_u64(0).map_err(Error::Register)?;
        let length = features
            .has_segment_size()
            .then(|| device.read_u32(8))
            .transpose()
            .map_err(Error::Register)?;
        let count = features
            .has_segment_count()
            .then(|| device.read_u32(12))
            .transpose()
            .map_err(Error::Register)?;
        let block = features
            .has_block_size()
            .then(|| device.read_u32(20))
            .transpose()
            .map_err(Error::Register)?;
        let bus = &mut self.bus;
        for _ in 0..self.snapshot_attempts.get() {
            let before = bus
                .read_u8(generation.bar(), generation.offset())
                .map_err(Error::Bus)?;
            let mut read = |register: registers::Register<u32, registers::ReadOnly>| {
                bus.read_le32(register.bar(), register.offset())
                    .map_err(Error::Bus)
            };
            let low = read(capacity.low)?;
            let high = read(capacity.high)?;
            let snapshot = BlockSnapshot {
                capacity_sectors: u64::from(low) | (u64::from(high) << 32),
                segment_size: length.map(&mut read).transpose()?,
                segment_count: count.map(&mut read).transpose()?,
                block_size: block.map(&mut read).transpose()?,
            };
            let after = bus
                .read_u8(generation.bar(), generation.offset())
                .map_err(Error::Bus)?;
            if before == after {
                return Ok(snapshot);
            }
        }
        Err(Error::UnstableConfig)
    }
}
