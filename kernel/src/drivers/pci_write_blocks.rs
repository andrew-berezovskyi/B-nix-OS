//! Bounded writable sectors through the isolated VirtIO queue.

use super::{
    BYTES, RESET_ATTEMPTS, ReadBus,
    blocks::{fixture_geometry, read_batch},
    serial,
};
use bnix_gpt::{Geometry, block::BlockDevice};
use bnix_virtio_pci::{
    block::BlockConfiguration,
    read::{Error as ReadError, Writer},
};
use core::{num::NonZeroU16, ops::Range};

type DeviceError = ReadError<&'static str>;
pub(super) struct WritableDisk<'configuration, 'dma> {
    writer: Writer<'configuration, ReadBus<'dma>>,
    geometry: Geometry,
}

impl<'configuration, 'dma> WritableDisk<'configuration, 'dma> {
    pub(super) fn new(
        adapter: &'configuration mut BlockConfiguration<ReadBus<'dma>>,
        expected_blocks: u64,
    ) -> Result<Self, &'static str> {
        let layout = adapter.bus_mut().queue.layout();
        let polls = NonZeroU16::MAX;
        let writer = Writer::start(adapter, layout, RESET_ATTEMPTS, polls).map_err(|error| {
            serial::line(format_args!("Root publication initialization: {error:?}"));
            "writable root fixture refused"
        })?;
        let config = writer.block_config();
        let block = config
            .read(0..1)
            .map_err(|_| "root fixture block size unavailable")?;
        let geometry = fixture_geometry(block.bytes(), config.block_count(), expected_blocks)?;
        Ok(Self { writer, geometry })
    }

    pub(super) fn write_sector(&mut self, lba: u64, sector: &[u8]) -> Result<usize, DeviceError> {
        if lba >= self.geometry.block_count() || sector.len() != BYTES {
            return Err(ReadError::BufferLength);
        }
        self.writer.write_volatile(lba..lba + 1, sector)
    }

    pub(super) fn flush(&mut self) -> Result<(), DeviceError> {
        self.writer.flush()
    }
}

impl BlockDevice for WritableDisk<'_, '_> {
    type Error = DeviceError;

    fn geometry(&self) -> Geometry {
        self.geometry
    }

    fn read_blocks(&mut self, lbas: Range<u64>, data: &mut [u8]) -> Result<usize, Self::Error> {
        read_batch(self.geometry, lbas, data, |lba, sector| {
            self.writer.read(lba..lba + 1, sector)
        })
    }
}
