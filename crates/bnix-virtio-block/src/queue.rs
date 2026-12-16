//! Software-owned bookkeeping for direct split-ring requests.

use core::ops::Range;

use super::{DmaRegions, Error, Flush, Read, STATUS_BYTES, SplitQueue, Write, complete_status};

// Reserve room for the longest implemented direct chain in each lane.
const LANE_DESCRIPTORS: usize = 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueueError {
    Slots,
    Full,
    Empty,
    UsedIndex,
    UsedHead,
    Block(Error),
    ResetRequired,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Submission<const N: usize = LANE_DESCRIPTORS> {
    pub descriptors: [u16; N],
    pub encoded: [[u8; 16]; N],
    pub available_slot: u16,
    pub next_available_index: u16,
}

/// One device-owned used ring element after an acquire operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Used {
    pub head: u32,
    pub written: u32,
}

impl Used {
    pub fn from_le_bytes(entry: [u8; 8]) -> Self {
        Self {
            head: u32::from_le_bytes(entry[..4].try_into().unwrap()),
            written: u32::from_le_bytes(entry[4..].try_into().unwrap()),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Completion {
    pub head: u16,
    pub result: Result<(), Error>,
}

#[derive(Clone, Copy)]
struct Active {
    completion_bytes: u32,
    dma: DmaRegions,
}

/// Exclusive software state for one fresh split queue. The driver must
/// serialize access, submit prepared descriptors in returned ring order,
/// and use the transport's acquire/release operations around DMA rings.
/// Numerical checks cover one queue in one DMA address domain. The DMA owner
/// must exclude backing-memory aliases and overlaps with other queues.
/// A device reset must finish before discarding poisoned state, reclaiming
/// device-visible memory, or starting a new tracker.
pub struct SplitState<const SLOTS: usize> {
    queue: SplitQueue,
    aperture: Range<u64>,
    reserved: DmaRegions,
    active: [Option<Active>; SLOTS],
    available_index: u16,
    used_index: u16,
    in_flight: u16,
    poisoned: bool,
}

impl<const SLOTS: usize> SplitState<SLOTS> {
    pub fn new(
        queue: SplitQueue,
        ring_addresses: [u64; 3],
        aperture: Range<u64>,
    ) -> Result<Self, QueueError> {
        if SLOTS == 0 || SLOTS > usize::from(queue.entries()) / LANE_DESCRIPTORS {
            return Err(QueueError::Slots);
        }
        let reserved = queue
            .regions(ring_addresses, aperture.clone())
            .map_err(QueueError::Block)?;
        Ok(Self {
            queue,
            aperture,
            reserved,
            active: [None; SLOTS],
            available_index: 0,
            used_index: 0,
            in_flight: 0,
            poisoned: false,
        })
    }

    /// Assign a disjoint direct chain. The driver supplies validated DMA
    /// storage before starting submission and publishes only complete chains.
    pub fn submit(&mut self, read: Read, addresses: [u64; 3]) -> Result<Submission, QueueError> {
        let (lane, head) = self.free_lane()?;
        let descriptors = [head, head + 1, head + 2];
        let (encoded, dma) = read
            .prepare(self.queue, descriptors, addresses, self.aperture.clone())
            .map_err(QueueError::Block)?;
        self.reserve(lane, descriptors, encoded, dma, read.bytes() + STATUS_BYTES)
    }

    /// Reserve one WRITE chain. Only the status buffer is device-writable.
    pub fn submit_write(
        &mut self,
        write: Write,
        addresses: [u64; 3],
    ) -> Result<Submission, QueueError> {
        let (lane, head) = self.free_lane()?;
        let descriptors = [head, head + 1, head + 2];
        let (encoded, dma) = write
            .prepare(self.queue, descriptors, addresses, self.aperture.clone())
            .map_err(QueueError::Block)?;
        self.reserve(lane, descriptors, encoded, dma, STATUS_BYTES)
    }
    /// Reserve a FLUSH header and status in a direct two-descriptor chain.
    /// The transport must serialize FLUSH after all writes it covers complete.
    pub fn submit_flush(
        &mut self,
        flush: Flush,
        addresses: [u64; 2],
    ) -> Result<Submission<2>, QueueError> {
        let (lane, head) = self.free_lane()?;
        let descriptors = [head, head + 1];
        let (encoded, dma) = flush
            .prepare(self.queue, descriptors, addresses, self.aperture.clone())
            .map_err(QueueError::Block)?;
        self.reserve(lane, descriptors, encoded, dma, STATUS_BYTES)
    }

    fn free_lane(&self) -> Result<(usize, u16), QueueError> {
        if self.poisoned {
            return Err(QueueError::ResetRequired);
        }
        let lane = self
            .active
            .iter()
            .position(Option::is_none)
            .ok_or(QueueError::Full)?;
        Ok((lane, (lane * LANE_DESCRIPTORS) as u16))
    }

    fn reserve<const N: usize>(
        &mut self,
        lane: usize,
        descriptors: [u16; N],
        encoded: [[u8; 16]; N],
        dma: DmaRegions,
        completion_bytes: u32,
    ) -> Result<Submission<N>, QueueError> {
        if dma.overlaps(self.reserved)
            || self
                .active
                .iter()
                .flatten()
                .any(|active| dma.overlaps(active.dma))
        {
            return Err(QueueError::Block(Error::DmaOverlap));
        }
        self.active[lane] = Some(Active {
            completion_bytes,
            dma,
        });
        let available_slot = self.ring_slot(self.available_index);
        self.available_index = self.available_index.wrapping_add(1);
        self.in_flight += 1;
        Ok(Submission {
            descriptors,
            encoded,
            available_slot,
            next_available_index: self.available_index,
        })
    }

    /// Compute the next used slot after acquiring one observed device index.
    pub fn next_used_slot(&mut self, device_index: u16) -> Result<u16, QueueError> {
        if self.poisoned {
            return Err(QueueError::ResetRequired);
        }
        let pending = device_index.wrapping_sub(self.used_index);
        if pending == 0 {
            return Err(QueueError::Empty);
        }
        if pending > self.in_flight {
            return self.poison(QueueError::UsedIndex);
        }
        Ok(self.ring_slot(self.used_index))
    }

    /// Complete the entry from the next used slot with that chain's acquired
    /// status fetched only after its head is validated. A malformed completion
    /// preserves all reservations and requires reset. A valid completion
    /// releases its chain, including a completion that reports an I/O error.
    pub fn complete(
        &mut self,
        device_index: u16,
        used: Used,
        status: impl FnOnce(u16) -> u8,
    ) -> Result<Completion, QueueError> {
        self.next_used_slot(device_index)?;
        let lane = (used.head / LANE_DESCRIPTORS as u32) as usize;
        let active = self.active.get(lane).copied().flatten();
        let Some(active) = active.filter(|_| used.head.is_multiple_of(LANE_DESCRIPTORS as u32))
        else {
            return self.poison(QueueError::UsedHead);
        };
        let result = complete_status(
            active.completion_bytes,
            used.written,
            status(used.head as u16),
        );
        if let Err(error @ (Error::CompletionLength | Error::Status)) = result {
            return self.poison(QueueError::Block(error));
        }
        self.active[lane] = None;
        self.in_flight -= 1;
        self.used_index = self.used_index.wrapping_add(1);
        Ok(Completion {
            head: used.head as u16,
            result,
        })
    }

    fn ring_slot(&self, index: u16) -> u16 {
        index & (self.queue.entries() - 1)
    }

    fn poison<T>(&mut self, error: QueueError) -> Result<T, QueueError> {
        self.poisoned = true;
        Err(error)
    }
}
