//! One fixed, disjoint DMA32 layout for disposable VirtIO block requests.

use bnix_memory::FRAME_BYTES;
#[cfg(feature = "vm-test")]
use bnix_virtio_pci::read::FlushLayout;
#[cfg(any(feature = "vm-test", feature = "storage-write-service"))]
use bnix_virtio_pci::read::{FlushBus, FlushWaitResult, FlushWaitTrace, WriteBus};
use bnix_virtio_pci::read::{Layout, RequestBus, Submission};
use core::sync::atomic::{Ordering, fence};

use super::{DmaFrame, ReadBus};

pub(super) const QUEUE_SIZE: u16 = 8;
pub(super) const BYTES: usize = 512;
const DESCRIPTORS: u16 = 0x000;
const AVAILABLE: u16 = 0x080;
const USED: u16 = 0x0a0;
const HEADER: u16 = 0x100;
const STATUS: u16 = 0x110;
const DATA: u16 = 0x200;
const NO_INTERRUPT: u16 = 1;

pub(super) struct RequestQueue<'a> {
    dma: &'a mut DmaFrame,
}

impl<'a> RequestQueue<'a> {
    pub(super) fn new(dma: &'a mut DmaFrame) -> Result<Self, &'static str> {
        // The owned zeroed DMA frame is not visible to the endpoint yet.
        dma.write_le16(AVAILABLE, NO_INTERRUPT)
            .map_err(|_| "invalid available ring flags")?;
        Ok(Self { dma })
    }

    fn physical(&self, offset: u16) -> u64 {
        self.dma.physical_page() + u64::from(offset)
    }

    pub(super) fn layout(&self) -> Layout {
        let base = self.dma.physical_page();
        Layout {
            queue_size: QUEUE_SIZE,
            ring_addresses: [DESCRIPTORS, AVAILABLE, USED].map(|offset| self.physical(offset)),
            request_addresses: [HEADER, DATA, STATUS].map(|offset| self.physical(offset)),
            aperture: base..base + FRAME_BYTES,
        }
    }

    #[cfg(feature = "vm-test")]
    pub(super) fn flush_layout(&self) -> FlushLayout {
        let Layout {
            queue_size,
            ring_addresses,
            request_addresses: [header, _, status],
            aperture,
        } = self.layout();
        FlushLayout {
            queue_size,
            ring_addresses,
            request_addresses: [header, status],
            aperture,
        }
    }

    fn publish<const N: usize>(
        &mut self,
        submission: &Submission<N>,
        header_address: u64,
        header: [u8; 16],
        status_address: u64,
        pending_status: u8,
    ) -> Result<(), &'static str> {
        let head = submission
            .descriptors
            .first()
            .copied()
            .ok_or("empty DMA chain")?;
        if header_address != self.physical(HEADER)
            || status_address != self.physical(STATUS)
            || submission.available_slot >= QUEUE_SIZE
            || submission
                .descriptors
                .iter()
                .any(|&index| index >= QUEUE_SIZE)
        {
            return Err("submission exceeds owned DMA layout");
        }

        self.dma
            .write_bytes(HEADER, &header)
            .map_err(|_| "DMA request header")?;
        self.dma
            .write_u8(STATUS, pending_status)
            .map_err(|_| "DMA request status")?;
        for (index, descriptor) in submission.descriptors.into_iter().zip(&submission.encoded) {
            self.dma
                .write_bytes(DESCRIPTORS + index * 16, descriptor)
                .map_err(|_| "DMA descriptor entry")?;
        }
        self.dma
            .write_le16(AVAILABLE + 4 + 2 * submission.available_slot, head)
            .map_err(|_| "DMA available slot")?;
        // Coherent x86 WB stores before this release become visible before
        // the aligned available-index store and the subsequent UC doorbell.
        fence(Ordering::Release);
        self.dma
            .write_le16(AVAILABLE + 2, submission.next_available_index)
            .map_err(|_| "DMA available index")
    }
}

impl RequestBus for ReadBus<'_> {
    #[cfg(any(feature = "vm-test", feature = "storage-write-service"))]
    fn flush_deadline(&mut self) -> Result<Option<u64>, Self::Error> {
        if self.flush_clock.is_none() {
            self.flush_clock = Some(crate::arch::flush_clock::Clock::calibrate()?);
        }
        self.flush_clock.as_mut().unwrap().deadline().map(Some)
    }

    #[cfg(any(feature = "vm-test", feature = "storage-write-service"))]
    fn flush_deadline_expired(&mut self, deadline: u64) -> Result<bool, Self::Error> {
        self.flush_clock
            .as_mut()
            .ok_or("missing FLUSH clock")?
            .expired(deadline)
    }

    #[cfg(any(feature = "vm-test", feature = "storage-write-service"))]
    fn flush_trace_time(&mut self) -> Option<u64> {
        crate::arch::flush_clock::tsc()
    }

    #[cfg(any(feature = "vm-test", feature = "storage-write-service"))]
    fn report_flush_wait(&mut self, trace: FlushWaitTrace) {
        if trace.result == FlushWaitResult::Complete
            && !trace.deadline_resampled
            && option_env!("BNIX_VIRTIO_TRACE_FLUSH") != Some("1")
        {
            return;
        }
        // Emit only after the request has reached a terminal observation.
        // No serial output takes place between notification and the wait.
        crate::arch::serial::line(format_args!(
            "BNIX_VIRTIO_FLUSH_TIMING begin_tsc={} end_tsc={:?} polls={} used_start={} used_last={:?} status={:?} result={:?} deadline_tsc={:?} timeout={:?} deadline_resampled={}",
            trace.begin,
            trace.end,
            trace.polls,
            trace.used_start,
            trace.used_last,
            trace.status,
            trace.result,
            trace.deadline,
            trace.timeout,
            u8::from(trace.deadline_resampled)
        ));
        if trace.result == FlushWaitResult::Timeout && trace.deadline_resampled {
            // The terminal verdict was fixed and emitted above. The DMA frame
            // still belongs to this queue until reset. Observe only the used
            // index once, never consume a descriptor or retry the request.
            let before = self.flush_trace_time();
            let observed = self.used_index().ok();
            let after = self.flush_trace_time();
            crate::arch::serial::line(format_args!(
                "BNIX_VIRTIO_POST_TIMEOUT before_tsc={before:?} used={observed:?} after_tsc={after:?}"
            ));
        }
    }

    fn publish(
        &mut self,
        submission: &Submission,
        header_address: u64,
        header: [u8; 16],
        status_address: u64,
        pending_status: u8,
    ) -> Result<(), Self::Error> {
        self.queue.publish(
            submission,
            header_address,
            header,
            status_address,
            pending_status,
        )
    }
    fn used_index(&mut self) -> Result<u16, Self::Error> {
        let index = self
            .queue
            .dma
            .read_le16(USED + 2)
            .map_err(|_| "DMA used index")?;
        // Acquire before reading any device completion, status or payload.
        fence(Ordering::Acquire);
        core::hint::spin_loop();
        Ok(index)
    }

    fn used_element(&mut self, slot: u16) -> Result<[u8; 8], Self::Error> {
        if slot >= QUEUE_SIZE {
            return Err("DMA used slot out of bounds");
        }
        let mut element = [0; 8];
        self.queue
            .dma
            .read_bytes(USED + 4 + slot * 8, &mut element)
            .map_err(|_| "DMA used slot")?;
        Ok(element)
    }

    fn request_status(&mut self, address: u64) -> Result<u8, Self::Error> {
        if address != self.queue.physical(STATUS) {
            return Err("unexpected DMA status address");
        }
        self.queue
            .dma
            .read_u8(STATUS)
            .map_err(|_| "DMA request status")
    }

    fn copy_payload(&mut self, address: u64, output: &mut [u8]) -> Result<(), Self::Error> {
        if address != self.queue.physical(DATA) || output.len() != BYTES {
            return Err("unexpected DMA payload extent");
        }
        self.queue
            .dma
            .read_bytes(DATA, output)
            .map_err(|_| "DMA payload")
    }
}

#[cfg(any(feature = "vm-test", feature = "storage-write-service"))]
impl FlushBus for ReadBus<'_> {
    fn publish_flush(
        &mut self,
        submission: &Submission<2>,
        header_address: u64,
        header: [u8; 16],
        status_address: u64,
        pending_status: u8,
    ) -> Result<(), Self::Error> {
        self.queue.publish(
            submission,
            header_address,
            header,
            status_address,
            pending_status,
        )
    }
}

#[cfg(any(feature = "vm-test", feature = "storage-write-service"))]
impl WriteBus for ReadBus<'_> {
    fn publish_write(
        &mut self,
        submission: &Submission,
        addresses: [u64; 3],
        header: [u8; 16],
        payload: &[u8],
        pending_status: u8,
    ) -> Result<(), Self::Error> {
        let [header_address, data_address, status_address] = addresses;
        if data_address != self.queue.physical(DATA) || payload.len() != BYTES {
            return Err("unexpected DMA write payload extent");
        }
        self.queue
            .dma
            .write_bytes(DATA, payload)
            .map_err(|_| "DMA write payload")?;
        self.queue.publish(
            submission,
            header_address,
            header,
            status_address,
            pending_status,
        )
    }
}
