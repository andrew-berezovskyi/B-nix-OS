//! A bounded, read-only block view of one inclusive GPT partition.

use super::{BlockDevice, TransferError, read_exact};
use crate::{Geometry, Partition};
use core::ops::Range;

#[derive(Debug, Eq, PartialEq)]
pub enum Error<E> {
    PartitionRange,
    ReadRange,
    GeometryChanged,
    BufferLength,
    Transfer(TransferError<E>),
}

/// The caller supplies a partition from the same stable device snapshot.
/// This wrapper keeps the partition extent private and exposes only reads.
pub struct PartitionDevice<'a, D> {
    parent: &'a mut D,
    parent_geometry: Geometry,
    geometry: Geometry,
    first_lba: u64,
}

impl<'a, D: BlockDevice> PartitionDevice<'a, D> {
    pub fn new(parent: &'a mut D, partition: Partition) -> Result<Self, Error<D::Error>> {
        let parent_geometry = parent.geometry();
        if partition.first_lba > partition.last_lba
            || partition.last_lba >= parent_geometry.block_count()
        {
            return Err(Error::PartitionRange);
        }
        let geometry = Geometry {
            block_bytes: parent_geometry.block_bytes(),
            // last_lba is strictly less than a representable parent capacity.
            block_count: partition.last_lba - partition.first_lba + 1,
        };
        Ok(Self {
            parent,
            parent_geometry,
            geometry,
            first_lba: partition.first_lba,
        })
    }
}

impl<D: BlockDevice> BlockDevice for PartitionDevice<'_, D> {
    type Error = Error<D::Error>;

    fn geometry(&self) -> Geometry {
        self.geometry
    }

    fn read_blocks(&mut self, lbas: Range<u64>, bytes: &mut [u8]) -> Result<usize, Self::Error> {
        if lbas.start >= lbas.end || lbas.end > self.geometry.block_count() {
            return Err(Error::ReadRange);
        }
        let expected = (lbas.end - lbas.start)
            .checked_mul(u64::from(self.geometry.block_bytes()))
            .and_then(|length| usize::try_from(length).ok());
        if expected != Some(bytes.len()) {
            return Err(Error::BufferLength);
        }
        if self.parent.geometry() != self.parent_geometry {
            return Err(Error::GeometryChanged);
        }
        // The constructor and relative capacity check bound translated.end
        // by the representable exclusive parent capacity, even at u64::MAX.
        let translated = self.first_lba + lbas.start..self.first_lba + lbas.end;
        read_exact(self.parent, translated, bytes).map_err(Error::Transfer)?;
        Ok(bytes.len())
    }
}
