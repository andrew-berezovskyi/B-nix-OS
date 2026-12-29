//! One-at-a-time bounded VirtIO block request execution.

use core::{
    num::NonZeroU16,
    ops::{ControlFlow, Range},
};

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

    /// Optional diagnostic clock for FLUSH only. Values stay in the
    /// transport's own clock domain and must not influence request admission.
    fn flush_trace_time(&mut self) -> Option<u64> {
        None
    }

    fn report_flush_wait(&mut self, _trace: FlushWaitTrace) {}

    /// A transport with a validated elapsed-time source may replace the
    /// iteration budget for FLUSH with a deadline in its own clock domain.
    /// A clock error freezes the session just like other transport errors.
    fn flush_deadline(&mut self) -> Result<Option<u64>, Self::Error> {
        Ok(None)
    }

    fn flush_deadline_expired(&mut self, _deadline: u64) -> Result<bool, Self::Error> {
        Ok(false)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FlushWaitResult {
    Complete,
    Timeout,
    RequestError,
    TransportError,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FlushTimeoutCause {
    Deadline,
    Watchdog,
    PollLimit,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FlushWaitTrace {
    pub begin: u64,
    pub end: Option<u64>,
    pub deadline: Option<u64>,
    pub deadline_resampled: bool,
    pub polls: u32,
    pub used_start: u16,
    pub used_last: Option<u16>,
    pub status: Option<u8>,
    pub result: FlushWaitResult,
    pub timeout: Option<FlushTimeoutCause>,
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

/// Stage WRITE data in DMA memory before release-publishing the chain.
pub trait WriteBus: FlushBus {
    fn publish_write(
        &mut self,
        submission: &Submission,
        addresses: [u64; 3],
        header: [u8; 16],
        payload: &[u8],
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

/// An exclusive polling WRITE session with explicit FLUSH support.
pub struct Writer<'a, B> {
    reader: Reader<'a, B>,
    request: Flush,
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
        let (session, _, request) = start_flush_session(
            configuration,
            layout.queue_size,
            layout.ring_addresses,
            layout.aperture,
            reset_attempts,
            poll_attempts,
        )?;
        Ok(Self {
            session,
            request,
            addresses: layout.request_addresses,
        })
    }
    /// Flush completed writes. The owner must first wait for every covered
    /// write to finish and fence concurrent writers for this operation.
    /// After any publication or completion error, reset and recover before
    /// reusing this queue, with no assumption about the affected writes.
    pub fn flush(&mut self) -> Result<(), Error<B::Error>> {
        self.begin_flush()?.wait()
    }

    /// Start one barrier. Keep all DMA storage and the writer fence until
    /// completion or acknowledged reset, including on abandonment.
    pub fn begin_flush(&mut self) -> Result<PendingFlush<'_, 'a, B>, Error<B::Error>> {
        self.session.begin_flush(self.request, self.addresses)
    }
}

impl<'a, B: WriteBus> Writer<'a, B> {
    /// Require FLUSH on the same write-capable device that owns this queue.
    /// The caller authorizes all LBAs and holds DMA through acknowledged reset.
    pub fn start(
        configuration: &'a mut BlockConfiguration<B>,
        layout: Layout,
        reset_attempts: NonZeroU16,
        poll_attempts: NonZeroU16,
    ) -> Result<Self, StartError<B::Error>> {
        let (session, block, request) = start_flush_session(
            configuration,
            layout.queue_size,
            layout.ring_addresses,
            layout.aperture,
            reset_attempts,
            poll_attempts,
        )?;
        Ok(Self {
            reader: Reader {
                session,
                block,
                addresses: layout.request_addresses,
            },
            request,
        })
    }

    pub fn block_config(&self) -> BlockConfig {
        self.reader.block_config()
    }

    pub fn read(&mut self, lbas: Range<u64>, output: &mut [u8]) -> Result<usize, Error<B::Error>> {
        self.reader.read(lbas, output)
    }

    /// Submit a WRITE and flush only after its matching successful completion.
    /// The caller keeps exclusive ownership of this device during the pair.
    pub fn write_and_flush(
        &mut self,
        lbas: Range<u64>,
        payload: &[u8],
    ) -> Result<(), Error<B::Error>> {
        self.write_volatile(lbas, payload)?;
        self.flush()
    }

    /// Complete one checked WRITE. Success reports transferred bytes only.
    /// The caller must separately flush to obtain a durability acknowledgement.
    /// Publication or completion failures freeze this session for recovery.
    pub fn write_volatile(
        &mut self,
        lbas: Range<u64>,
        payload: &[u8],
    ) -> Result<usize, Error<B::Error>> {
        let session = &mut self.reader.session;
        if session.reset_required {
            return Err(Error::ResetRequired);
        }
        let write = self
            .request
            .write(self.reader.block, lbas)
            .map_err(Error::Request)?;
        if payload.len() != write.bytes() as usize {
            return Err(Error::BufferLength);
        }
        session.prepare()?;
        let addresses = self.reader.addresses;
        let submission = session
            .queue
            .state
            .submit_write(write, addresses)
            .map_err(Error::Queue)?;
        let [_, _, status] = addresses;
        let result = session
            .configuration
            .bus_mut()
            .publish_write(
                &submission,
                addresses,
                write.header(),
                payload,
                STATUS_PENDING,
            )
            .map_err(Error::Bus)
            .and_then(|()| session.notify_and_wait(submission.descriptors[0], status));
        if result.is_err() {
            session.reset_required = true;
        }
        result.map(|()| payload.len())
    }

    /// Acknowledge a real status-only FLUSH for already completed writes.
    /// Any failure freezes this session, including an ambiguous result.
    pub fn flush(&mut self) -> Result<(), Error<B::Error>> {
        self.begin_flush()?.wait()
    }

    /// Start a barrier after all covered writes complete. The caller must
    /// retain the DMA storage until success or acknowledged device reset.
    pub fn begin_flush(&mut self) -> Result<PendingFlush<'_, 'a, B>, Error<B::Error>> {
        let [header, _, status] = self.reader.addresses;
        self.reader
            .session
            .begin_flush(self.request, [header, status])
    }
}

fn start_flush_session<B: FlushBus>(
    configuration: &mut BlockConfiguration<B>,
    queue_size: u16,
    ring_addresses: [u64; 3],
    aperture: Range<u64>,
    reset_attempts: NonZeroU16,
    poll_attempts: NonZeroU16,
) -> Result<(QueueSession<'_, B>, BlockConfig, Flush), StartError<B::Error>> {
    let mut queue = None;
    let (ready, request) = init::initialize_with_flush(configuration, reset_attempts, |io, _| {
        queue = Some(io.configure_split_queue(queue_size, ring_addresses, aperture)?);
        Ok(())
    })?;
    Ok((
        QueueSession {
            configuration,
            queue: queue.expect("successful initialization configured the queue"),
            poll_attempts,
            reset_required: false,
        },
        ready.block,
        request,
    ))
}

/// Exclusive, single-use completion authority for one published FLUSH.
/// Dropping or forgetting the value leaves the queue frozen for reset.
/// A pending result never transfers ownership of the device buffers.
#[must_use]
pub struct PendingFlush<'s, 'a, B> {
    session: &'s mut QueueSession<'a, B>,
    head: u16,
    status_address: u64,
    deadline: Option<u64>,
    polls: u32,
    trace: Option<FlushWaitTrace>,
}

impl<B: RequestBus> PendingFlush<'_, '_, B> {
    /// Observe once, retaining the same absolute deadline and poll budget.
    /// A deadline observation includes the final acquire of the used index.
    pub fn poll(mut self) -> ControlFlow<Result<(), Error<B::Error>>, Self> {
        match self.advance() {
            Some(result) => ControlFlow::Break(result),
            None => ControlFlow::Continue(self),
        }
    }

    // Keep the synchronous hot path in place instead of moving the trace
    // and queue loan through ControlFlow on every empty observation.
    fn advance(&mut self) -> Option<Result<(), Error<B::Error>>> {
        self.polls += 1;
        if let Some(trace) = &mut self.trace {
            trace.polls = self.polls;
        }
        let result = match self.session.poll_once(
            self.head,
            self.status_address,
            self.trace.as_mut(),
            self.deadline,
        ) {
            Err(error) => Err(error),
            Ok(true) => Ok(()),
            Ok(false) => {
                let limit = if self.deadline.is_some() {
                    1 << 24
                } else {
                    u32::from(self.session.poll_attempts.get())
                };
                if self.polls < limit {
                    return None;
                }
                if let Some(trace) = &mut self.trace {
                    trace.timeout = Some(if self.deadline.is_some() {
                        FlushTimeoutCause::Watchdog
                    } else {
                        FlushTimeoutCause::PollLimit
                    });
                }
                Err(Error::Timeout)
            }
        };
        self.finish(match &result {
            Ok(()) => FlushWaitResult::Complete,
            Err(Error::Timeout) => FlushWaitResult::Timeout,
            Err(Error::Request(_)) => FlushWaitResult::RequestError,
            _ => FlushWaitResult::TransportError,
        });
        Some(result)
    }

    /// Drive this request synchronously without another doorbell.
    pub fn wait(mut self) -> Result<(), Error<B::Error>> {
        loop {
            if let Some(result) = self.advance() {
                return result;
            }
        }
    }

    fn finish(&mut self, result: FlushWaitResult) {
        if let Some(mut trace) = self.trace {
            let bus = self.session.configuration.bus_mut();
            trace.end = bus.flush_trace_time();
            trace.result = result;
            bus.report_flush_wait(trace);
        }
        self.session.reset_required = result != FlushWaitResult::Complete;
    }
}

impl<'a, B: FlushBus> QueueSession<'a, B> {
    fn begin_flush(
        &mut self,
        request: Flush,
        addresses: [u64; 2],
    ) -> Result<PendingFlush<'_, 'a, B>, Error<B::Error>> {
        self.prepare()?;
        let deadline = match self.configuration.bus_mut().flush_deadline() {
            Ok(deadline) => deadline,
            Err(error) => {
                self.reset_required = true;
                return Err(Error::Bus(error));
            }
        };
        // Fail closed even if the caller forgets the pending value.
        // Only a validated used element and status can reopen submission.
        self.reset_required = true;
        let submission = self
            .queue
            .state
            .submit_flush(request, addresses)
            .map_err(Error::Queue)?;
        let [header, status] = addresses;
        self.configuration
            .bus_mut()
            .publish_flush(
                &submission,
                header,
                request.header(),
                status,
                STATUS_PENDING,
            )
            .map_err(Error::Bus)?;
        let trace = self
            .configuration
            .bus_mut()
            .flush_trace_time()
            .map(|begin| FlushWaitTrace {
                begin,
                end: None,
                deadline,
                deadline_resampled: false,
                polls: 0,
                used_start: submission.next_available_index.wrapping_sub(1),
                used_last: None,
                status: None,
                result: FlushWaitResult::TransportError,
                timeout: None,
            });
        let mut pending = PendingFlush {
            session: self,
            head: submission.descriptors[0],
            status_address: status,
            deadline,
            polls: 0,
            trace,
        };
        if let Err(error) = pending.session.notify() {
            pending.finish(FlushWaitResult::TransportError);
            return Err(error);
        }
        Ok(pending)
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

    fn notify(&mut self) -> Result<(), Error<B::Error>> {
        let notify = self.queue.notification;
        self.configuration
            .bus_mut()
            .write_le16(
                notify.register.bar(),
                notify.register.offset(),
                notify.value,
            )
            .map_err(Error::Bus)
    }

    fn notify_and_wait(&mut self, head: u16, status_address: u64) -> Result<(), Error<B::Error>> {
        self.notify()?;
        for _ in 0..self.poll_attempts.get() {
            if self.poll_once(head, status_address, None, None)? {
                return Ok(());
            }
        }
        Err(Error::Timeout)
    }

    fn poll_once(
        &mut self,
        head: u16,
        status_address: u64,
        mut trace: Option<&mut FlushWaitTrace>,
        deadline: Option<u64>,
    ) -> Result<bool, Error<B::Error>> {
        self.check_status()?;
        let bus = self.configuration.bus_mut();
        let mut index = bus.used_index().map_err(Error::Bus)?;
        if let Some(trace) = trace.as_deref_mut() {
            trace.used_last = Some(index);
        }
        let slot = match self.queue.state.next_used_slot(index) {
            Ok(slot) => slot,
            Err(QueueError::Empty) => {
                // An observed completion wins over checking the clock.
                // This keeps a valid completion when the polling CPU
                // resumes after its deadline with a completed ring.
                if let Some(deadline) = deadline
                    && bus.flush_deadline_expired(deadline).map_err(Error::Bus)?
                {
                    // The deadline sample follows the first acquire of the
                    // used index. Resolve a completion published between
                    // those observations with one final acquire, without
                    // notifying again or extending the wait deadline.
                    index = bus.used_index().map_err(Error::Bus)?;
                    if let Some(trace) = trace.as_deref_mut() {
                        trace.deadline_resampled = true;
                        trace.used_last = Some(index);
                    }
                    match self.queue.state.next_used_slot(index) {
                        Ok(slot) => slot,
                        Err(QueueError::Empty) => {
                            if let Some(trace) = trace.as_deref_mut() {
                                trace.timeout = Some(FlushTimeoutCause::Deadline);
                            }
                            return Err(Error::Timeout);
                        }
                        Err(error) => return Err(Error::Queue(error)),
                    }
                } else {
                    return Ok(false);
                }
            }
            Err(error) => return Err(Error::Queue(error)),
        };
        let used = Used::from_le_bytes(bus.used_element(slot).map_err(Error::Bus)?);
        if used.head != u32::from(head) {
            return Err(Error::Queue(QueueError::UsedHead));
        }
        let status = bus.request_status(status_address).map_err(Error::Bus)?;
        if let Some(trace) = trace {
            trace.status = Some(status);
        }
        self.queue
            .state
            .complete(index, used, |_| status)
            .map_err(Error::Queue)?
            .result
            .map_err(Error::Request)?;
        self.check_status()?;

        Ok(true)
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
