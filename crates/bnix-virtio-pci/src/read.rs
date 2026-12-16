//! One-at-a-time bounded VirtIO block request execution.

use core::{num::NonZeroU16, ops::Range};

use bnix_virtio_block::{
    BlockConfig, Error as BlockError, Flush, STATUS_PENDING,
    init::{self, ConfigurationIo},
    queue::{QueueError, Used},
};

pub use bnix_virtio_block::queue::Submission;

use crate::block::{self, BarIo, BlockConfiguration, ConfiguredQueue};

/// Ordered access to the queue memory owned by the same VirtIO PCI function.
/// The implementation retains exclusive, initialized DMA storage until a
/// valid completion or acknowledged device reset.
pub trait RequestBus: BarIo {
    /// Encode the header and pending status, stage descriptors and the
    /// available slot, then publish the available index with release ordering.
    /// A returned error may mean the request was already exposed.
    fn publish(
        &mut self,
        submission: &Submission,
        header_address: u64,
        header: [u8; 16],
        status_address: u64,
        pending_status: u8,
    ) -> Result<(), Self::Error>;

    /// Acquire device writes before exposing the observed used index.
    fn used_index(&mut self) -> Result<u16, Self::Error>;

    fn used_element(&mut self, slot: u16) -> Result<[u8; 8], Self::Error>;

    fn request_status(&mut self, address: u64) -> Result<u8, Self::Error>;

    /// Copy the synchronized payload. An error must leave output unchanged.
    fn copy_payload(&mut self, address: u64, output: &mut [u8]) -> Result<(), Self::Error>;
}

/// A transport that can stage a two-descriptor FLUSH. It must synchronize
/// DMA publication exactly as RequestBus does for reads.
pub trait FlushBus: RequestBus {
    fn publish_flush(
        &mut self,
        submission: &Submission<2>,
        header_address: u64,
        header: [u8; 16],
        status_address: u64,
        pending_status: u8,
    ) -> Result<(), Self::Error>;
}
pub struct Layout {
    pub queue_size: u16,
    pub ring_addresses: [u64; 3],
    /// Header, data, and status addresses.
    pub request_addresses: [u64; 3],
    pub aperture: Range<u64>,
}

pub struct FlushLayout {
    pub queue_size: u16,
    pub ring_addresses: [u64; 3],
    /// Header and status addresses. FLUSH has no data descriptor.
    pub request_addresses: [u64; 2],
    pub aperture: Range<u64>,
}
#[derive(Debug, Eq, PartialEq)]
pub enum Error<E> {
    Transport(block::Error<E>),
    Bus(E),
    Request(BlockError),
    Queue(QueueError),
    BufferLength,
    DeviceStatus(u8),
    Timeout,
    ResetRequired,
}

pub type StartError<E> = init::Error<block::Error<E>, block::Error<E>>;

pub struct Reader<'a, B> {
    session: QueueSession<'a, B>,
    block: BlockConfig,
    addresses: [u64; 3],
}

/// Exclusive polling session with FLUSH negotiated on this same device.
pub struct Flusher<'a, B> {
    session: QueueSession<'a, B>,
    request: Flush,
    addresses: [u64; 2],
}

struct QueueSession<'a, B> {
    configuration: &'a mut BlockConfiguration<B>,
    queue: ConfiguredQueue<1>,
    poll_attempts: NonZeroU16,
    reset_required: bool,
}
impl<'a, B: RequestBus> Reader<'a, B> {
    /// Retain the supplied device configuration and DMA ownership even on
    /// initialization failure. After dropping a reader, the owner must
    /// acknowledge a device reset before reclaiming its device-visible rings.
    pub fn start(
        configuration: &'a mut BlockConfiguration<B>,
        layout: Layout,
        reset_attempts: NonZeroU16,
        poll_attempts: NonZeroU16,
    ) -> Result<Self, StartError<B::Error>> {
        Self::start_with_policy(configuration, layout, reset_attempts, poll_attempts, false)
    }

    /// Require the device itself to advertise and accept read-only operation
    /// before programming queue registers or setting DRIVER_OK.
    pub fn start_read_only(
        configuration: &'a mut BlockConfiguration<B>,
        layout: Layout,
        reset_attempts: NonZeroU16,
        poll_attempts: NonZeroU16,
    ) -> Result<Self, StartError<B::Error>> {
        Self::start_with_policy(configuration, layout, reset_attempts, poll_attempts, true)
    }

    fn start_with_policy(
        configuration: &'a mut BlockConfiguration<B>,
        layout: Layout,
        reset_attempts: NonZeroU16,
        poll_attempts: NonZeroU16,
        require_read_only: bool,
    ) -> Result<Self, StartError<B::Error>> {
        let mut queue = None;
        let ready = init::initialize(configuration, reset_attempts, |io, ready| {
            if require_read_only && !ready.features.device_read_only() {
                return Err(block::Error::WritableDevice);
            }
            queue = Some(io.configure_split_queue(
                layout.queue_size,
                layout.ring_addresses,
                layout.aperture,
            )?);
            Ok(())
        })?;
        Ok(Self {
            session: QueueSession {
                configuration,
                queue: queue.expect("successful initialization configured the queue"),
                poll_attempts,
                reset_required: false,
            },
            block: ready.block,
            addresses: layout.request_addresses,
        })
    }

    pub fn block_config(&self) -> BlockConfig {
        self.block
    }

    /// Read exactly one bounded request without exposing incomplete data.
    pub fn read(&mut self, lbas: Range<u64>, output: &mut [u8]) -> Result<usize, Error<B::Error>> {
        if self.session.reset_required {
            return Err(Error::ResetRequired);
        }
        let read = self.block.read(lbas).map_err(Error::Request)?;
        if output.len() != read.bytes() as usize {
            return Err(Error::BufferLength);
        }
        self.session.prepare()?;
        let submission = self
            .session
            .queue
            .state
            .submit(read, self.addresses)
            .map_err(Error::Queue)?;
        let result = self.execute(submission, read.header(), output);
        if let Err(error) = &result
            && !matches!(
                error,
                Error::Request(BlockError::Io | BlockError::Unsupported)
            )
        {
            self.session.reset_required = true;
        }
        result
    }

    fn execute(
        &mut self,
        submission: Submission,
        header: [u8; 16],
        output: &mut [u8],
    ) -> Result<usize, Error<B::Error>> {
        let [header_address, data_address, status_address] = self.addresses;
        self.session
            .configuration
            .bus_mut()
            .publish(
                &submission,
                header_address,
                header,
                status_address,
                STATUS_PENDING,
            )
            .map_err(Error::Bus)?;
        self.session
            .notify_and_wait(submission.descriptors[0], status_address)?;
        self.session
            .configuration
            .bus_mut()
            .copy_payload(data_address, output)
            .map_err(Error::Bus)?;
        Ok(output.len())
    }
}

impl<'a, B: FlushBus> Flusher<'a, B> {
    /// Enable FLUSH only on a device that offered it and accepted it.
    /// The owner must hold this queue's initialized DMA storage through
    /// success, failure, and subsequent acknowledged device reset.
    pub fn start(
        configuration: &'a mut BlockConfiguration<B>,
        layout: FlushLayout,
        reset_attempts: NonZeroU16,
        poll_attempts: NonZeroU16,
    ) -> Result<Self, StartError<B::Error>> {
        let mut queue = None;
        let (_, request) = init::initialize_with_flush(configuration, reset_attempts, |io, _| {
            queue = Some(io.configure_split_queue(
                layout.queue_size,
                layout.ring_addresses,
                layout.aperture,
            )?);
            Ok(())
        })?;
        Ok(Self {
            session: QueueSession {
                configuration,
                queue: queue.expect("successful initialization configured the queue"),
                poll_attempts,
                reset_required: false,
            },
            request,
            addresses: layout.request_addresses,
        })
    }

    /// Flush completed writes. The owner must first wait for every covered
    /// write to finish and fence concurrent writers for this operation.
    /// After any publication or completion error, reset and recover before
    /// reusing this queue, with no assumption about the affected writes.
    pub fn flush(&mut self) -> Result<(), Error<B::Error>> {
        self.session.prepare()?;
        let submission = self
            .session
            .queue
            .state
            .submit_flush(self.request, self.addresses)
            .map_err(Error::Queue)?;
        let [header, status] = self.addresses;
        let result = self
            .session
            .configuration
            .bus_mut()
            .publish_flush(
                &submission,
                header,
                self.request.header(),
                status,
                STATUS_PENDING,
            )
            .map_err(Error::Bus)
            .and_then(|()| {
                self.session
                    .notify_and_wait(submission.descriptors[0], status)
            });
        if result.is_err() {
            self.session.reset_required = true;
        }
        result
    }
}

impl<B: RequestBus> QueueSession<'_, B> {
    fn prepare(&mut self) -> Result<(), Error<B::Error>> {
        if self.reset_required {
            return Err(Error::ResetRequired);
        }
        let result = self.check_status().and_then(|()| self.check_idle());
        if result.is_err() {
            self.reset_required = true;
        }
        result
    }

    fn notify_and_wait(&mut self, head: u16, status_address: u64) -> Result<(), Error<B::Error>> {
        let notify = self.queue.notification;
        self.configuration
            .bus_mut()
            .write_le16(
                notify.register.bar(),
                notify.register.offset(),
                notify.value,
            )
            .map_err(Error::Bus)?;

        for _ in 0..self.poll_attempts.get() {
            self.check_status()?;
            let bus = self.configuration.bus_mut();
            let index = bus.used_index().map_err(Error::Bus)?;
            let slot = match self.queue.state.next_used_slot(index) {
                Ok(slot) => slot,
                Err(QueueError::Empty) => continue,
                Err(error) => return Err(Error::Queue(error)),
            };
            let used = Used::from_le_bytes(bus.used_element(slot).map_err(Error::Bus)?);
            if used.head != u32::from(head) {
                return Err(Error::Queue(QueueError::UsedHead));
            }
            let status = bus.request_status(status_address).map_err(Error::Bus)?;
            self.queue
                .state
                .complete(index, used, |_| status)
                .map_err(Error::Queue)?
                .result
                .map_err(Error::Request)?;
            self.check_status()?;
            return Ok(());
        }
        Err(Error::Timeout)
    }
    fn check_status(&mut self) -> Result<(), Error<B::Error>> {
        let status = self.configuration.read_status().map_err(Error::Transport)?;
        // ACKNOWLEDGE, DRIVER, FEATURES_OK and DRIVER_OK are set.
        // FAILED and DEVICE_NEEDS_RESET are clear.
        if status & 0xcf != 15 {
            return Err(Error::DeviceStatus(status));
        }
        Ok(())
    }

    fn check_idle(&mut self) -> Result<(), Error<B::Error>> {
        let used = self
            .configuration
            .bus_mut()
            .used_index()
            .map_err(Error::Bus)?;
        match self.queue.state.next_used_slot(used) {
            Err(QueueError::Empty) => Ok(()),
            Err(error) => Err(Error::Queue(error)),
            Ok(_) => Err(Error::Queue(QueueError::UsedIndex)),
        }
    }
}
