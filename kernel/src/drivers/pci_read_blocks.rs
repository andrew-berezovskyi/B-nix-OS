//! Bounded native block and GPT views over the temporary VirtIO queue.

use alloc::vec::Vec;
use bnix_gpt::{
    Geometry,
    block::{self, BlockDevice, Discovered, DiscoveryError},
};
use bnix_virtio_pci::read::{Error as ReadError, Reader};
use core::ops::Range;

use super::{BYTES, ReadBus};

pub(super) const GPT_ARRAY_BYTES: usize = 128 * 128;

pub(crate) struct NativeBlocks<'borrow, 'configuration, 'dma> {
    reader: &'borrow mut Reader<'configuration, ReadBus<'dma>>,
    geometry: Geometry,
    reads: u64,
    attempt: Option<&'borrow dyn Fn(u64)>,
    read_attempts: u64,
}

impl<'borrow, 'configuration, 'dma> NativeBlocks<'borrow, 'configuration, 'dma> {
    pub(super) fn new(
        reader: &'borrow mut Reader<'configuration, ReadBus<'dma>>,
        expected_blocks: u64,
    ) -> Result<Self, &'static str> {
        let config = reader.block_config();
        let first_block = config
            .read(0..1)
            .map_err(|_| "fixture block size unavailable")?;
        let geometry =
            fixture_geometry(first_block.bytes(), config.block_count(), expected_blocks)?;
        Ok(Self {
            reader,
            geometry,
            reads: 0,
            attempt: None,
            read_attempts: 0,
        })
    }

    /// Observe each absolute sector immediately before attempting queue I/O.
    pub(super) fn trace_attempts(&mut self, observe: &'borrow dyn Fn(u64)) {
        self.attempt = Some(observe);
    }

    #[cfg(feature = "vm-test")]
    pub(super) fn reads(&self) -> u64 {
        self.reads
    }

    /// Count the attempts even if a request fails before completion.
    #[cfg(feature = "vm-test")]
    pub(super) fn read_attempts(&self) -> u64 {
        self.read_attempts
    }
}

impl BlockDevice for NativeBlocks<'_, '_, '_> {
    type Error = ReadError<&'static str>;

    fn geometry(&self) -> Geometry {
        self.geometry
    }

    fn read_blocks(&mut self, lbas: Range<u64>, data: &mut [u8]) -> Result<usize, Self::Error> {
        read_batch(self.geometry, lbas, data, |lba, sector| {
            self.read_attempts += 1;
            if let Some(observe) = self.attempt {
                observe(lba);
            }
            let actual = self.reader.read(lba..lba + 1, sector)?;
            if actual == BYTES {
                self.reads += 1;
            }
            Ok(actual)
        })
    }
}

pub(super) fn fixture_geometry(
    block_bytes: u32,
    block_count: u64,
    expected_blocks: u64,
) -> Result<Geometry, &'static str> {
    let geometry =
        Geometry::new(block_bytes, block_count).map_err(|_| "invalid fixture geometry")?;
    if geometry.block_count() != expected_blocks || geometry.block_bytes() as usize != BYTES {
        return Err("unexpected fixture geometry");
    }
    Ok(geometry)
}

pub(super) fn read_batch(
    geometry: Geometry,
    lbas: Range<u64>,
    data: &mut [u8],
    mut read_sector: impl FnMut(u64, &mut [u8]) -> Result<usize, ReadError<&'static str>>,
) -> Result<usize, ReadError<&'static str>> {
    let sectors = lbas.end.saturating_sub(lbas.start);
    if sectors == 0
        || lbas.end > geometry.block_count()
        || sectors > (GPT_ARRAY_BYTES / BYTES) as u64
        || data.len() != sectors as usize * BYTES
    {
        return Err(ReadError::BufferLength);
    }
    for (lba, sector) in lbas.zip(data.chunks_exact_mut(BYTES)) {
        if read_sector(lba, sector)? != BYTES {
            return Err(ReadError::BufferLength);
        }
    }
    Ok(data.len())
}
pub(super) struct GptScratch {
    header: [u8; BYTES],
    primary: Vec<u8>,
    backup: Vec<u8>,
}

impl GptScratch {
    pub(super) fn new() -> Result<Self, &'static str> {
        Ok(Self {
            header: [0; BYTES],
            primary: array_buffer()?,
            backup: array_buffer()?,
        })
    }

    pub(super) fn discover(
        &mut self,
        device: &mut impl BlockDevice<Error = ReadError<&'static str>>,
    ) -> Result<Discovered<'_, ReadError<&'static str>>, DiscoveryError<ReadError<&'static str>>>
    {
        block::discover(
            device,
            &mut self.header,
            &mut self.primary,
            &mut self.backup,
        )
    }
}

fn array_buffer() -> Result<Vec<u8>, &'static str> {
    let mut buffer = Vec::new();
    buffer
        .try_reserve_exact(GPT_ARRAY_BYTES)
        .map_err(|_| "GPT scratch allocation failed")?;
    buffer.resize(GPT_ARRAY_BYTES, 0);
    Ok(buffer)
}
