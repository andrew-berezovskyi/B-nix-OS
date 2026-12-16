//! Byte-snapshot to modern VirtIO block initialization adapter.

use core::num::NonZeroU16;

use bnix_virtio_block::init::{BlockSnapshot, ConfigurationIo, Features};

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

    fn read_le32(&mut self, bar: u8, offset: u64) -> Result<u32, Self::Error>;

    fn write_u8(&mut self, bar: u8, offset: u64, value: u8) -> Result<(), Self::Error>;

    fn write_le32(&mut self, bar: u8, offset: u64, value: u32) -> Result<(), Self::Error>;
}

#[derive(Debug, Eq, PartialEq)]
pub enum Error<E> {
    Discovery(crate::Error),
    Register(registers::Error),
    BlockDeviceId,
    MissingDeviceConfig,
    FeaturePage,
    UnstableConfig,
    Bus(E),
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

    /// Give the queue setup owner access to the bus within the same exclusive
    /// device transaction. The caller uses only validated register locations.
    pub fn bus_mut(&mut self) -> &mut B {
        &mut self.bus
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
