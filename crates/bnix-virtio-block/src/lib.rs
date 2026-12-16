#![no_std]
#![forbid(unsafe_code)]

//! Portable modern VirtIO block requests and split-queue layouts.

use core::ops::Range;

pub mod init;
pub mod queue;

const SECTOR_BYTES: u64 = 512;
const MAX_REQUEST_BYTES: u64 = 128 * 1024;
const HEADER_BYTES: u32 = 16;
const STATUS_BYTES: u32 = 1;
const DESC_NEXT: u16 = 1;
const DESC_WRITE: u16 = 2;
pub const STATUS_PENDING: u8 = 0xff;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    BlockSize,
    Capacity,
    ReadRange,
    WriteRange,
    TransferSize,
    QueueSize,
    DescriptorIndex,
    DmaAddress,
    DmaOverlap,
    CompletionLength,
    Io,
    Unsupported,
    Status,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BlockConfig {
    capacity_sectors: u64,
    sectors_per_block: u64,
    max_transfer_bytes: u64,
}

impl BlockConfig {
    /// Capacity uses VirtIO's 512-byte units. The block size and optional
    /// negotiated per-segment size limit come from a stable config snapshot.
    pub fn new(
        capacity_sectors: u64,
        block_bytes: u32,
        segment_limit: Option<u32>,
    ) -> Result<Self, Error> {
        if !(512..=4096).contains(&block_bytes) || !block_bytes.is_power_of_two() {
            return Err(Error::BlockSize);
        }
        let sectors_per_block = u64::from(block_bytes) / SECTOR_BYTES;
        if capacity_sectors == 0 || !capacity_sectors.is_multiple_of(sectors_per_block) {
            return Err(Error::Capacity);
        }
        let max_transfer_bytes =
            MAX_REQUEST_BYTES.min(u64::from(segment_limit.unwrap_or(u32::MAX)));
        if max_transfer_bytes < u64::from(block_bytes) {
            return Err(Error::TransferSize);
        }
        Ok(Self {
            capacity_sectors,
            sectors_per_block,
            max_transfer_bytes,
        })
    }

    pub fn block_count(self) -> u64 {
        self.capacity_sectors / self.sectors_per_block
    }

    /// Prepare one read into one contiguous data segment.
    pub fn read(self, lbas: Range<u64>) -> Result<Read, Error> {
        let (sector, bytes) = self.transfer(lbas, Error::ReadRange)?;
        Ok(Read { sector, bytes })
    }

    fn transfer(self, lbas: Range<u64>, range_error: Error) -> Result<(u64, u32), Error> {
        if lbas.start >= lbas.end || lbas.end > self.block_count() {
            return Err(range_error);
        }
        let blocks = lbas.end - lbas.start;
        let bytes = blocks
            .checked_mul(self.sectors_per_block * SECTOR_BYTES)
            .filter(|&bytes| bytes <= self.max_transfer_bytes)
            .ok_or(Error::TransferSize)?;
        Ok((lbas.start * self.sectors_per_block, bytes as u32))
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Read {
    sector: u64,
    bytes: u32,
}

impl Read {
    pub fn bytes(self) -> u32 {
        self.bytes
    }

    /// VirtIO block type zero and the reserved field both encode as zero.
    pub fn header(self) -> [u8; HEADER_BYTES as usize] {
        let mut header = [0; HEADER_BYTES as usize];
        header[8..].copy_from_slice(&self.sector.to_le_bytes());
        header
    }

    /// Prepare descriptors for the readable header, writable data and
    /// writable status byte. The device must be unable to modify the header.
    /// The caller owns the mappings and keeps all three buffers live.
    pub fn descriptors(
        self,
        queue: SplitQueue,
        indices: [u16; 3],
        addresses: [u64; 3],
        aperture: Range<u64>,
    ) -> Result<[[u8; 16]; 3], Error> {
        self.prepare(queue, indices, addresses, aperture)
            .map(|(encoded, _)| encoded)
    }

    fn prepare(
        self,
        queue: SplitQueue,
        indices: [u16; 3],
        addresses: [u64; 3],
        aperture: Range<u64>,
    ) -> Result<([[u8; 16]; 3], DmaRegions), Error> {
        data_chain(queue, indices, addresses, self.bytes, DESC_WRITE, aperture)
    }
    /// Validate a completion already matched with this request's head.
    /// Caller must acquire the device writes before reading status or data.
    pub fn complete(self, used_bytes: u32, status: u8) -> Result<(), Error> {
        complete_status(self.bytes + STATUS_BYTES, used_bytes, status)
    }
}

/// A checked WRITE request for a negotiated writable device.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Write {
    sector: u64,
    bytes: u32,
}

impl Write {
    pub fn bytes(self) -> u32 {
        self.bytes
    }

    /// VirtIO 1.2 section 5.2.6 assigns type 1 to VIRTIO_BLK_T_OUT.
    pub fn header(self) -> [u8; HEADER_BYTES as usize] {
        let mut header = [0; HEADER_BYTES as usize];
        header[..4].copy_from_slice(&1_u32.to_le_bytes());
        header[8..].copy_from_slice(&self.sector.to_le_bytes());
        header
    }

    fn prepare(
        self,
        queue: SplitQueue,
        indices: [u16; 3],
        addresses: [u64; 3],
        aperture: Range<u64>,
    ) -> Result<([[u8; 16]; 3], DmaRegions), Error> {
        data_chain(queue, indices, addresses, self.bytes, 0, aperture)
    }
}

fn data_chain(
    queue: SplitQueue,
    indices: [u16; 3],
    addresses: [u64; 3],
    bytes: u32,
    data_flags: u16,
    aperture: Range<u64>,
) -> Result<([[u8; 16]; 3], DmaRegions), Error> {
    validate_indices(queue.entries, indices)?;
    let lengths = [HEADER_BYTES, bytes, STATUS_BYTES];
    let regions = validate_regions(addresses, lengths, [1, 1, 1], aperture)?;
    Ok((
        [
            descriptor(addresses[0], lengths[0], DESC_NEXT, indices[1]),
            descriptor(addresses[1], lengths[1], DESC_NEXT | data_flags, indices[2]),
            descriptor(addresses[2], lengths[2], DESC_WRITE, 0),
        ],
        regions,
    ))
}
/// A payload-free FLUSH request authorized by completed feature negotiation.
/// The transport binds this capability to its initialized device.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Flush(());

impl Flush {
    /// Prepare a payload-bearing write after negotiating a writable device
    /// with the FLUSH feature. The transport owns authorization and ordering.
    pub fn write(self, block: BlockConfig, lbas: Range<u64>) -> Result<Write, Error> {
        let (sector, bytes) = block.transfer(lbas, Error::WriteRange)?;
        Ok(Write { sector, bytes })
    }

    /// VirtIO 1.2 section 5.2.6 assigns type 4 to VIRTIO_BLK_T_FLUSH.
    /// Both reserved and sector fields are zero.
    pub fn header(self) -> [u8; HEADER_BYTES as usize] {
        let mut header = [0; HEADER_BYTES as usize];
        header[..4].copy_from_slice(&4_u32.to_le_bytes());
        header
    }

    /// Prepare only a device-readable header and a device-writable status.
    pub fn descriptors(
        self,
        queue: SplitQueue,
        indices: [u16; 2],
        addresses: [u64; 2],
        aperture: Range<u64>,
    ) -> Result<[[u8; 16]; 2], Error> {
        self.prepare(queue, indices, addresses, aperture)
            .map(|(encoded, _)| encoded)
    }

    fn prepare(
        self,
        queue: SplitQueue,
        indices: [u16; 2],
        addresses: [u64; 2],
        aperture: Range<u64>,
    ) -> Result<([[u8; 16]; 2], DmaRegions), Error> {
        validate_indices(queue.entries, indices)?;
        let regions = validate_regions(addresses, [HEADER_BYTES, STATUS_BYTES], [1, 1], aperture)?;
        Ok((
            [
                descriptor(addresses[0], HEADER_BYTES, DESC_NEXT, indices[1]),
                descriptor(addresses[1], STATUS_BYTES, DESC_WRITE, 0),
            ],
            regions,
        ))
    }

    /// Verify the device wrote exactly one status byte after acquiring it.
    pub fn complete(self, used_bytes: u32, status: u8) -> Result<(), Error> {
        complete_status(STATUS_BYTES, used_bytes, status)
    }
}

fn complete_status(expected: u32, used_bytes: u32, status: u8) -> Result<(), Error> {
    if !(STATUS_BYTES..=expected).contains(&used_bytes) {
        return Err(Error::CompletionLength);
    }
    match status {
        0 if used_bytes == expected => Ok(()),
        0 => Err(Error::CompletionLength),
        1 => Err(Error::Io),
        2 => Err(Error::Unsupported),
        _ => Err(Error::Status),
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SplitQueue {
    entries: u16,
}

impl SplitQueue {
    /// Modern split rings, with space reserved for both event fields.
    pub fn new(device_max: u16, entries: u16) -> Result<Self, Error> {
        if !(4..=32768).contains(&entries) || !entries.is_power_of_two() || entries > device_max {
            return Err(Error::QueueSize);
        }
        Ok(Self { entries })
    }

    pub fn entries(self) -> u16 {
        self.entries
    }

    /// Descriptor table, available ring, and used ring byte sizes.
    pub fn region_bytes(self) -> [u32; 3] {
        let n = u32::from(self.entries);
        [16 * n, 6 + 2 * n, 6 + 8 * n]
    }

    /// Check queue ring addresses within a caller-provided DMA aperture.
    /// This checks only arithmetic and layout, not mapping or ownership.
    pub fn validate_regions(self, addresses: [u64; 3], aperture: Range<u64>) -> Result<(), Error> {
        self.regions(addresses, aperture).map(|_| ())
    }

    fn regions(self, addresses: [u64; 3], aperture: Range<u64>) -> Result<DmaRegions, Error> {
        validate_regions(addresses, self.region_bytes(), [16, 2, 4], aperture)
    }
}

fn validate_indices<const N: usize>(entries: u16, indices: [u16; N]) -> Result<(), Error> {
    for (index, &descriptor) in indices.iter().enumerate() {
        if descriptor >= entries || indices[..index].contains(&descriptor) {
            return Err(Error::DescriptorIndex);
        }
    }
    Ok(())
}
#[derive(Clone, Copy)]
struct DmaRegions([Option<DmaSpan>; 3]);

#[derive(Clone, Copy)]
struct DmaSpan {
    start: u64,
    end: u64,
}

impl DmaSpan {
    fn overlaps(self, other: Self) -> bool {
        self.start < other.end && other.start < self.end
    }
}

impl DmaRegions {
    fn overlaps(self, other: Self) -> bool {
        self.0
            .iter()
            .flatten()
            .any(|span| other.0.iter().flatten().any(|&other| span.overlaps(other)))
    }
}

fn validate_regions<const N: usize>(
    addresses: [u64; N],
    lengths: [u32; N],
    alignments: [u64; N],
    aperture: Range<u64>,
) -> Result<DmaRegions, Error> {
    let mut spans = [None; 3];
    for index in 0..N {
        let start = addresses[index];
        if start < aperture.start || !start.is_multiple_of(alignments[index]) {
            return Err(Error::DmaAddress);
        }
        let end = start
            .checked_add(u64::from(lengths[index]))
            .filter(|&end| end <= aperture.end)
            .ok_or(Error::DmaAddress)?;
        let span = DmaSpan { start, end };
        if spans[..index]
            .iter()
            .flatten()
            .any(|&prior| span.overlaps(prior))
        {
            return Err(Error::DmaOverlap);
        }
        spans[index] = Some(span);
    }
    Ok(DmaRegions(spans))
}
fn descriptor(address: u64, len: u32, flags: u16, next: u16) -> [u8; 16] {
    let mut bytes = [0; 16];
    bytes[..8].copy_from_slice(&address.to_le_bytes());
    bytes[8..12].copy_from_slice(&len.to_le_bytes());
    bytes[12..14].copy_from_slice(&flags.to_le_bytes());
    bytes[14..].copy_from_slice(&next.to_le_bytes());
    bytes
}

#[cfg(test)]
mod tests;
