use super::*;

const BAR_BYTES: u64 = 0x2000;
const BARS: [Bar; 6] = [
    Bar::Io,
    Bar::Memory { bytes: BAR_BYTES },
    Bar::Absent,
    Bar::Absent,
    Bar::Absent,
    Bar::Absent,
];

fn capability(config: &mut [u8], at: usize, next: u8, kind: u8, bar: u8, offsets: Range<u32>) {
    let len = if matches!(kind, 2 | 5) { 20 } else { 16 };
    config[at..at + 5].copy_from_slice(&[VENDOR_CAPABILITY, next, len, kind, bar]);
    config[at + 8..at + 12].copy_from_slice(&offsets.start.to_le_bytes());
    config[at + 12..at + 16].copy_from_slice(&(offsets.end - offsets.start).to_le_bytes());
}

fn valid() -> [u8; CONFIG_BYTES] {
    let mut config = [0; CONFIG_BYTES];
    config[0..2].copy_from_slice(&VIRTIO_VENDOR.to_le_bytes());
    config[6] = 0x10;
    config[14] = 0x80;
    config[0x34] = 0x40;
    config[0x40..0x42].copy_from_slice(&[0x11, 0x44]);
    capability(&mut config, 0x44, 0x58, 5, 0, 0..0);
    capability(&mut config, 0x58, 0x68, 1, 1, 0x100..0x138);
    capability(&mut config, 0x68, 0x7c, 2, 0, 0..2);
    capability(&mut config, 0x7c, 0x90, 2, 1, 0x400..0x410);
    config[0x8c] = 4;
    capability(&mut config, 0x90, 0xa0, 3, 1, 0x200..0x201);
    capability(&mut config, 0xa0, 0, 4, 1, 0x300..0x308);
    config
}

#[test]
fn selects_the_first_supported_mmio_capability_and_bounds_queue_notifications() {
    let config = valid();
    let transport = Transport::discover(&config, BARS).unwrap();
    assert_eq!(transport.common.bar(), 1);
    assert_eq!(transport.common.offsets(), 0x100..0x138);
    assert_eq!(transport.isr.offsets(), 0x200..0x201);
    assert_eq!(transport.device.unwrap().offsets(), 0x300..0x308);
    assert_eq!(transport.notify.offset(0), Ok(0x400));
    assert_eq!(transport.notify.offset(3), Ok(0x40c));
    assert_eq!(transport.notify.offset(4), Err(Error::Notify));
    assert_eq!(transport.notify.offset(u16::MAX), Err(Error::Notify));
}

#[test]
fn accepts_optional_device_capability_and_ignores_reserved_bar_numbers() {
    let mut config = valid();
    config[0xa4] = 6;
    config[0x8c] = 0;
    let transport = Transport::discover(&config, BARS).unwrap();
    assert_eq!(transport.device, None);
    assert_eq!(transport.notify.offset(u16::MAX), Ok(0x400));
}

#[test]
fn checks_header_pointer_and_cycle_independently() {
    let mut config = valid();
    config[0x34] = 0x42;
    assert_eq!(Transport::discover(&config, BARS), Err(Error::Pointer));
    config[0x34] = 0x40;
    config[0xa1] = 0x44;
    assert_eq!(Transport::discover(&config, BARS), Err(Error::Cycle));
    config[14] = 1;
    assert_eq!(Transport::discover(&config, BARS), Err(Error::Header));
}

#[test]
fn verifies_snapshot_bounds_lengths_and_record_overlap() {
    let mut config = valid();
    for size in 64..0xb0 {
        assert_eq!(
            Transport::discover(&config[..size], BARS),
            Err(Error::Truncated)
        );
    }
    config[0x7e] = 16;
    assert_eq!(Transport::discover(&config, BARS), Err(Error::Truncated));
    config[0x7e] = 24;
    assert_eq!(
        Transport::discover(&config, BARS),
        Err(Error::CapabilityOverlap)
    );
}

#[test]
fn rejects_misaligned_short_unbacked_and_overlapping_regions() {
    let mut config = valid();
    config[0x60] = 1;
    assert_eq!(Transport::discover(&config, BARS), Err(Error::Region));
    config[0x60] = 0;
    config[0x64] = 55;
    assert_eq!(Transport::discover(&config, BARS), Err(Error::Region));
    config[0x64] = 56;
    config[0xa4] = 2;
    assert_eq!(Transport::discover(&config, BARS), Err(Error::Bar));
    config[0xa4] = 1;
    config[0xa8..0xac].copy_from_slice(&0x120_u32.to_le_bytes());
    assert_eq!(
        Transport::discover(&config, BARS),
        Err(Error::RegionOverlap)
    );
    config[0xa8..0xac].copy_from_slice(&(BAR_BYTES as u32 - 4).to_le_bytes());
    assert_eq!(Transport::discover(&config, BARS), Err(Error::Region));
}

#[test]
fn rejects_odd_notification_multiplier_and_missing_required_type() {
    let mut config = valid();
    config[0x8c] = 3;
    assert_eq!(Transport::discover(&config, BARS), Err(Error::Notify));
    config[0x8c] = 4;
    config[0x93] = 0xff;
    assert_eq!(Transport::discover(&config, BARS), Err(Error::Missing));
}

use crate::registers::{
    Error as RegisterError, ReadOnly, ReadWrite, Register, Registers, WriteOnly,
};

#[test]
fn locates_typed_common_and_isr_registers_at_exact_widths() {
    let transport = Transport::discover(&valid(), BARS).unwrap();
    let registers = Registers::new(transport).unwrap();
    let common = registers.common;
    let feature: Register<u32, ReadOnly> = common.device_feature;
    let driver: Register<u32, ReadWrite> = common.driver_feature_select;
    let status: Register<u8, ReadWrite> = common.device_status;
    assert_eq!(
        (feature.bar(), feature.offset(), feature.width()),
        (1, 0x104, 4)
    );
    assert_eq!((driver.offset(), driver.width()), (0x108, 4));
    assert_eq!((status.offset(), status.width()), (0x114, 1));
    assert_eq!(
        (common.num_queues.offset(), common.num_queues.width()),
        (0x112, 2)
    );
    assert_eq!((registers.isr.offset(), registers.isr.width()), (0x200, 1));

    assert_eq!(
        [common.queue_desc, common.queue_driver, common.queue_device]
            .map(|pair| { [pair.low.offset(), pair.high.offset()] }),
        [[0x120, 0x124], [0x128, 0x12c], [0x130, 0x134]]
    );
    assert_eq!(common.queue_device.high.width(), 4);
}

#[test]
fn checks_split_queue_size_and_bounds_queue_index_and_notify() {
    let transport = Transport::discover(&valid(), BARS).unwrap();
    let registers = Registers::new(transport).unwrap();
    assert_eq!(
        registers.common.select(0, 0),
        Err(RegisterError::QueueIndex)
    );
    assert_eq!(
        registers.common.select(1, 1),
        Err(RegisterError::QueueIndex)
    );
    let selection = registers.common.select(1, 2).unwrap();
    assert_eq!(selection.write().register.offset(), 0x116);
    assert_eq!(selection.write().value, 1);
    for (requested, available) in [(0, 8), (3, 8), (16, 8), (8, 0)] {
        assert_eq!(
            registers.common.size(requested, available),
            Err(RegisterError::QueueSize)
        );
    }
    let size = registers.common.size(32768, 32768).unwrap();
    assert_eq!(
        (size.register.offset(), size.register.width(), size.value),
        (0x118, 2, 32768)
    );
    let notification = registers.notify(selection, 3).unwrap();
    let address: Register<u16, WriteOnly> = notification.register;
    assert_eq!(
        (address.bar(), address.offset(), address.width()),
        (1, 0x40c, 2)
    );
    assert_eq!(notification.value, 1);
    assert_eq!(registers.notify(selection, 4), Err(RegisterError::Notify));
}

#[test]
fn enforces_region_boundary_and_alignment_for_device_registers() {
    let transport = Transport::discover(&valid(), BARS).unwrap();
    let registers = Registers::new(transport).unwrap();
    let device = registers.device.unwrap();
    assert_eq!(device.read_u8(7).unwrap().offset(), 0x307);
    assert_eq!(device.read_u16(6).unwrap().offset(), 0x306);
    assert_eq!(device.read_u32(4).unwrap().offset(), 0x304);
    let pair = device.read_u64(0).unwrap();
    assert_eq!((pair.low.offset(), pair.high.offset()), (0x300, 0x304));
    assert_eq!(device.read_u32(1), Err(RegisterError::Alignment));
    assert_eq!(device.read_u64(4), Err(RegisterError::Bounds));
    assert_eq!(device.read_u8(8), Err(RegisterError::Bounds));
    assert_eq!(device.read_u32(u64::MAX), Err(RegisterError::Bounds));
}

#[test]
fn fails_before_exposing_common_registers_when_last_dword_is_truncated() {
    let mut transport = Transport::discover(&valid(), BARS).unwrap();
    transport.common.bytes = 55;
    assert_eq!(Registers::new(transport), Err(RegisterError::Bounds));
    transport.common.bytes = 56;
    transport.common.offset += 2;
    assert_eq!(Registers::new(transport), Err(RegisterError::Alignment));
}

extern crate std;

use bnix_virtio_block::init::{self, ConfigurationIo};

use crate::block::{BarIo, BlockConfiguration, Error as AdapterError};

#[derive(Clone, Debug, Eq, PartialEq)]
enum Access {
    Read8(u64),
    Read16(u64),
    Read32(u64),
    Write8(u64, u8),
    Write16(u64, u16),
    Write32(u64, u32),
    Publish(u16, u16),
    PublishFlush(u16, u16),
    PublishWrite(u16, u16),
    UsedIndex(u16),
    UsedElement(u16),
    RequestStatus,
    CopyPayload,
}

struct Bus {
    status: u8,
    offered_low: u32,
    selector: u32,
    generation: u8,
    reads_of_generation: usize,
    mode: u8,
    queue_enable: u16,
    queue_size: u16,
    ring_words: [u32; 6],
    notify_offset: u16,
    ignore_write: Option<u64>,
    behavior: RequestBehavior,
    issued: bool,
    status_only: bool,
    reject_flush_completion: bool,
    used: u16,
    completion_delay: u8,
    trace: std::vec::Vec<Access>,
    flush_tick: Option<u64>,
    flush_deadlines: std::vec::Vec<Option<u64>>,
    deadline_remaining: Option<u8>,
    flush_reports: std::vec::Vec<crate::read::FlushWaitTrace>,
}

impl Bus {
    fn new(mode: u8) -> Self {
        Self {
            status: 0,
            offered_low: 0x66,
            selector: 0,
            generation: 4,
            reads_of_generation: 0,
            mode,
            queue_enable: 0,
            queue_size: 16,
            ring_words: [0; 6],
            notify_offset: 3,
            ignore_write: None,
            behavior: RequestBehavior::Good,
            issued: false,
            status_only: false,
            reject_flush_completion: false,
            used: 0,
            completion_delay: 1,
            trace: std::vec::Vec::new(),
            flush_tick: None,
            flush_deadlines: std::vec::Vec::new(),
            deadline_remaining: None,
            flush_reports: std::vec::Vec::new(),
        }
    }
}

impl BarIo for Bus {
    type Error = ();

    fn read_u8(&mut self, bar: u8, offset: u64) -> Result<u8, ()> {
        assert_eq!(bar, 1);
        self.trace.push(Access::Read8(offset));
        match offset {
            0x114 => Ok(self.status),
            0x115 => {
                self.reads_of_generation += 1;
                if self.mode == 2 || (self.mode == 1 && self.reads_of_generation == 2) {
                    self.generation += 1;
                }
                Ok(self.generation)
            }
            _ => Err(()),
        }
    }

    fn read_le16(&mut self, bar: u8, offset: u64) -> Result<u16, ()> {
        assert_eq!(bar, 1);
        self.trace.push(Access::Read16(offset));
        match offset {
            0x112 => Ok(1),
            0x116 => Ok(0),
            0x118 => Ok(self.queue_size),
            0x11c => Ok(self.queue_enable),
            0x11e => Ok(self.notify_offset),
            _ => Err(()),
        }
    }

    fn read_le32(&mut self, bar: u8, offset: u64) -> Result<u32, ()> {
        assert_eq!(bar, 1);
        self.trace.push(Access::Read32(offset));
        match offset {
            0x120..=0x134 => Ok(self.ring_words[(offset as usize - 0x120) / 4]),
            0x100 => Ok(self.selector),
            0x104 if self.mode == 3 => Err(()),
            0x104 if self.selector == 0 => Ok(self.offered_low),
            0x104 if self.selector == 1 => Ok(1),
            0x300 if self.mode == 1 && self.reads_of_generation == 1 => Ok(2048),
            0x300 => Ok(1024),
            0x304 => Ok(1),
            0x308 => Ok(8192),
            0x30c => Ok(1),
            0x314 => Ok(4096),
            _ => Err(()),
        }
    }

    fn write_u8(&mut self, bar: u8, offset: u64, value: u8) -> Result<(), ()> {
        assert_eq!((bar, offset), (1, 0x114));
        self.trace.push(Access::Write8(offset, value));
        self.status = if self.mode == 4 && value == 0 {
            0x40
        } else {
            value
        };
        Ok(())
    }

    fn write_le16(&mut self, bar: u8, offset: u64, value: u16) -> Result<(), ()> {
        assert_eq!(bar, 1);
        self.trace.push(Access::Write16(offset, value));
        if self.ignore_write == Some(offset) {
            return Ok(());
        }
        match offset {
            0x116 if value == 0 => Ok(()),
            0x118 => {
                self.queue_size = value;
                Ok(())
            }
            0x40c if value == 0 && self.behavior != RequestBehavior::FailedNotify => Ok(()),
            0x11c => {
                self.queue_enable = value;
                Ok(())
            }
            _ => Err(()),
        }
    }

    fn write_le32(&mut self, bar: u8, offset: u64, value: u32) -> Result<(), ()> {
        assert_eq!(bar, 1);
        self.trace.push(Access::Write32(offset, value));
        if self.ignore_write == Some(offset) {
            return Ok(());
        }
        match offset {
            0x100 => {
                self.selector = value;
                Ok(())
            }
            0x108 | 0x10c => Ok(()),
            0x120..=0x134 => {
                self.ring_words[(offset as usize - 0x120) / 4] = value;
                Ok(())
            }
            _ => Err(()),
        }
    }
}

fn block_fixture(config_len: u32) -> [u8; CONFIG_BYTES] {
    let mut config = valid();
    config[2..4].copy_from_slice(&0x1042_u16.to_le_bytes());
    config[0xac..0xb0].copy_from_slice(&config_len.to_le_bytes());
    config
}

#[test]
fn block_adapter_spans_discovery_register_access_and_modern_initialization() {
    use Access::*;
    let config = block_fixture(24);
    let mut io =
        BlockConfiguration::discover(&config, BARS, Bus::new(1), 2.try_into().unwrap()).unwrap();
    assert!(io.bus_mut().trace.is_empty());
    assert_eq!(
        ConfigurationIo::read_device_features(&mut io, 2),
        Err(AdapterError::FeaturePage)
    );
    assert!(io.bus_mut().trace.is_empty());
    let ready = init::initialize(&mut io, 1.try_into().unwrap(), |io, ready| {
        assert_eq!(io.bus_mut().status, 11);
        let registers = io.registers();
        let queue = registers.common.select(0, 1).unwrap();
        let notify = registers.notify(queue, 3).unwrap();
        assert_eq!(
            (notify.register.bar(), notify.register.offset()),
            (1, 0x40c)
        );
        assert_eq!(ready.block.block_count(), ((1_u64 << 32) + 1024) / 8);
        Ok::<_, ()>(())
    })
    .unwrap();
    assert_eq!(ready.features.bits(), 0x1_0000_0066);
    let trace = &io.bus_mut().trace;
    assert_eq!(
        &trace[..12],
        [
            Write8(0x114, 0),
            Read8(0x114),
            Write8(0x114, 1),
            Read8(0x114),
            Write8(0x114, 3),
            Read8(0x114),
            Write32(0x100, 0),
            Read32(0x104),
            Write32(0x100, 1),
            Read32(0x104),
            Write32(0x108, 0),
            Write32(0x10c, 0x66),
        ]
    );
    let snapshot = [
        Read8(0x115),
        Read32(0x300),
        Read32(0x304),
        Read32(0x308),
        Read32(0x30c),
        Read32(0x314),
        Read8(0x115),
    ];
    assert_eq!(&trace[17..24], snapshot);
    assert_eq!(&trace[24..31], snapshot);
    assert_eq!(trace.last(), Some(&Read8(0x114)));
    assert_eq!(io.bus_mut().status, 15);
}

#[test]
fn block_adapter_skips_unnegotiated_fields_and_refuses_truncated_negotiated_fields() {
    let config = block_fixture(8);
    let mut bus = Bus::new(0);
    bus.offered_low = 0;
    let mut adapter =
        BlockConfiguration::discover(&config, BARS, bus, 1.try_into().unwrap()).unwrap();
    let ready =
        init::initialize(&mut adapter, 1.try_into().unwrap(), |_, _| Ok::<_, ()>(())).unwrap();
    assert_eq!(ready.block.block_count(), (1_u64 << 32) + 1024);

    let mut adapter =
        BlockConfiguration::discover(&config, BARS, Bus::new(0), 1.try_into().unwrap()).unwrap();
    let result = init::initialize(
        &mut adapter,
        1.try_into().unwrap(),
        |_, _| -> Result<(), ()> { panic!("invalid metadata") },
    );
    assert_eq!(
        result,
        Err(init::Error::Transport(AdapterError::Register(
            RegisterError::Bounds
        )))
    );
    assert!(!adapter.bus_mut().trace.contains(&Access::Read32(0x300)));
}

#[test]
fn block_adapter_bounds_unstable_snapshots_and_requires_actual_block_endpoint() {
    let mut config = block_fixture(24);
    let mut adapter =
        BlockConfiguration::discover(&config, BARS, Bus::new(2), 2.try_into().unwrap()).unwrap();
    let result = init::initialize(
        &mut adapter,
        1.try_into().unwrap(),
        |_, _| -> Result<(), ()> { panic!("unstable metadata") },
    );
    assert_eq!(
        result,
        Err(init::Error::Transport(AdapterError::UnstableConfig))
    );
    assert_eq!(adapter.bus_mut().reads_of_generation, 4);
    assert_eq!(adapter.bus_mut().status, 139);

    config[2] = 0x41;
    assert!(matches!(
        BlockConfiguration::discover(&config, BARS, Bus::new(0), 1.try_into().unwrap()),
        Err(AdapterError::BlockDeviceId)
    ));
}

const QUEUE_RINGS: [u64; 3] = [0x1_0000_1000, 0x1_0000_2000, 0x1_0000_3000];
const QUEUE_APERTURE: Range<u64> = 0x1_0000_1000..0x1_0000_5000;

#[test]
fn pci_initialization_programs_and_reads_back_queue_before_driver_ok() {
    use Access::*;
    let config = block_fixture(24);
    let mut adapter =
        BlockConfiguration::discover(&config, BARS, Bus::new(0), 1.try_into().unwrap()).unwrap();
    let mut queue = None;
    let ready = init::initialize(&mut adapter, 1.try_into().unwrap(), |io, _| {
        queue = Some(io.configure_split_queue::<2>(8, QUEUE_RINGS, QUEUE_APERTURE)?);
        Ok::<_, AdapterError<()>>(())
    })
    .unwrap();
    let mut queue = queue.unwrap();
    assert_eq!(
        (
            queue.notification.register.offset(),
            queue.notification.value
        ),
        (0x40c, 0)
    );
    let submitted = queue
        .state
        .submit(
            ready.block.read(0..1).unwrap(),
            [0x1_0000_3100, 0x1_0000_3500, 0x1_0000_4500],
        )
        .unwrap();
    assert_eq!(submitted.descriptors, [0, 1, 2]);

    let bus = adapter.bus_mut();
    assert_eq!(bus.trace[..2], [Write8(0x114, 0), Read8(0x114)]);
    let select = bus
        .trace
        .iter()
        .position(|entry| *entry == Write16(0x116, 0))
        .unwrap();
    assert_eq!(
        bus.trace[select - 2..],
        [
            Read8(0x114),
            Read16(0x112),
            Write16(0x116, 0),
            Read16(0x11c),
            Read16(0x118),
            Read16(0x11e),
            Write16(0x118, 8),
            Read16(0x118),
            Write32(0x120, 0x1000),
            Write32(0x124, 1),
            Write32(0x128, 0x2000),
            Write32(0x12c, 1),
            Write32(0x130, 0x3000),
            Write32(0x134, 1),
            Read32(0x120),
            Read32(0x124),
            Read32(0x128),
            Read32(0x12c),
            Read32(0x130),
            Read32(0x134),
            Read16(0x11e),
            Read8(0x114),
            Write16(0x11c, 1),
            Read16(0x11c),
            Read8(0x114),
            Write8(0x114, 15),
            Read8(0x114),
        ]
    );
}

#[test]
fn invalid_queue_contract_never_enables_or_marks_device_live() {
    use Access::*;
    let config = block_fixture(24);
    for (requested, addresses, notify, ignored, expected) in [
        (
            32,
            QUEUE_RINGS,
            3,
            None,
            AdapterError::Queue(bnix_virtio_block::queue::QueueError::Block(
                bnix_virtio_block::Error::QueueSize,
            )),
        ),
        (
            8,
            [QUEUE_RINGS[0], QUEUE_RINGS[0], QUEUE_RINGS[2]],
            3,
            None,
            AdapterError::Queue(bnix_virtio_block::queue::QueueError::Block(
                bnix_virtio_block::Error::DmaOverlap,
            )),
        ),
        (
            8,
            QUEUE_RINGS,
            4,
            None,
            AdapterError::Register(RegisterError::Notify),
        ),
        (8, QUEUE_RINGS, 3, Some(0x124), AdapterError::QueueReadback),
        (8, QUEUE_RINGS, 3, Some(0x11c), AdapterError::QueueReadback),
    ] {
        let mut bus = Bus::new(0);
        bus.notify_offset = notify;
        bus.ignore_write = ignored;
        let mut adapter =
            BlockConfiguration::discover(&config, BARS, bus, 1.try_into().unwrap()).unwrap();
        let result = init::initialize(&mut adapter, 1.try_into().unwrap(), |io, _| {
            io.configure_split_queue::<2>(requested, addresses, QUEUE_APERTURE)
                .map(|_| ())
        });
        assert_eq!(result, Err(init::Error::Setup(expected)));
        let bus = adapter.bus_mut();
        if ignored != Some(0x11c) {
            assert!(!bus.trace.contains(&Write16(0x11c, 1)));
        }
        assert!(!bus.trace.contains(&Write8(0x114, 15)));
        assert_eq!(bus.status, 139);
    }
}

use crate::read::{
    Error as ReadError, FlushBus, FlushLayout, Flusher, Layout, Reader, RequestBus, WriteBus,
    Writer,
};
use bnix_virtio_block::queue::{QueueError, Submission};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RequestBehavior {
    Good,
    Timeout,
    WrongHead,
    Io,
    FailedNotify,
    FailedPublish,
    Unsupported,
    BadStatus,
    Long,
    Short,
}

const READ_BUFFERS: [u64; 3] = [0x1_0000_3100, 0x1_0000_3500, 0x1_0000_4500];

impl RequestBus for Bus {
    fn flush_deadline(&mut self) -> Result<Option<u64>, ()> {
        let deadline = self.deadline_remaining.map(u64::from);
        self.flush_deadlines.push(deadline);
        Ok(deadline)
    }

    fn flush_deadline_expired(&mut self, deadline: u64) -> Result<bool, ()> {
        assert_eq!(self.flush_deadlines.last(), Some(&Some(deadline)));
        let remaining = self.deadline_remaining.as_mut().ok_or(())?;
        *remaining = remaining.checked_sub(1).ok_or(())?;
        Ok(*remaining == 0)
    }

    fn flush_trace_time(&mut self) -> Option<u64> {
        let tick = self.flush_tick.as_mut()?;
        let stamp = *tick;
        *tick += 25;
        Some(stamp)
    }

    fn report_flush_wait(&mut self, trace: crate::read::FlushWaitTrace) {
        self.flush_reports.push(trace);
    }

    fn publish(
        &mut self,
        submission: &Submission,
        header_address: u64,
        header: [u8; 16],
        status_address: u64,
        pending_status: u8,
    ) -> Result<(), ()> {
        assert_eq!(
            (header_address, status_address),
            (READ_BUFFERS[0], READ_BUFFERS[2])
        );
        assert_eq!(pending_status, 0xff);
        assert_eq!(header[..8], [0; 8]);
        assert_eq!(u64::from_le_bytes(header[8..].try_into().unwrap()), 0);
        assert_eq!(submission.descriptors, [0, 1, 2]);
        assert_eq!(submission.available_slot, self.used % 8);
        assert_eq!(submission.next_available_index, self.used.wrapping_add(1));
        assert_eq!(&submission.encoded[1][..8], &READ_BUFFERS[1].to_le_bytes());
        assert_eq!(&submission.encoded[1][8..12], &4096_u32.to_le_bytes());
        self.trace.push(Access::Publish(
            submission.available_slot,
            submission.next_available_index,
        ));
        self.issued = true;
        Ok(())
    }

    fn used_index(&mut self) -> Result<u16, ()> {
        if self.issued && self.behavior != RequestBehavior::Timeout {
            if self.completion_delay == 0 {
                self.issued = false;
                self.used += 1;
            } else {
                self.completion_delay -= 1;
            }
        }
        self.trace.push(Access::UsedIndex(self.used));
        Ok(self.used)
    }

    fn used_element(&mut self, slot: u16) -> Result<[u8; 8], ()> {
        self.trace.push(Access::UsedElement(slot));
        assert_eq!(slot, (self.used - 1) % 8);
        let head: u32 = if self.behavior == RequestBehavior::WrongHead {
            3
        } else {
            0
        };
        let length: u32 = match (self.status_only, self.behavior) {
            (true, RequestBehavior::Short) => 0,
            (true, RequestBehavior::Long) => 2,
            (true, _) | (false, RequestBehavior::Io) => 1,
            (false, RequestBehavior::Short) => 4096,
            (false, _) => 4097,
        };
        let mut bytes = [0; 8];
        bytes[..4].copy_from_slice(&head.to_le_bytes());
        bytes[4..].copy_from_slice(&length.to_le_bytes());
        Ok(bytes)
    }

    fn request_status(&mut self, address: u64) -> Result<u8, ()> {
        self.trace.push(Access::RequestStatus);
        assert_eq!(address, READ_BUFFERS[2]);
        Ok(match self.behavior {
            RequestBehavior::Io => 1,
            RequestBehavior::Unsupported => 2,
            RequestBehavior::BadStatus => 0xff,
            _ => 0,
        })
    }

    fn copy_payload(&mut self, address: u64, output: &mut [u8]) -> Result<(), ()> {
        self.trace.push(Access::CopyPayload);
        assert_eq!((address, output.len()), (READ_BUFFERS[1], 4096));
        output.fill(0xa5);
        Ok(())
    }
}

fn reader_layout() -> Layout {
    Layout {
        queue_size: 8,
        ring_addresses: QUEUE_RINGS,
        request_addresses: READ_BUFFERS,
        aperture: QUEUE_APERTURE,
    }
}

#[test]
fn pci_reader_checks_buffers_and_copies_only_after_acknowledged_completion() {
    use Access::*;
    let mut adapter =
        BlockConfiguration::discover(&block_fixture(24), BARS, Bus::new(0), 1.try_into().unwrap())
            .unwrap();
    let mut reader = Reader::start(
        &mut adapter,
        reader_layout(),
        1.try_into().unwrap(),
        2.try_into().unwrap(),
    )
    .unwrap();
    let mut output = [0; 4096];
    assert_eq!(
        reader.read(0..1, &mut output[..4095]),
        Err(ReadError::BufferLength)
    );
    assert_eq!(reader.read(0..1, &mut output), Ok(4096));
    assert_eq!(output, [0xa5; 4096]);
    assert_eq!(reader.read(0..1, &mut output), Ok(4096));
    let trace = &adapter.bus_mut().trace;
    let end_init = trace
        .iter()
        .position(|event| *event == Write8(0x114, 15))
        .unwrap();
    assert_eq!(
        &trace[end_init + 1..end_init + 14],
        [
            Read8(0x114),
            Read8(0x114),
            UsedIndex(0),
            Publish(0, 1),
            Write16(0x40c, 0),
            Read8(0x114),
            UsedIndex(0),
            Read8(0x114),
            UsedIndex(1),
            UsedElement(0),
            RequestStatus,
            Read8(0x114),
            CopyPayload,
        ]
    );
}

#[test]
fn pci_reader_freezes_ambiguous_failures_without_touching_destination() {
    for (behavior, expected) in [
        (RequestBehavior::Timeout, ReadError::Timeout),
        (RequestBehavior::FailedNotify, ReadError::Bus(())),
        (
            RequestBehavior::WrongHead,
            ReadError::Queue(QueueError::UsedHead),
        ),
        (
            RequestBehavior::Short,
            ReadError::Queue(QueueError::Block(
                bnix_virtio_block::Error::CompletionLength,
            )),
        ),
    ] {
        let mut bus = Bus::new(0);
        bus.behavior = behavior;
        let mut adapter =
            BlockConfiguration::discover(&block_fixture(24), BARS, bus, 1.try_into().unwrap())
                .unwrap();
        let mut reader = Reader::start(
            &mut adapter,
            reader_layout(),
            1.try_into().unwrap(),
            2.try_into().unwrap(),
        )
        .unwrap();
        let mut output = [0xaa; 4096];
        assert_eq!(reader.read(0..1, &mut output), Err(expected));
        assert_eq!(output, [0xaa; 4096]);
        assert_eq!(
            reader.read(0..1, &mut output),
            Err(ReadError::ResetRequired)
        );
        let trace = &adapter.bus_mut().trace;
        if behavior == RequestBehavior::Timeout {
            assert_eq!(
                trace
                    .iter()
                    .filter(|event| matches!(event, Access::UsedIndex(_)))
                    .count(),
                3
            );
        }
        assert!(!trace.contains(&Access::CopyPayload));
        if behavior == RequestBehavior::WrongHead {
            assert!(!trace.contains(&Access::RequestStatus));
        }
    }
}

#[test]
fn pci_reader_permits_reuse_after_explicit_device_io_error() {
    let mut bus = Bus::new(0);
    bus.behavior = RequestBehavior::Io;
    let mut adapter =
        BlockConfiguration::discover(&block_fixture(24), BARS, bus, 1.try_into().unwrap()).unwrap();
    let mut reader = Reader::start(
        &mut adapter,
        reader_layout(),
        1.try_into().unwrap(),
        2.try_into().unwrap(),
    )
    .unwrap();
    let mut output = [0xaa; 4096];
    for _ in 0..2 {
        assert_eq!(
            reader.read(0..1, &mut output),
            Err(ReadError::Request(bnix_virtio_block::Error::Io))
        );
    }
    assert_eq!(output, [0xaa; 4096]);
    let trace = &adapter.bus_mut().trace;
    assert!(trace.contains(&Access::Publish(1, 2)));
    assert!(!trace.contains(&Access::CopyPayload));
}

use crate::bar::{Assignment, Error as BarError, Width, decode};

fn assigned(words: [u32; 6]) -> [u8; CONFIG_BYTES] {
    let mut config = valid();
    for (index, word) in words.into_iter().enumerate() {
        let start = 0x10 + index * 4;
        config[start..start + 4].copy_from_slice(&word.to_le_bytes());
    }
    config
}

#[test]
fn firmware_bars_decode_exact_32_64_io_and_continuation_slots() {
    let config = assigned([0xf000_2008, 0x0120_000c, 3, 0xc001, 4, 0]);
    let bars = decode(&config).unwrap();
    let Assignment::Memory(first) = bars[0] else {
        panic!("expected 32-bit BAR")
    };
    assert_eq!(
        (first.base(), first.width(), first.prefetchable()),
        (0xf000_2000, Width::Bits32, true)
    );
    let Assignment::Memory(second) = bars[1] else {
        panic!("expected 64-bit BAR")
    };
    assert_eq!(
        (second.base(), second.width(), second.prefetchable()),
        (0x3_0120_0000, Width::Bits64, true)
    );
    assert_eq!(bars[2], Assignment::Continuation { low_slot: 1 });
    assert_eq!(bars[3], Assignment::Io { base: 0xc000 });
    assert_eq!(bars[4], Assignment::Unassigned);
    assert_eq!(bars[5], Assignment::Continuation { low_slot: 4 });

    let bars = decode(&assigned([1, 8, 0, 0, 0, 0])).unwrap();
    assert_eq!(bars, [Assignment::Unassigned; 6]);
}

#[test]
fn malformed_bar_layouts_fail_before_a_mapping_can_be_planned() {
    for (words, error) in [
        ([3, 0, 0, 0, 0, 0], BarError::ReservedIo),
        ([2, 0, 0, 0, 0, 0], BarError::LegacyMemoryType),
        ([6, 0, 0, 0, 0, 0], BarError::ReservedMemoryType),
        ([0, 0, 0, 0, 0, 4], BarError::MissingUpperWord),
    ] {
        assert_eq!(decode(&assigned(words)), Err(error));
    }
    let mut config = assigned([0; 6]);
    assert_eq!(decode(&config[..39]), Err(BarError::Header));
    config[14] = 1;
    assert_eq!(decode(&config), Err(BarError::Header));
}

#[test]
fn checked_bar_aperture_requires_owned_extent_and_rejects_wrapping_ranges() {
    let bars = decode(&assigned([0xffff_f000, 0xffff_f004, u32::MAX, 0, 0, 0])).unwrap();
    let Assignment::Memory(low) = bars[0] else {
        panic!("expected 32-bit BAR")
    };
    let Assignment::Memory(high) = bars[1] else {
        panic!("expected 64-bit BAR")
    };
    assert_eq!(
        low.checked_aperture(4096, 0xffff_f000..0x1_0000_0000),
        Ok(0xffff_f000..0x1_0000_0000)
    );
    assert_eq!(
        low.checked_aperture(4096, 0xffff_f001..0x1_0000_0000),
        Err(BarError::OutsideWindow)
    );
    assert_eq!(
        low.checked_aperture(4096, 0..0xffff_ffff),
        Err(BarError::OutsideWindow)
    );
    assert_eq!(low.checked_aperture(0, 0..u64::MAX), Err(BarError::Extent));
    assert_eq!(
        low.checked_aperture(8192, 0..u64::MAX),
        Err(BarError::Extent)
    );
    assert_eq!(
        high.checked_aperture(4096, 0..u64::MAX),
        Err(BarError::AddressOverflow)
    );
}

use crate::bar::{SizingError, SizingIo, size_memory};

#[derive(Clone, Debug, Eq, PartialEq)]
enum SizingEvent {
    WriteCommand(u16),
    WriteBar(u8, u32),
}

struct SizingFixture {
    command: u16,
    words: [u32; 6],
    initial: [u32; 6],
    masks: [u32; 6],
    reject_disable: bool,
    allow_temporary_memory: bool,
    reject_restore: Option<u8>,
    reject_assignment: Option<u8>,
    events: std::vec::Vec<SizingEvent>,
}

const SIZED_WORDS: [u32; 6] = [0, 0xf000_2000, 0, 0, 0x0120_000c, 3];

impl SizingFixture {
    fn new() -> Self {
        Self {
            command: 0x403,
            words: SIZED_WORDS,
            initial: SIZED_WORDS,
            masks: [0, 0xffff_f000, 0, 0, 0xffff_c00c, u32::MAX],
            reject_disable: false,
            allow_temporary_memory: false,
            reject_restore: None,
            reject_assignment: None,
            events: std::vec::Vec::new(),
        }
    }
}

impl SizingIo for SizingFixture {
    fn command(&mut self) -> u16 {
        self.command
    }

    fn write_command(&mut self, value: u16) {
        self.events.push(SizingEvent::WriteCommand(value));
        if value & 7 != 0 && !self.allow_temporary_memory {
            assert_eq!(self.words, self.initial, "decode would cover damaged BARs");
        }
        if !self.reject_disable || value & 7 != 0 {
            self.command = value;
        }
    }

    fn bar_word(&mut self, slot: u8) -> u32 {
        let slot = usize::from(slot);
        if self.words[slot] == u32::MAX {
            self.masks[slot]
        } else {
            self.words[slot]
        }
    }

    fn write_bar_word(&mut self, slot: u8, value: u32) {
        assert_eq!(self.command & 7, 0);
        self.events.push(SizingEvent::WriteBar(slot, value));
        if self.reject_assignment == Some(slot) && value != self.initial[usize::from(slot)] {
            return;
        }
        if value == u32::MAX || self.reject_restore != Some(slot) {
            self.words[usize::from(slot)] = value;
        }
    }
}

#[test]
fn sizes_32_bit_and_64_bit_bars_then_restores_exact_config() {
    use SizingEvent::*;
    let mut fixture = SizingFixture::new();
    let result = size_memory(&mut fixture, &assigned(SIZED_WORDS)).unwrap();
    assert_eq!(result[1].unwrap().bytes, 4096);
    assert_eq!(result[4].unwrap().bytes, 16384);
    assert_eq!(result[5], None);
    assert_eq!(fixture.words, SIZED_WORDS);
    assert_eq!(fixture.command, 0x403);
    assert_eq!(
        fixture.events,
        [
            WriteCommand(0x400),
            WriteBar(1, u32::MAX),
            WriteBar(1, SIZED_WORDS[1]),
            WriteBar(4, u32::MAX),
            WriteBar(5, u32::MAX),
            WriteBar(5, SIZED_WORDS[5]),
            WriteBar(4, SIZED_WORDS[4]),
            WriteCommand(0x403),
        ]
    );
}

#[test]
fn rejects_live_or_stale_endpoints_and_failed_decode_disable() {
    let config = assigned(SIZED_WORDS);
    let mut fixture = SizingFixture::new();
    fixture.command |= 4;
    assert_eq!(
        size_memory(&mut fixture, &config),
        Err(SizingError::BusMasterEnabled)
    );
    assert!(fixture.events.is_empty());

    let mut fixture = SizingFixture::new();
    fixture.words[1] += 4096;
    assert_eq!(
        size_memory(&mut fixture, &config),
        Err(SizingError::StaleSnapshot)
    );
    assert!(fixture.events.is_empty());

    let mut fixture = SizingFixture::new();
    fixture.reject_disable = true;
    assert_eq!(
        size_memory(&mut fixture, &config),
        Err(SizingError::DisableFailed)
    );
    assert_eq!(
        fixture.events,
        [
            SizingEvent::WriteCommand(0x400),
            SizingEvent::WriteCommand(0x403)
        ]
    );
}

#[test]
fn restores_on_invalid_masks_but_never_reenables_decode_after_bad_restore() {
    let config = assigned(SIZED_WORDS);
    for (slot, mask) in [(1, 0), (4, 0xffff_b00c), (4, 0xffff_c000)] {
        let mut fixture = SizingFixture::new();
        fixture.masks[slot] = mask;
        assert_eq!(
            size_memory(&mut fixture, &config),
            Err(SizingError::InvalidMask { slot: slot as u8 })
        );
        assert_eq!(fixture.words, SIZED_WORDS);
        assert_eq!(fixture.command, 0x403);
    }
    let mut fixture = SizingFixture::new();
    fixture.reject_restore = Some(5);
    assert_eq!(
        size_memory(&mut fixture, &config),
        Err(SizingError::BarRestore { slot: 5 })
    );
    assert_eq!(fixture.words[4], SIZED_WORDS[4]);
    assert_eq!(fixture.command, 0x400);
    assert!(!fixture.events.contains(&SizingEvent::WriteCommand(0x403)));
}

#[test]
fn sizes_fresh_unassigned_memory_without_assigning_or_touching_io() {
    use crate::bar::{MemoryBarSize, size_unassigned_memory};

    let words = [1, 0, 0, 0, 12, 0];
    let mut fixture = SizingFixture::new();
    fixture.command = 0;
    fixture.words = words;
    fixture.initial = words;
    let sized = size_unassigned_memory(&mut fixture, &assigned(words)).unwrap();
    assert_eq!(
        sized[1],
        Some(MemoryBarSize {
            width: Width::Bits32,
            bytes: 4096,
            prefetchable: false
        })
    );
    assert_eq!(
        sized[4],
        Some(MemoryBarSize {
            width: Width::Bits64,
            bytes: 16384,
            prefetchable: true
        })
    );
    for slot in [0, 2, 3, 5] {
        assert_eq!(sized[slot], None);
    }
    assert!(
        !fixture
            .events
            .iter()
            .any(|op| matches!(op, SizingEvent::WriteBar(0, _)))
    );
    assert_eq!(fixture.command, 0);
    assert_eq!(fixture.words, words);
}

#[test]
fn hot_added_sizing_rejects_existing_assignment_and_enabled_decode_without_writes() {
    use crate::bar::size_unassigned_memory;

    let mut fixture = SizingFixture::new();
    assert_eq!(
        size_unassigned_memory(&mut fixture, &assigned(SIZED_WORDS)),
        Err(SizingError::AlreadyAssigned)
    );
    let words = [0, 0, 0, 0, 12, 0];
    fixture.words = words;
    fixture.initial = words;
    assert_eq!(
        size_unassigned_memory(&mut fixture, &assigned(words)),
        Err(SizingError::DecodeEnabled)
    );
    assert!(fixture.events.is_empty());
}

use crate::bridge::{Error as BridgeError, Width as BridgeWidth};

fn bridge_fixture(command: u16, words: [u32; 4]) -> [u8; CONFIG_BYTES] {
    let mut config = valid();
    config[4..6].copy_from_slice(&command.to_le_bytes());
    config[10..12].copy_from_slice(&[4, 6]);
    config[14] = 0x81;
    for (index, word) in words.into_iter().enumerate() {
        let start = 0x20 + index * 4;
        config[start..start + 4].copy_from_slice(&word.to_le_bytes());
    }
    config
}

#[test]
fn bridge_decodes_captured_q35_firmware_reservations() {
    let bridge = bridge_fixture(7, [0x8000_8000, 0x0001_0001, 0xc0, 0xc0]);
    let windows = crate::bridge::decode(&bridge).unwrap();
    let memory = windows.non_prefetchable.unwrap();
    let prefetch = windows.prefetchable.unwrap();
    assert!(windows.memory_decode_enabled);
    assert_eq!(
        (memory.range(), memory.width()),
        (0x8000_0000..0x8010_0000, BridgeWidth::Bits32)
    );
    assert_eq!(
        (prefetch.range(), prefetch.width()),
        (0xc0_0000_0000..0xc0_0010_0000, BridgeWidth::Bits64)
    );
    assert!(prefetch.contains(0xc0_0000_0000..0xc0_0010_0000));
    assert!(prefetch.contains(0xc0_000f_ffff..0xc0_0010_0000));
    assert!(!prefetch.contains(0xc0_000f_ffff..0xc0_0010_0001));
    assert!(!prefetch.contains(0xc0_0010_0000..0xc0_0010_0000));
    assert!(!memory.contains(0x7fff_ffff..0x8000_0000));
}

#[test]
fn bridge_separates_forwarding_from_programmed_and_closed_windows() {
    let control = bridge_fixture(7, [0x0000_fff0, 0x1ff1_0001, 0xc0, 0xc0]);
    let windows = crate::bridge::decode(&control).unwrap();
    assert!(windows.memory_decode_enabled);
    assert_eq!(windows.non_prefetchable, None);
    assert_eq!(
        windows.prefetchable.unwrap().range(),
        0xc0_0000_0000..0xc0_2000_0000
    );

    let config = bridge_fixture(4, [0xfff0_fff0, 0x1230_1230, u32::MAX, u32::MAX]);
    let windows = crate::bridge::decode(&config).unwrap();
    assert!(!windows.memory_decode_enabled);
    assert_eq!(
        windows.non_prefetchable.unwrap().range(),
        0xfff0_0000..0x1_0000_0000
    );
    let prefetch = windows.prefetchable.unwrap();
    assert_eq!(
        (prefetch.range(), prefetch.width()),
        (0x1230_0000..0x1240_0000, BridgeWidth::Bits32)
    );

    let config = bridge_fixture(2, [0, 0xfff1_fff1, 3, 2]);
    assert_eq!(crate::bridge::decode(&config).unwrap().prefetchable, None);
}

#[test]
fn bridge_preserves_upper_address_bits_and_rejects_width_mismatch_or_wrap() {
    let cross_boundary = bridge_fixture(2, [0, 0x0001_fff1, 2, 3]);
    assert_eq!(
        crate::bridge::decode(&cross_boundary)
            .unwrap()
            .prefetchable
            .unwrap()
            .range(),
        0x2_fff0_0000..0x3_0010_0000
    );

    for (words, error) in [
        ([0x0000_0001, 0, 0, 0], BridgeError::MemoryEncoding),
        ([0, 0x0001_0000, 0, 0], BridgeError::PrefetchEncoding),
        ([0, 0x0002_0002, 0, 0], BridgeError::PrefetchEncoding),
        (
            [0, 0xfff1_fff1, u32::MAX, u32::MAX],
            BridgeError::AddressOverflow,
        ),
    ] {
        assert_eq!(crate::bridge::decode(&bridge_fixture(2, words)), Err(error));
    }
    let mut config = bridge_fixture(2, [0; 4]);
    assert_eq!(
        crate::bridge::decode(&config[..0x2f]),
        Err(BridgeError::Header)
    );
    config[14] = 0;
    assert_eq!(crate::bridge::decode(&config), Err(BridgeError::Header));
}

use crate::bar::{
    MemoryBarSize,
    assignment::{self, Error as PlacementError, Placement},
};

fn unassigned_fixture(words: [u32; 6]) -> SizingFixture {
    let mut fixture = SizingFixture::new();
    fixture.command = 0;
    fixture.words = words;
    fixture.initial = words;
    fixture
}

#[test]
fn places_aligned_bars_by_type_and_restores_the_whole_configuration() {
    let words = [0, 0, 0, 0, 12, 0];
    let config = assigned(words);
    let bridge =
        crate::bridge::decode(&bridge_fixture(7, [0x8000_8000, 0x0001_0001, 0xc0, 0xc0])).unwrap();
    let mut sizes = [None; 6];
    sizes[0] = Some(MemoryBarSize {
        width: Width::Bits32,
        prefetchable: false,
        bytes: 4096,
    });
    sizes[1] = Some(MemoryBarSize {
        width: Width::Bits32,
        prefetchable: false,
        bytes: 65536,
    });
    sizes[4] = Some(MemoryBarSize {
        width: Width::Bits64,
        prefetchable: true,
        bytes: 16384,
    });
    let mut fixture = unassigned_fixture(words);
    let placed = assignment::verify_temporary(&mut fixture, &config, sizes, bridge).unwrap();
    assert_eq!(
        placed[1],
        Some(Placement {
            base: 0x8000_0000,
            end: 0x8001_0000,
            width: Width::Bits32
        })
    );
    assert_eq!(
        placed[0],
        Some(Placement {
            base: 0x8001_0000,
            end: 0x8001_1000,
            width: Width::Bits32
        })
    );
    assert_eq!(
        placed[4],
        Some(Placement {
            base: 0xc0_0000_0000,
            end: 0xc0_0000_4000,
            width: Width::Bits64
        })
    );
    assert_eq!(placed[5], None);
    assert_eq!(fixture.words, words);
    assert_eq!(fixture.command, 0);
    assert!(fixture.events.contains(&SizingEvent::WriteBar(5, 0xc0)));
    assert!(fixture.events.contains(&SizingEvent::WriteBar(5, 0)));
    assert!(
        !fixture
            .events
            .iter()
            .any(|event| matches!(event, SizingEvent::WriteCommand(_)))
    );
}

#[test]
fn rejects_closed_overfilled_or_wrong_class_windows_without_assignment_writes() {
    let words = [0, 0, 0, 0, 12, 0];
    let config = assigned(words);
    let mut fixture = unassigned_fixture(words);
    let mut sizes = [None; 6];
    sizes[1] = Some(MemoryBarSize {
        width: Width::Bits32,
        prefetchable: false,
        bytes: 2 << 20,
    });
    let closed =
        crate::bridge::decode(&bridge_fixture(7, [0x0000_fff0, 0x0001_0001, 0xc0, 0xc0])).unwrap();
    assert_eq!(
        assignment::verify_temporary(&mut fixture, &config, sizes, closed),
        Err(PlacementError::WindowUnavailable {
            prefetchable: false
        })
    );
    let small =
        crate::bridge::decode(&bridge_fixture(7, [0x8000_8000, 0x0001_0001, 0xc0, 0xc0])).unwrap();
    assert_eq!(
        assignment::verify_temporary(&mut fixture, &config, sizes, small),
        Err(PlacementError::OutsideWindow { slot: 1 })
    );
    sizes[1].as_mut().unwrap().prefetchable = true;
    assert_eq!(
        assignment::verify_temporary(&mut fixture, &config, sizes, small),
        Err(PlacementError::InvalidSize { slot: 1 })
    );
    sizes[1] = None;
    sizes[5] = Some(MemoryBarSize {
        width: Width::Bits32,
        prefetchable: false,
        bytes: 4096,
    });
    assert_eq!(
        assignment::verify_temporary(&mut fixture, &config, sizes, small),
        Err(PlacementError::InvalidSize { slot: 5 })
    );
    assert!(fixture.events.is_empty());
}

#[test]
fn restores_after_partial_64_bit_assignment_readback_failure() {
    let words = [0, 0, 0, 0, 12, 0];
    let config = assigned(words);
    let mut fixture = unassigned_fixture(words);
    fixture.reject_assignment = Some(5);
    let mut sizes = [None; 6];
    sizes[1] = Some(MemoryBarSize {
        width: Width::Bits32,
        prefetchable: false,
        bytes: 4096,
    });
    sizes[4] = Some(MemoryBarSize {
        width: Width::Bits64,
        prefetchable: true,
        bytes: 16384,
    });
    let bridge =
        crate::bridge::decode(&bridge_fixture(7, [0x8000_8000, 0x0001_0001, 0xc0, 0xc0])).unwrap();
    assert_eq!(
        assignment::verify_temporary(&mut fixture, &config, sizes, bridge),
        Err(PlacementError::Readback { slot: 5 })
    );
    assert_eq!(fixture.words, words);
    assert_eq!(fixture.command, 0);
    assert!(
        fixture
            .events
            .contains(&SizingEvent::WriteBar(1, 0x8000_0000))
    );
    assert!(fixture.events.contains(&SizingEvent::WriteBar(1, 0)));
}

#[test]
fn temporary_memory_decode_closes_and_restores_bars_even_when_operation_fails() {
    use SizingEvent::*;
    let words = [0, 0, 0, 0, 12, 0];
    let mut fixture = unassigned_fixture(words);
    fixture.allow_temporary_memory = true;
    let mut sizes = [None; 6];
    sizes[1] = Some(MemoryBarSize {
        width: Width::Bits32,
        prefetchable: false,
        bytes: 4096,
    });
    let bridge =
        crate::bridge::decode(&bridge_fixture(7, [0x8000_8000, 0x0001_0001, 0xc0, 0xc0])).unwrap();
    let result = assignment::with_temporary(
        &mut fixture,
        &assigned(words),
        sizes,
        bridge,
        |lease, ranges| {
            assert_eq!(ranges[1].unwrap().base, 0x8000_0000);
            lease.with_decode(|| Err::<(), _>("probe failed"))
        },
    );
    assert_eq!(result, Ok(Ok(Err("probe failed"))));
    assert_eq!(fixture.words, words);
    assert_eq!(fixture.command, 0);
    assert_eq!(
        fixture.events,
        [
            WriteBar(1, 0x8000_0000),
            WriteCommand(2),
            WriteCommand(0),
            WriteBar(1, 0)
        ]
    );
}

#[test]
fn common_probe_verifies_widths_and_restores_selector_before_reset() {
    use crate::common_probe;
    use Access::*;
    let registers = Registers::new(Transport::discover(&valid(), BARS).unwrap()).unwrap();
    let mut bus = Bus::new(0);
    bus.queue_size = 8;
    let observed =
        common_probe::inspect(&mut bus, registers.common, 1.try_into().unwrap()).unwrap();
    assert_eq!(
        (
            observed.queues,
            observed.queue_size,
            observed.feature_page_one
        ),
        (1, 8, 1)
    );
    assert_eq!(
        bus.trace,
        [
            Read8(0x114),
            Read16(0x112),
            Read16(0x116),
            Read16(0x118),
            Read16(0x11c),
            Read32(0x100),
            Write32(0x100, 1),
            Read32(0x104),
            Write32(0x100, 0),
            Read32(0x100),
            Write8(0x114, 0),
            Read8(0x114)
        ]
    );
}

#[test]
fn common_probe_closes_selector_and_resets_after_failure_with_bounded_polling() {
    use crate::common_probe;
    use Access::*;
    let registers = Registers::new(Transport::discover(&valid(), BARS).unwrap()).unwrap();
    let mut bus = Bus::new(3);
    assert_eq!(
        common_probe::inspect(&mut bus, registers.common, 2.try_into().unwrap()),
        Err(common_probe::Error::Bus(()))
    );
    assert_eq!(
        &bus.trace[bus.trace.len() - 4..],
        [
            Write32(0x100, 0),
            Read32(0x100),
            Write8(0x114, 0),
            Read8(0x114)
        ]
    );
    let mut bus = Bus::new(4);
    assert_eq!(
        common_probe::inspect(&mut bus, registers.common, 2.try_into().unwrap()),
        Err(common_probe::Error::ResetTimeout)
    );
    assert_eq!(
        &bus.trace[bus.trace.len() - 3..],
        [Write8(0x114, 0), Read8(0x114), Read8(0x114)]
    );
    let mut bus = Bus::new(0);
    bus.status = 15;
    assert_eq!(
        common_probe::inspect(&mut bus, registers.common, 1.try_into().unwrap()),
        Err(common_probe::Error::InitialStatus(15))
    );
    assert_eq!(bus.trace, [Read8(0x114)]);
}

#[test]
fn polling_dma_command_restores_original_and_never_rewrites_bars_under_decode() {
    use SizingEvent::*;
    let words = [0, 0, 0, 0, 12, 0];
    let mut sizes = [None; 6];
    sizes[1] = Some(MemoryBarSize {
        width: Width::Bits32,
        prefetchable: false,
        bytes: 4096,
    });
    let bridge =
        crate::bridge::decode(&bridge_fixture(7, [0x8000_8000, 0x0001_0001, 0xc0, 0xc0])).unwrap();
    for reject in [false, true] {
        let mut fixture = unassigned_fixture(words);
        fixture.command = 0x40;
        fixture.allow_temporary_memory = true;
        fixture.reject_disable = reject;
        let result = assignment::with_temporary(
            &mut fixture,
            &assigned(words),
            sizes,
            bridge,
            |lease, _| lease.with_bus_master(|| Err::<(), _>("DMA quarantined")),
        );
        if reject {
            assert_eq!(result, Err(assignment::Error::CommandChanged));
            assert_eq!(fixture.command, 0x446);
            assert_eq!(
                fixture.events,
                [
                    WriteBar(1, 0x8000_0000),
                    WriteCommand(0x446),
                    WriteCommand(0x40)
                ]
            );
        } else {
            assert_eq!(result, Ok(Ok(Err("DMA quarantined"))));
            assert_eq!(fixture.command, 0x40);
            assert_eq!(
                fixture.events,
                [
                    WriteBar(1, 0x8000_0000),
                    WriteCommand(0x446),
                    WriteCommand(0x40),
                    WriteBar(1, 0)
                ]
            );
        }
    }
}

#[test]
fn pci_read_only_reader_rejects_writable_media_before_queue_programming() {
    use Access::*;
    use bnix_virtio_block::init::Error::Setup;
    let attempts = 2.try_into().unwrap();
    let mut bus = Bus::new(0);
    bus.offered_low &= !(1 << 5);
    let mut adapter =
        BlockConfiguration::discover(&block_fixture(24), BARS, bus, attempts).unwrap();
    let result = Reader::start_read_only(&mut adapter, reader_layout(), attempts, attempts);
    assert!(matches!(
        result,
        Err(Setup(crate::block::Error::WritableDevice))
    ));
    assert!(!adapter.bus_mut().trace.iter().any(|event| matches!(
        event,
        Write16(0x118 | 0x11c, _) | Write32(0x120..=0x134, _) | Write8(0x114, 15)
    )));

    let mut adapter =
        BlockConfiguration::discover(&block_fixture(24), BARS, Bus::new(0), attempts).unwrap();
    let mut reader =
        Reader::start_read_only(&mut adapter, reader_layout(), attempts, attempts).unwrap();
    let mut output = [0u8; 4096];
    assert_eq!(reader.read(0..1, &mut output), Ok(4096));
    assert_eq!(adapter.reset(attempts), Ok(()));
    assert_eq!(adapter.bus_mut().status, 0);
    adapter.bus_mut().mode = 4;
    assert_eq!(
        adapter.reset(attempts),
        Err(crate::block::Error::ResetTimeout)
    );
    let trace = &adapter.bus_mut().trace;
    assert_eq!(
        &trace[trace.len() - 3..],
        [Write8(0x114, 0), Read8(0x114), Read8(0x114)]
    );
}

impl FlushBus for Bus {
    fn publish_flush(
        &mut self,
        submission: &Submission<2>,
        header_address: u64,
        header: [u8; 16],
        status_address: u64,
        pending_status: u8,
    ) -> Result<(), ()> {
        assert_eq!(
            (header_address, status_address),
            (READ_BUFFERS[0], READ_BUFFERS[2])
        );
        assert_eq!(pending_status, 0xff);
        assert_eq!(header, [4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(submission.descriptors, [0, 1]);
        assert_eq!(submission.available_slot, self.used % 8);
        assert_eq!(submission.next_available_index, self.used.wrapping_add(1));
        assert_eq!(
            submission.encoded,
            [
                [0, 0x31, 0, 0, 1, 0, 0, 0, 16, 0, 0, 0, 1, 0, 1, 0],
                [0, 0x45, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0],
            ]
        );
        self.trace.push(Access::PublishFlush(
            submission.available_slot,
            submission.next_available_index,
        ));
        self.status_only = true;
        if self.reject_flush_completion {
            self.behavior = RequestBehavior::Io;
        }
        self.issued = true;
        if self.behavior == RequestBehavior::FailedPublish {
            Err(())
        } else {
            Ok(())
        }
    }
}

fn flush_layout() -> FlushLayout {
    FlushLayout {
        queue_size: 8,
        ring_addresses: QUEUE_RINGS,
        request_addresses: [READ_BUFFERS[0], READ_BUFFERS[2]],
        aperture: QUEUE_APERTURE,
    }
}

#[test]
fn pci_flush_does_not_initialize_a_queue_without_feature_acceptance() {
    use Access::*;
    let once = 1.try_into().unwrap();
    for (offered, expected) in [
        (0x46, init::Error::MissingFlush),
        (0x266, init::Error::ReadOnlyDevice),
    ] {
        let mut bus = Bus::new(0);
        bus.offered_low = offered;
        let mut adapter =
            BlockConfiguration::discover(&block_fixture(24), BARS, bus, once).unwrap();
        assert_eq!(
            Flusher::start(&mut adapter, flush_layout(), once, once).err(),
            Some(expected)
        );
        assert!(!adapter.bus_mut().trace.iter().any(|event| matches!(
            event,
            Write16(0x118 | 0x11c, _) | Write32(0x120..=0x134, _) | Write8(0x114, 15)
        )));
    }
}

#[test]
fn pending_barrier_preserves_one_doorbell_and_the_original_poll_limit() {
    use core::ops::ControlFlow;
    for finish in [false, true] {
        let attempts = 2.try_into().unwrap();
        let mut bus = Bus::new(0);
        bus.offered_low = 0x246;
        bus.flush_tick = Some(100);
        bus.completion_delay = if finish { 1 } else { 2 };
        let mut adapter =
            BlockConfiguration::discover(&block_fixture(24), BARS, bus, attempts).unwrap();
        let mut flusher = Flusher::start(&mut adapter, flush_layout(), attempts, attempts).unwrap();
        let flight = flusher.begin_flush().unwrap();
        let ControlFlow::Continue(flight) = flight.poll() else {
            panic!("first observation must still be pending");
        };
        if finish {
            assert!(matches!(flight.poll(), ControlFlow::Break(Ok(()))));
        } else {
            assert_eq!(flight.wait(), Err(ReadError::Timeout));
            assert_eq!(flusher.flush(), Err(ReadError::ResetRequired));
        }
        let bus = adapter.bus_mut();
        assert_eq!(bus.flush_reports.len(), 1);
        assert_eq!(bus.flush_reports[0].polls, 2);
        assert_eq!(
            bus.trace
                .iter()
                .filter(|e| **e == Access::Write16(0x40c, 0))
                .count(),
            1
        );
    }
}

#[test]
fn abandoned_barrier_keeps_the_session_frozen_without_a_terminal_receipt() {
    let attempts = 2.try_into().unwrap();
    let mut bus = Bus::new(0);
    bus.offered_low = 0x246;
    bus.flush_tick = Some(100);
    let mut adapter =
        BlockConfiguration::discover(&block_fixture(24), BARS, bus, attempts).unwrap();
    let mut flusher = Flusher::start(&mut adapter, flush_layout(), attempts, attempts).unwrap();
    {
        let _unfinished = flusher.begin_flush().unwrap();
    }
    assert_eq!(flusher.flush(), Err(ReadError::ResetRequired));
    assert!(adapter.bus_mut().flush_reports.is_empty());
}

#[test]
fn pci_flush_publishes_two_descriptors_and_checks_one_status_byte() {
    use Access::*;
    let attempts = 2.try_into().unwrap();
    let mut bus = Bus::new(0);
    bus.offered_low = 0x246;
    let mut adapter =
        BlockConfiguration::discover(&block_fixture(24), BARS, bus, attempts).unwrap();
    let mut flusher = Flusher::start(&mut adapter, flush_layout(), attempts, attempts).unwrap();
    assert_eq!(flusher.flush(), Ok(()));
    assert_eq!(flusher.flush(), Ok(()));
    let trace = &adapter.bus_mut().trace;
    let end_init = trace
        .iter()
        .position(|event| *event == Write8(0x114, 15))
        .unwrap();
    assert!(trace.contains(&Write32(0x10c, 0x246)));
    assert_eq!(
        &trace[end_init + 1..end_init + 13],
        [
            Read8(0x114),
            Read8(0x114),
            UsedIndex(0),
            PublishFlush(0, 1),
            Write16(0x40c, 0),
            Read8(0x114),
            UsedIndex(0),
            Read8(0x114),
            UsedIndex(1),
            UsedElement(0),
            RequestStatus,
            Read8(0x114),
        ]
    );
    assert!(trace.contains(&PublishFlush(1, 2)));
    assert!(!trace.contains(&CopyPayload));
}

#[test]
fn pci_flush_requires_reset_after_device_or_transport_failure() {
    use bnix_virtio_block::Error as BlockError;
    let attempts = 2.try_into().unwrap();
    for (behavior, expected) in [
        (RequestBehavior::Timeout, ReadError::Timeout),
        (RequestBehavior::FailedNotify, ReadError::Bus(())),
        (RequestBehavior::FailedPublish, ReadError::Bus(())),
        (
            RequestBehavior::WrongHead,
            ReadError::Queue(QueueError::UsedHead),
        ),
        (
            RequestBehavior::Short,
            ReadError::Queue(QueueError::Block(BlockError::CompletionLength)),
        ),
        (
            RequestBehavior::Long,
            ReadError::Queue(QueueError::Block(BlockError::CompletionLength)),
        ),
        (
            RequestBehavior::BadStatus,
            ReadError::Queue(QueueError::Block(BlockError::Status)),
        ),
        (RequestBehavior::Io, ReadError::Request(BlockError::Io)),
        (
            RequestBehavior::Unsupported,
            ReadError::Request(BlockError::Unsupported),
        ),
    ] {
        let mut bus = Bus::new(0);
        bus.offered_low = 0x246;
        bus.behavior = behavior;
        let mut adapter =
            BlockConfiguration::discover(&block_fixture(24), BARS, bus, attempts).unwrap();
        let mut flusher = Flusher::start(&mut adapter, flush_layout(), attempts, attempts).unwrap();
        assert_eq!(flusher.flush(), Err(expected));
        assert_eq!(flusher.flush(), Err(ReadError::ResetRequired));
        let trace = &adapter.bus_mut().trace;
        assert_eq!(
            trace
                .iter()
                .filter(|event| matches!(event, Access::PublishFlush(_, _)))
                .count(),
            1
        );
        assert!(!trace.contains(&Access::CopyPayload));
        if behavior == RequestBehavior::Timeout {
            assert_eq!(
                &trace[trace.len() - 4..],
                [
                    Access::Read8(0x114),
                    Access::UsedIndex(0),
                    Access::Read8(0x114),
                    Access::UsedIndex(0)
                ],
            );
        }
        if behavior == RequestBehavior::WrongHead {
            assert!(!trace.contains(&Access::RequestStatus));
        }
    }
}

#[test]
fn pci_flush_trace_keeps_completion_timeout_and_device_error_distinct() {
    use crate::read::{FlushTimeoutCause, FlushWaitResult, FlushWaitTrace};
    use bnix_virtio_block::Error as BlockError;
    let attempts = 2.try_into().unwrap();
    for (behavior, verdict, outcome, used_last, status) in [
        (
            RequestBehavior::Good,
            Ok(()),
            FlushWaitResult::Complete,
            Some(1),
            Some(0),
        ),
        (
            RequestBehavior::Io,
            Err(ReadError::Request(BlockError::Io)),
            FlushWaitResult::RequestError,
            Some(1),
            Some(1),
        ),
        (
            RequestBehavior::Timeout,
            Err(ReadError::Timeout),
            FlushWaitResult::Timeout,
            Some(0),
            None,
        ),
    ] {
        let mut bus = Bus::new(0);
        bus.offered_low = 0x246;
        bus.behavior = behavior;
        bus.flush_tick = Some(100);
        let mut adapter =
            BlockConfiguration::discover(&block_fixture(24), BARS, bus, attempts).unwrap();
        let mut flusher = Flusher::start(&mut adapter, flush_layout(), attempts, attempts).unwrap();
        assert_eq!(flusher.flush(), verdict);
        if behavior != RequestBehavior::Good {
            assert_eq!(flusher.flush(), Err(ReadError::ResetRequired));
        }
        assert_eq!(
            adapter.bus_mut().flush_reports,
            [FlushWaitTrace {
                begin: 100,
                end: Some(125),
                deadline: None,
                deadline_resampled: false,
                polls: 2,
                used_start: 0,
                used_last,
                status,
                result: outcome,
                timeout: (outcome == FlushWaitResult::Timeout)
                    .then_some(FlushTimeoutCause::PollLimit),
            }]
        );
    }
}

#[test]
fn clock_backed_flush_observes_deadline_and_preserves_terminal_results() {
    use bnix_virtio_block::Error as BlockError;
    let attempts = 2.try_into().unwrap();
    for (behavior, ticks, verdict) in [
        (RequestBehavior::Good, 5, Ok(())),
        (
            RequestBehavior::Io,
            5,
            Err(ReadError::Request(BlockError::Io)),
        ),
        (RequestBehavior::Good, 1, Err(ReadError::Timeout)),
        (RequestBehavior::Timeout, 3, Err(ReadError::Timeout)),
        (RequestBehavior::Timeout, 0, Err(ReadError::Bus(()))),
    ] {
        let mut bus = Bus::new(0);
        bus.offered_low = 0x246;
        bus.behavior = behavior;
        bus.completion_delay = 3;
        bus.deadline_remaining = Some(ticks);
        let mut adapter =
            BlockConfiguration::discover(&block_fixture(24), BARS, bus, attempts).unwrap();
        let mut flusher = Flusher::start(&mut adapter, flush_layout(), attempts, attempts).unwrap();
        let success = verdict.is_ok();
        assert_eq!(flusher.flush(), verdict);
        if !success {
            assert_eq!(flusher.flush(), Err(ReadError::ResetRequired));
        }
        assert!(!adapter.bus_mut().trace.contains(&Access::CopyPayload));
    }
}

#[test]
fn completion_published_at_deadline_observation_is_checked_once() {
    use crate::read::{FlushTimeoutCause, FlushWaitResult};
    use bnix_virtio_block::Error as BlockError;
    let attempts = 2.try_into().unwrap();
    for (behavior, verdict, cause) in [
        (RequestBehavior::Good, Ok(()), None),
        (
            RequestBehavior::Io,
            Err(ReadError::Request(BlockError::Io)),
            None,
        ),
        (
            RequestBehavior::Timeout,
            Err(ReadError::Timeout),
            Some(FlushTimeoutCause::Deadline),
        ),
    ] {
        let mut bus = Bus::new(0);
        bus.offered_low = 0x246;
        bus.behavior = behavior;
        bus.completion_delay = 1;
        bus.deadline_remaining = Some(1);
        bus.flush_tick = Some(100);
        let mut adapter =
            BlockConfiguration::discover(&block_fixture(24), BARS, bus, attempts).unwrap();
        let mut flusher = Flusher::start(&mut adapter, flush_layout(), attempts, attempts).unwrap();
        let failed = verdict.is_err();
        assert_eq!(flusher.flush(), verdict);
        if failed {
            assert_eq!(flusher.flush(), Err(ReadError::ResetRequired));
        }
        let report = adapter.bus_mut().flush_reports[0];
        assert_eq!(report.polls, 1);
        assert_eq!(report.deadline, Some(1));
        assert!(report.deadline_resampled);
        assert_eq!(report.timeout, cause);
        assert_eq!(report.result == FlushWaitResult::Timeout, cause.is_some());
        assert!(!adapter.bus_mut().trace.contains(&Access::CopyPayload));
    }
}

impl WriteBus for Bus {
    fn publish_write(
        &mut self,
        submission: &Submission,
        addresses: [u64; 3],
        header: [u8; 16],
        payload: &[u8],
        pending_status: u8,
    ) -> Result<(), Self::Error> {
        assert_eq!(addresses, READ_BUFFERS);
        assert_eq!(pending_status, 0xff);
        assert_eq!(header, [1, 0, 0, 0, 0, 0, 0, 0, 8, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(payload, &[0x5a; 4096]);
        assert_eq!(submission.descriptors, [0, 1, 2]);
        assert_eq!(submission.available_slot, self.used % 8);
        assert_eq!(submission.next_available_index, self.used.wrapping_add(1));
        assert_eq!(
            submission.encoded,
            [
                [0, 0x31, 0, 0, 1, 0, 0, 0, 16, 0, 0, 0, 1, 0, 1, 0],
                [0, 0x35, 0, 0, 1, 0, 0, 0, 0, 16, 0, 0, 1, 0, 2, 0],
                [0, 0x45, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0],
            ]
        );
        self.trace.push(Access::PublishWrite(
            submission.available_slot,
            submission.next_available_index,
        ));
        self.status_only = true;
        self.issued = true;
        Ok(())
    }
}

#[test]
fn pci_writer_allows_fingerprint_reads_then_completes_write_before_flush() {
    use Access::*;
    let mut bus = Bus::new(0);
    bus.offered_low = 0x246;
    let attempts = 2.try_into().unwrap();
    let mut adapter =
        BlockConfiguration::discover(&block_fixture(24), BARS, bus, attempts).unwrap();
    let mut writer = Writer::start(&mut adapter, reader_layout(), attempts, attempts).unwrap();
    let mut readback = [0; 4096];
    assert_eq!(writer.read(0..1, &mut readback), Ok(4096));
    assert_eq!(readback, [0xa5; 4096]);
    assert_eq!(
        writer.write_and_flush(1..2, &[]),
        Err(ReadError::BufferLength)
    );
    assert_eq!(writer.write_and_flush(1..2, &[0x5a; 4096]), Ok(()));
    let trace = &adapter.bus_mut().trace;
    let write = trace
        .iter()
        .position(|event| *event == PublishWrite(1, 2))
        .unwrap();
    let flush = trace
        .iter()
        .position(|event| *event == PublishFlush(2, 3))
        .unwrap();
    assert!(trace[..write].contains(&CopyPayload));
    assert_eq!(
        &trace[write + 1..flush],
        [
            Write16(0x40c, 0),
            Read8(0x114),
            UsedIndex(2),
            UsedElement(1),
            RequestStatus,
            Read8(0x114),
            Read8(0x114),
            UsedIndex(2)
        ]
    );
    assert_eq!(
        &trace[flush + 1..],
        [
            Write16(0x40c, 0),
            Read8(0x114),
            UsedIndex(3),
            UsedElement(2),
            RequestStatus,
            Read8(0x114)
        ]
    );
}

#[test]
fn pci_writer_withholds_flush_after_failed_write_and_freezes_after_failed_flush() {
    use bnix_virtio_block::Error as BlockError;
    let attempts = 2.try_into().unwrap();
    for (behavior, fail_flush, wanted) in [
        (
            RequestBehavior::Io,
            false,
            ReadError::Request(BlockError::Io),
        ),
        (
            RequestBehavior::Long,
            false,
            ReadError::Queue(QueueError::Block(BlockError::CompletionLength)),
        ),
        (RequestBehavior::Timeout, false, ReadError::Timeout),
        (
            RequestBehavior::Good,
            true,
            ReadError::Request(BlockError::Io),
        ),
    ] {
        let mut bus = Bus::new(0);
        bus.offered_low = 0x246;
        bus.behavior = behavior;
        bus.reject_flush_completion = fail_flush;
        let mut adapter =
            BlockConfiguration::discover(&block_fixture(24), BARS, bus, attempts).unwrap();
        let mut writer = Writer::start(&mut adapter, reader_layout(), attempts, attempts).unwrap();
        assert_eq!(writer.write_and_flush(1..2, &[0x5a; 4096]), Err(wanted));
        assert_eq!(
            writer.write_and_flush(1..2, &[0x5a; 4096]),
            Err(ReadError::ResetRequired)
        );
        let trace = &adapter.bus_mut().trace;
        assert_eq!(
            trace
                .iter()
                .filter(|event| matches!(event, Access::PublishWrite(_, _)))
                .count(),
            1
        );
        assert_eq!(
            trace
                .iter()
                .filter(|event| matches!(event, Access::PublishFlush(_, _)))
                .count(),
            usize::from(fail_flush)
        );
    }
}

#[test]
fn pci_writer_stages_only_the_explicit_writes_and_barriers() {
    use Access::*;
    let mut bus = Bus::new(0);
    bus.offered_low = 0x246;
    let attempts = 2.try_into().unwrap();
    let mut adapter =
        BlockConfiguration::discover(&block_fixture(24), BARS, bus, attempts).unwrap();
    let mut writer = Writer::start(&mut adapter, reader_layout(), attempts, attempts).unwrap();
    assert_eq!(writer.write_volatile(1..2, &[0x5a; 4096]), Ok(4096));
    assert_eq!(writer.flush(), Ok(()));
    assert_eq!(writer.write_volatile(1..2, &[0x5a; 4096]), Ok(4096));
    assert_eq!(writer.flush(), Ok(()));

    let transport: std::vec::Vec<_> = adapter
        .bus_mut()
        .trace
        .iter()
        .filter(|event| {
            matches!(
                event,
                PublishWrite(..) | PublishFlush(..) | Write16(0x40c, _)
            )
        })
        .cloned()
        .collect();
    assert_eq!(
        transport,
        [
            PublishWrite(0, 1),
            Write16(0x40c, 0),
            PublishFlush(1, 2),
            Write16(0x40c, 0),
            PublishWrite(2, 3),
            Write16(0x40c, 0),
            PublishFlush(3, 4),
            Write16(0x40c, 0),
        ],
    );
}

fn assert_writer_requires_reset(writer: &mut Writer<'_, Bus>) {
    let mut output = [0xc3; 4096];
    assert!(matches!(
        writer.begin_flush(),
        Err(ReadError::ResetRequired)
    ));
    assert_eq!(writer.flush(), Err(ReadError::ResetRequired));
    assert_eq!(
        writer.read(0..1, &mut output),
        Err(ReadError::ResetRequired)
    );
    assert_eq!(output, [0xc3; 4096]);
    assert_eq!(
        writer.write_volatile(1..2, &[0x5a; 4096]),
        Err(ReadError::ResetRequired)
    );
    assert_eq!(
        writer.write_and_flush(1..2, &[0x5a; 4096]),
        Err(ReadError::ResetRequired)
    );
}

#[test]
fn writer_polls_one_published_flush_before_reusing_the_ring() {
    use crate::read::{FlushWaitResult, FlushWaitTrace};
    use Access::*;

    let attempts = 3.try_into().unwrap();
    let mut bus = Bus::new(0);
    bus.offered_low = 0x246;
    bus.completion_delay = 2;
    bus.flush_tick = Some(100);
    let mut adapter =
        BlockConfiguration::discover(&block_fixture(24), BARS, bus, attempts).unwrap();
    let mut writer = Writer::start(&mut adapter, reader_layout(), attempts, attempts).unwrap();
    let pending = writer.begin_flush().unwrap();
    let pending = pending.poll().continue_value().expect("first poll empty");
    let pending = pending.poll().continue_value().expect("second poll empty");
    assert_eq!(pending.poll().break_value(), Some(Ok(())));
    assert_eq!(writer.write_volatile(1..2, &[0x5a; 4096]), Ok(4096));

    let bus = adapter.bus_mut();
    let start = bus
        .trace
        .iter()
        .position(|a| *a == PublishFlush(0, 1))
        .unwrap();
    assert_eq!(
        &bus.trace[start..],
        [
            PublishFlush(0, 1),
            Write16(0x40c, 0),
            Read8(0x114),
            UsedIndex(0),
            Read8(0x114),
            UsedIndex(0),
            Read8(0x114),
            UsedIndex(1),
            UsedElement(0),
            RequestStatus,
            Read8(0x114),
            Read8(0x114),
            UsedIndex(1),
            PublishWrite(1, 2),
            Write16(0x40c, 0),
            Read8(0x114),
            UsedIndex(2),
            UsedElement(1),
            RequestStatus,
            Read8(0x114),
        ]
    );
    assert_eq!(
        bus.flush_reports,
        [FlushWaitTrace {
            begin: 100,
            end: Some(125),
            deadline: None,
            deadline_resampled: false,
            polls: 3,
            used_start: 0,
            used_last: Some(1),
            status: Some(0),
            result: FlushWaitResult::Complete,
            timeout: None,
        }]
    );
}

#[test]
fn writer_wait_after_poll_keeps_the_original_deadline_and_one_terminal_report() {
    use crate::read::{FlushTimeoutCause, FlushWaitResult, FlushWaitTrace};
    use bnix_virtio_block::Error as BlockError;

    let attempts = 1.try_into().unwrap();
    for (behavior, verdict, result, status) in [
        (
            RequestBehavior::Good,
            Ok(()),
            FlushWaitResult::Complete,
            Some(0),
        ),
        (
            RequestBehavior::Io,
            Err(ReadError::Request(BlockError::Io)),
            FlushWaitResult::RequestError,
            Some(1),
        ),
        (
            RequestBehavior::Timeout,
            Err(ReadError::Timeout),
            FlushWaitResult::Timeout,
            None,
        ),
    ] {
        let mut bus = Bus::new(0);
        bus.offered_low = 0x246;
        bus.behavior = behavior;
        bus.completion_delay = 2;
        bus.deadline_remaining = Some(2);
        bus.flush_tick = Some(100);
        let mut adapter =
            BlockConfiguration::discover(&block_fixture(24), BARS, bus, attempts).unwrap();
        let mut writer = Writer::start(&mut adapter, reader_layout(), attempts, attempts).unwrap();
        let pending = writer.begin_flush().unwrap();
        let pending = pending.poll().continue_value().expect("first poll empty");
        assert_eq!(pending.wait(), verdict);
        if verdict.is_err() {
            assert_writer_requires_reset(&mut writer);
        }
        let bus = adapter.bus_mut();
        assert_eq!(bus.flush_deadlines, [Some(2)]);
        assert_eq!(bus.deadline_remaining, Some(0));
        assert_eq!(
            bus.flush_reports,
            [FlushWaitTrace {
                begin: 100,
                end: Some(125),
                deadline: Some(2),
                deadline_resampled: true,
                polls: 2,
                used_start: 0,
                used_last: Some(u16::from(status.is_some())),
                status,
                result,
                timeout: status.is_none().then_some(FlushTimeoutCause::Deadline),
            }]
        );
    }
}

#[test]
fn abandoned_writer_flush_freezes_every_io_path_from_publication_onward() {
    use Access::*;

    // Model a caller that can discard any token without invoking drop glue.
    fn forget_token<T>(token: T) {
        core::mem::forget(token);
    }

    let attempts = 2.try_into().unwrap();
    for (poll_once, forget) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut bus = Bus::new(0);
        bus.offered_low = 0x246;
        bus.flush_tick = Some(100);
        let mut adapter =
            BlockConfiguration::discover(&block_fixture(24), BARS, bus, attempts).unwrap();
        let mut writer = Writer::start(&mut adapter, reader_layout(), attempts, attempts).unwrap();
        {
            let pending = writer.begin_flush().unwrap();
            let pending = if poll_once {
                pending.poll().continue_value().expect("first poll empty")
            } else {
                pending
            };
            if forget {
                forget_token(pending);
            }
        }
        assert_writer_requires_reset(&mut writer);
        let bus = adapter.bus_mut();
        assert!(bus.flush_reports.is_empty());
        let start = bus
            .trace
            .iter()
            .position(|a| *a == PublishFlush(0, 1))
            .unwrap();
        let expected = [
            PublishFlush(0, 1),
            Write16(0x40c, 0),
            Read8(0x114),
            UsedIndex(0),
        ];
        let count = if poll_once { 4 } else { 2 };
        assert_eq!(&bus.trace[start..], &expected[..count]);
    }
}

#[test]
fn writer_poll_limit_is_shared_with_wait_without_a_trace_clock() {
    let attempts = 2.try_into().unwrap();
    let mut bus = Bus::new(0);
    bus.offered_low = 0x246;
    // A restarted budget would incorrectly acknowledge the third observation.
    bus.completion_delay = 2;
    let mut adapter =
        BlockConfiguration::discover(&block_fixture(24), BARS, bus, attempts).unwrap();
    let mut writer = Writer::start(&mut adapter, reader_layout(), attempts, attempts).unwrap();
    let pending = writer.begin_flush().unwrap();
    let pending = pending.poll().continue_value().expect("first poll empty");
    assert_eq!(pending.wait(), Err(ReadError::Timeout));
    assert_writer_requires_reset(&mut writer);
    let bus = adapter.bus_mut();
    assert!(bus.issued);
    assert_eq!(bus.completion_delay, 0);
    assert_eq!(bus.used, 0);
}
