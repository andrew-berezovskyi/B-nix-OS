use super::*;

#[test]
fn converts_logical_blocks_to_little_endian_512_byte_sectors() {
    let config = BlockConfig::new(1 << 40, 4096, None).unwrap();
    assert_eq!(config.block_count(), 1 << 37);
    let read = config.read(0x12_3456_789a..0x12_3456_789b).unwrap();
    assert_eq!(
        read.header(),
        [
            0, 0, 0, 0, 0, 0, 0, 0, 0xd0, 0xc4, 0xb3, 0xa2, 0x91, 0, 0, 0
        ]
    );
    assert_eq!(read.bytes(), 4096);
}

#[test]
fn rejects_invalid_bounds_and_enforces_transfer_budget() {
    assert_eq!(BlockConfig::new(8, 1023, None), Err(Error::BlockSize));
    assert_eq!(BlockConfig::new(7, 4096, None), Err(Error::Capacity));
    assert_eq!(
        BlockConfig::new(8, 4096, Some(4095)),
        Err(Error::TransferSize)
    );
    let config = BlockConfig::new(u64::MAX, 512, Some(2048)).unwrap();
    assert_eq!(config.read((u64::MAX - 1)..u64::MAX).unwrap().bytes(), 512);
    assert_eq!(config.read(0..u64::MAX), Err(Error::TransferSize));
    assert_eq!(config.read(0..5), Err(Error::TransferSize));
    assert_eq!(config.read(0..0), Err(Error::ReadRange));
}

#[test]
fn serializes_direction_chain_and_lengths_with_checked_dma_ranges() {
    let queue = SplitQueue::new(8, 8).unwrap();
    let read = BlockConfig::new(4096, 512, None)
        .unwrap()
        .read(0..1)
        .unwrap();
    let addresses = [0x1_0000_0010, 0x1_0000_0100, 0x1_0000_0300];
    let aperture = 0x1_0000_0000..0x1_0000_0301;
    let chain = read
        .descriptors(queue, [7, 0, 4], addresses, aperture.clone())
        .unwrap();
    assert_eq!(
        chain,
        [
            [0x10, 0, 0, 0, 1, 0, 0, 0, 16, 0, 0, 0, 1, 0, 0, 0],
            [0, 1, 0, 0, 1, 0, 0, 0, 0, 2, 0, 0, 3, 0, 4, 0],
            [0, 3, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0],
        ]
    );
    assert_eq!(
        read.descriptors(queue, [7, 7, 4], addresses, aperture.clone()),
        Err(Error::DescriptorIndex)
    );
    assert_eq!(
        read.descriptors(queue, [7, 0, 8], addresses, aperture.clone()),
        Err(Error::DescriptorIndex)
    );
    let mut overlaps = addresses;
    overlaps[2] -= 1;
    assert_eq!(
        read.descriptors(queue, [7, 0, 4], overlaps, aperture),
        Err(Error::DmaOverlap)
    );
}

#[test]
fn verifies_split_region_capacity_alignment_and_overlap() {
    let queue = SplitQueue::new(32768, 32768).unwrap();
    assert_eq!(queue.region_bytes(), [524288, 65542, 262150]);
    assert_eq!(SplitQueue::new(127, 128), Err(Error::QueueSize));
    assert_eq!(SplitQueue::new(128, 33), Err(Error::QueueSize));
    assert_eq!(SplitQueue::new(128, 2), Err(Error::QueueSize));
    let queue = SplitQueue::new(256, 4).unwrap();
    assert_eq!(
        queue.validate_regions([0x1000, 0x1040, 0x1050], 0x1000..0x1076),
        Ok(())
    );
    assert_eq!(
        queue.validate_regions([0x1000, 0x1040, 0x1052], 0x1000..0x2000),
        Err(Error::DmaAddress)
    );
    assert_eq!(
        queue.validate_regions([0x1000, 0x103e, 0x1050], 0x1000..0x2000),
        Err(Error::DmaOverlap)
    );
    assert_eq!(
        queue.validate_regions([u64::MAX - 15, 0x1040, 0x1050], 0x1000..u64::MAX),
        Err(Error::DmaAddress)
    );
}

#[test]
fn fails_closed_on_spurious_or_truncated_device_completion() {
    let read = BlockConfig::new(4096, 512, None)
        .unwrap()
        .read(0..1)
        .unwrap();
    assert_eq!(read.complete(513, 0), Ok(()));
    assert_eq!(read.complete(512, 0), Err(Error::CompletionLength));
    assert_eq!(read.complete(514, 0), Err(Error::CompletionLength));
    assert_eq!(read.complete(0, 1), Err(Error::CompletionLength));
    assert_eq!(read.complete(1, 1), Err(Error::Io));
    assert_eq!(read.complete(1, 2), Err(Error::Unsupported));
    assert_eq!(read.complete(513, STATUS_PENDING), Err(Error::Status));
}

use crate::queue::{QueueError, SplitState, Used};

fn rings() -> [u64; 3] {
    [0x3000, 0x3080, 0x3100]
}

fn small_read() -> Read {
    BlockConfig::new(1024, 512, None)
        .unwrap()
        .read(0..1)
        .unwrap()
}

#[test]
fn split_queue_handles_full_and_out_of_order_completions() {
    let queue = SplitQueue::new(8, 8).unwrap();
    assert!(matches!(
        SplitState::<3>::new(queue, rings(), 0x1000..0x4000),
        Err(QueueError::Slots)
    ));
    let mut state = SplitState::<2>::new(queue, rings(), 0x1000..0x4000).unwrap();
    let read = small_read();
    assert_eq!(
        state.submit(read, [0, 0x1100, 0x1300]),
        Err(QueueError::Block(Error::DmaAddress))
    );
    let a = state.submit(read, [0x1000, 0x1100, 0x1300]).unwrap();
    let b = state.submit(read, [0x2000, 0x2100, 0x2300]).unwrap();
    assert_eq!(
        (a.descriptors, a.available_slot, a.next_available_index),
        ([0, 1, 2], 0, 1)
    );
    assert_eq!(
        (b.descriptors, b.available_slot, b.next_available_index),
        ([3, 4, 5], 1, 2)
    );
    assert_eq!(state.submit(read, [0; 3]), Err(QueueError::Full));

    assert_eq!(state.next_used_slot(2), Ok(0));
    let done = Used::from_le_bytes([3, 0, 0, 0, 1, 0, 0, 0]);
    let completion = state
        .complete(2, done, |head| {
            assert_eq!(head, 3);
            1
        })
        .unwrap();
    assert_eq!(completion.result, Err(Error::Io));
    assert_eq!(state.next_used_slot(2), Ok(1));
    assert_eq!(
        state
            .complete(
                2,
                Used {
                    head: 0,
                    written: 513
                },
                |_| 0
            )
            .unwrap()
            .result,
        Ok(())
    );
    assert_eq!(state.next_used_slot(2), Err(QueueError::Empty));
    assert_eq!(
        state
            .submit(read, [0x1000, 0x1100, 0x1300])
            .unwrap()
            .descriptors,
        [0, 1, 2]
    );
}

#[test]
fn split_queue_wraps_both_wire_indices_through_u16() {
    let mut state =
        SplitState::<1>::new(SplitQueue::new(4, 4).unwrap(), rings(), 0x1000..0x4000).unwrap();
    let read = small_read();
    for index in 0..=u16::MAX {
        let next = index.wrapping_add(1);
        let slot = index % 4;
        let submission = state.submit(read, [0x1000, 0x1100, 0x1300]).unwrap();
        assert_eq!(
            (submission.available_slot, submission.next_available_index),
            (slot, next)
        );
        assert_eq!(state.next_used_slot(next), Ok(slot));
        let completion = state
            .complete(
                next,
                Used {
                    head: 0,
                    written: 513,
                },
                |_| 0,
            )
            .unwrap();
        assert_eq!(completion.result, Ok(()));
        assert_eq!(state.next_used_slot(next), Err(QueueError::Empty));
    }
}

#[test]
fn split_queue_requires_reset_on_invalid_indices_heads_and_lengths() {
    let read = small_read();
    let queue = SplitQueue::new(8, 8).unwrap();
    for (index, head, written, error) in [
        (2, 0, 513, QueueError::UsedIndex),
        (1, 1, 513, QueueError::UsedHead),
        (1, 3, 513, QueueError::UsedHead),
        (1, u32::MAX, 513, QueueError::UsedHead),
        (1, 0, 512, QueueError::Block(Error::CompletionLength)),
    ] {
        let mut state = SplitState::<2>::new(queue, rings(), 0x1000..0x4000).unwrap();
        state.submit(read, [0x1000, 0x1100, 0x1300]).unwrap();
        assert_eq!(
            state.complete(index, Used { head, written }, |validated| {
                assert_eq!(validated, 0);
                0
            }),
            Err(error)
        );
        assert_eq!(state.next_used_slot(1), Err(QueueError::ResetRequired));
        assert_eq!(state.submit(read, [0; 3]), Err(QueueError::ResetRequired));
    }
}

extern crate std;

use crate::init::{BlockSnapshot, ConfigurationIo, Features, initialize};

#[derive(Clone, Debug, Eq, PartialEq)]
enum InitEvent {
    StatusWrite(u8),
    StatusRead(u8),
    DeviceFeatures(u32),
    DriverFeatures(u32, u32),
    Config,
    Setup,
}

struct InitFixture {
    status: u8,
    offered: [u32; 2],
    snapshot: BlockSnapshot,
    reject_status: Option<(u8, u8)>,
    reset_delays: u16,
    events: std::vec::Vec<InitEvent>,
}

impl InitFixture {
    fn new() -> Self {
        Self {
            status: 0xff,
            offered: [u32::MAX, u32::MAX],
            snapshot: BlockSnapshot {
                capacity_sectors: 1024,
                segment_size: Some(8192),
                segment_count: Some(1),
                block_size: Some(4096),
            },
            reject_status: None,
            reset_delays: 0,
            events: std::vec::Vec::new(),
        }
    }
}

impl ConfigurationIo for InitFixture {
    type Error = u8;

    fn read_status(&mut self) -> Result<u8, u8> {
        let status = if self.status == 0 && self.reset_delays != 0 {
            self.reset_delays -= 1;
            0x40
        } else {
            self.status
        };
        self.events.push(InitEvent::StatusRead(status));
        Ok(status)
    }

    fn write_status(&mut self, value: u8) -> Result<(), u8> {
        self.events.push(InitEvent::StatusWrite(value));
        self.status = match self.reject_status {
            Some((stage, failure)) if stage == value => failure,
            _ => value,
        };
        Ok(())
    }

    fn read_device_features(&mut self, page: u32) -> Result<u32, u8> {
        self.events.push(InitEvent::DeviceFeatures(page));
        Ok(self.offered[page as usize])
    }

    fn write_driver_features(&mut self, page: u32, bits: u32) -> Result<(), u8> {
        self.events.push(InitEvent::DriverFeatures(page, bits));
        Ok(())
    }

    fn read_block_snapshot(&mut self, _: Features) -> Result<BlockSnapshot, u8> {
        self.events.push(InitEvent::Config);
        Ok(self.snapshot)
    }
}

fn fixture_setup(io: &mut InitFixture, _: init::Ready) -> Result<(), u8> {
    io.events.push(InitEvent::Setup);
    Ok(())
}

#[test]
fn modern_initialization_only_accepts_supported_features_in_spec_order() {
    use InitEvent::*;
    let mut io = InitFixture::new();
    io.reset_delays = 1;
    let result = initialize(&mut io, 2.try_into().unwrap(), fixture_setup).unwrap();
    assert_eq!(result.features.bits(), 0x1_0000_0066);
    assert!(result.features.device_read_only());
    assert_eq!(result.block.block_count(), 128);
    assert_eq!(result.block.read(0..3), Err(Error::TransferSize));
    assert_eq!(result.block.read(0..2).unwrap().bytes(), 8192);
    assert_eq!(
        io.events,
        [
            StatusWrite(0),
            StatusRead(64),
            StatusRead(0),
            StatusWrite(1),
            StatusRead(1),
            StatusWrite(3),
            StatusRead(3),
            DeviceFeatures(0),
            DeviceFeatures(1),
            DriverFeatures(0, 0x66),
            DriverFeatures(1, 1),
            StatusRead(3),
            StatusWrite(11),
            StatusRead(11),
            Config,
            StatusRead(11),
            Setup,
            StatusRead(11),
            StatusWrite(15),
            StatusRead(15),
        ]
    );
}

#[test]
fn initialization_requires_modern_device_and_checks_status_before_setup_and_after_ready() {
    let mut io = InitFixture::new();
    io.offered[1] = 0;
    assert_eq!(
        initialize(&mut io, 1.try_into().unwrap(), fixture_setup),
        Err(init::Error::MissingVersion1)
    );
    assert_eq!(io.events.last(), Some(&InitEvent::StatusWrite(131)));
    assert!(
        !io.events
            .iter()
            .any(|event| matches!(event, InitEvent::DriverFeatures(_, _) | InitEvent::Setup))
    );

    for (stage, actual, saw_setup) in [(11, 3, false), (11, 75, false), (15, 79, true)] {
        let mut io = InitFixture::new();
        io.reject_status = Some((stage, actual));
        assert_eq!(
            initialize(&mut io, 1.try_into().unwrap(), fixture_setup),
            Err(init::Error::UnexpectedStatus {
                expected: stage,
                actual
            })
        );
        assert_eq!(io.events.contains(&InitEvent::Setup), saw_setup);
        assert_eq!(
            io.events.last(),
            Some(&InitEvent::StatusWrite(actual | 128))
        );
    }
}

#[test]
fn initialization_is_bounded_and_does_not_make_failed_queue_setup_live() {
    use InitEvent::*;
    let mut io = InitFixture::new();
    io.reset_delays = 3;
    assert_eq!(
        initialize(&mut io, 2.try_into().unwrap(), fixture_setup),
        Err(init::Error::ResetTimeout)
    );
    assert_eq!(io.events, [StatusWrite(0), StatusRead(64), StatusRead(64)]);

    let mut io = InitFixture::new();
    assert_eq!(
        initialize(&mut io, 1.try_into().unwrap(), |_, _| Err(9)),
        Err(init::Error::Setup(9))
    );
    assert!(!io.events.contains(&StatusWrite(15)));
    assert_eq!(io.events.last(), Some(&StatusWrite(139)));
}

#[test]
fn optional_block_config_is_read_only_when_accepted_and_supports_one_segment() {
    let mut io = InitFixture::new();
    io.offered = [0, 1];
    let ready = initialize(&mut io, 1.try_into().unwrap(), fixture_setup).unwrap();
    assert_eq!(ready.block.block_count(), 1024);
    assert!(!ready.features.device_read_only());

    let mut io = InitFixture::new();
    io.snapshot.segment_size = None;
    assert_eq!(
        initialize(&mut io, 1.try_into().unwrap(), fixture_setup),
        Err(init::Error::MissingConfig)
    );
    let mut io = InitFixture::new();
    io.snapshot.segment_count = Some(0);
    assert_eq!(
        initialize(&mut io, 1.try_into().unwrap(), fixture_setup),
        Err(init::Error::NoDataSegment)
    );
    assert!(!io.events.contains(&InitEvent::Setup));
}

#[test]
fn split_queue_rejects_request_buffers_overlapping_each_reserved_ring() {
    let mut state =
        SplitState::<2>::new(SplitQueue::new(8, 8).unwrap(), rings(), 0x1000..0x4000).unwrap();
    let read = small_read();
    for addresses in [
        [0x3078, 0x1200, 0x1600],
        [0x3080, 0x1200, 0x1600],
        [0x1000, 0x1200, 0x3145],
    ] {
        assert_eq!(
            state.submit(read, addresses),
            Err(QueueError::Block(Error::DmaOverlap))
        );
    }
    // Starts precisely at the used ring's exclusive end.
    let first = state.submit(read, [0x3146, 0x3156, 0x3356]).unwrap();
    assert_eq!((first.descriptors, first.available_slot), ([0, 1, 2], 0));
    let second = state.submit(read, [0x3357, 0x3367, 0x3567]).unwrap();
    assert_eq!(second.descriptors, [3, 4, 5]);
}

#[test]
fn split_queue_releases_only_the_completed_request_reservation() {
    let mut state = SplitState::<3>::new(
        SplitQueue::new(16, 16).unwrap(),
        [0x3000, 0x3100, 0x3200],
        0x1000..0x4000,
    )
    .unwrap();
    let read = small_read();
    let a = [0x1000, 0x1100, 0x1300];
    let b = [0x2000, 0x2100, 0x2300];
    state.submit(read, a).unwrap();
    state.submit(read, b).unwrap();
    assert_eq!(
        state.submit(read, [0x1500, 0x1600, 0x1100]),
        Err(QueueError::Block(Error::DmaOverlap))
    );
    let finished = state
        .complete(
            1,
            Used {
                head: 3,
                written: 1,
            },
            |_| 1,
        )
        .unwrap();
    assert_eq!(finished.result, Err(Error::Io));
    assert_eq!(
        state.submit(read, a),
        Err(QueueError::Block(Error::DmaOverlap))
    );
    assert_eq!(state.submit(read, b).unwrap().descriptors, [3, 4, 5]);

    let finished = state
        .complete(
            2,
            Used {
                head: 0,
                written: 513,
            },
            |_| 0,
        )
        .unwrap();
    assert_eq!(finished.result, Ok(()));
    assert_eq!(state.submit(read, a).unwrap().descriptors, [0, 1, 2]);
    assert_eq!(
        state.complete(
            3,
            Used {
                head: 3,
                written: 0
            },
            |_| 0
        ),
        Err(QueueError::Block(Error::CompletionLength))
    );
    assert_eq!(state.submit(read, b), Err(QueueError::ResetRequired));
}

#[test]
fn split_queue_checks_dma_exclusive_end_without_wrapping() {
    let mut state =
        SplitState::<1>::new(SplitQueue::new(4, 4).unwrap(), rings(), 0x1000..u64::MAX).unwrap();
    let read = small_read();
    assert_eq!(
        state.submit(read, [0x1000, u64::MAX - 511, 0x1400]),
        Err(QueueError::Block(Error::DmaAddress))
    );
    assert_eq!(
        state.submit(read, [0x0fff, 0x1100, 0x1400]),
        Err(QueueError::Block(Error::DmaAddress))
    );
    assert!(state.submit(read, [0x1000, 0x1100, u64::MAX - 1]).is_ok());
}

#[test]
fn flush_requires_explicit_feature_acceptance_and_a_ready_writable_device() {
    const FLUSH: u32 = 1 << 9;
    const READ_ONLY: u32 = 1 << 5;
    let once = 1.try_into().unwrap();
    let mut missing = InitFixture::new();
    missing.offered[0] &= !(FLUSH | READ_ONLY);
    assert_eq!(
        init::initialize_with_flush(&mut missing, once, fixture_setup),
        Err(init::Error::MissingFlush)
    );
    assert!(!missing.events.contains(&InitEvent::Setup));

    let mut read_only = InitFixture::new();
    assert_eq!(
        init::initialize_with_flush(&mut read_only, once, fixture_setup),
        Err(init::Error::ReadOnlyDevice)
    );
    assert!(!read_only.events.contains(&InitEvent::Setup));

    for (stage, status) in [(11, 3), (15, 11)] {
        let mut reject = InitFixture::new();
        reject.offered[0] &= !READ_ONLY;
        reject.reject_status = Some((stage, status));
        assert_eq!(
            init::initialize_with_flush(&mut reject, once, fixture_setup),
            Err(init::Error::UnexpectedStatus {
                expected: stage,
                actual: status
            })
        );
    }
    let mut io = InitFixture::new();
    io.offered[0] &= !READ_ONLY;
    let (ready, _) = init::initialize_with_flush(&mut io, once, fixture_setup).unwrap();
    assert_eq!(ready.features.bits(), 0x1_0000_0246);
    assert!(io.events.contains(&InitEvent::DriverFeatures(0, 0x246)));
    assert_eq!(io.events.last(), Some(&InitEvent::StatusRead(15)));
}

#[test]
fn flush_encodes_exact_status_only_chain_and_rejects_malformed_completion() {
    let mut io = InitFixture::new();
    io.offered[0] &= !(1 << 5);
    let (_, flush) =
        init::initialize_with_flush(&mut io, 1.try_into().unwrap(), fixture_setup).unwrap();
    assert_eq!(
        flush.header(),
        [4, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    );
    let queue = SplitQueue::new(8, 8).unwrap();
    let addresses = [0x1_0000_0010, 0x1_0000_0020];
    let aperture = 0x1_0000_0000..0x1_0000_0021;
    assert_eq!(
        flush.descriptors(queue, [7, 2], addresses, aperture.clone()),
        Ok([
            [0x10, 0, 0, 0, 1, 0, 0, 0, 16, 0, 0, 0, 1, 0, 2, 0],
            [0x20, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0]
        ])
    );
    assert_eq!(
        flush.descriptors(queue, [7, 7], addresses, aperture.clone()),
        Err(Error::DescriptorIndex)
    );
    assert_eq!(
        flush.descriptors(
            queue,
            [7, 2],
            [addresses[0], addresses[1] - 1],
            aperture.clone()
        ),
        Err(Error::DmaOverlap)
    );
    assert_eq!(
        flush.descriptors(queue, [7, 2], addresses, aperture.start..addresses[1]),
        Err(Error::DmaAddress)
    );
    for (used, status, expected) in [
        (1, 0, Ok(())),
        (1, 1, Err(Error::Io)),
        (1, 2, Err(Error::Unsupported)),
        (1, STATUS_PENDING, Err(Error::Status)),
        (0, 0, Err(Error::CompletionLength)),
        (2, 1, Err(Error::CompletionLength)),
    ] {
        assert_eq!(flush.complete(used, status), expected);
    }
}

#[test]
fn split_flush_holds_exact_dma_reservation_and_poisoned_completion() {
    let mut io = InitFixture::new();
    io.offered[0] &= !(1 << 5);
    let (_, flush) =
        init::initialize_with_flush(&mut io, 1.try_into().unwrap(), fixture_setup).unwrap();
    let queue = SplitQueue::new(8, 8).unwrap();
    let mut state = SplitState::<2>::new(queue, rings(), 0x2000..0x9000).unwrap();
    state
        .submit(small_read(), [0x4000, 0x4100, 0x4300])
        .unwrap();
    for addresses in [[rings()[0], 0x4600], [0x4400, 0x4101]] {
        assert_eq!(
            state.submit_flush(flush, addresses),
            Err(QueueError::Block(Error::DmaOverlap))
        );
    }
    let submission = state.submit_flush(flush, [0x4400, 0x4600]).unwrap();
    assert_eq!(submission.descriptors, [3, 4]);
    assert_eq!(submission.available_slot, 1);
    assert_eq!(submission.next_available_index, 2);
    assert_eq!(
        state
            .complete(
                1,
                Used {
                    head: 3,
                    written: 1
                },
                |_| 0
            )
            .unwrap()
            .result,
        Ok(())
    );
    let reused = state.submit_flush(flush, [0x4400, 0x4600]).unwrap();
    assert_eq!(reused.descriptors, [3, 4]);
    assert_eq!(
        state.complete(
            2,
            Used {
                head: 3,
                written: 2
            },
            |_| 0
        ),
        Err(QueueError::Block(Error::CompletionLength))
    );
    assert_eq!(
        state.submit_flush(flush, [0x4700, 0x4800]),
        Err(QueueError::ResetRequired)
    );
}

#[test]
fn writable_request_checks_block_units_dma_directions_and_one_status_byte() {
    let mut io = InitFixture::new();
    io.offered[0] &= !(1 << 5);
    let (ready, capability) =
        init::initialize_with_flush(&mut io, 1.try_into().unwrap(), fixture_setup).unwrap();
    let write = capability.write(ready.block, 7..8).unwrap();
    assert_eq!(write.bytes(), 4096);
    assert_eq!(
        write.header(),
        [1, 0, 0, 0, 0, 0, 0, 0, 56, 0, 0, 0, 0, 0, 0, 0]
    );
    assert_eq!(
        capability.write(ready.block, 128..129),
        Err(Error::WriteRange)
    );
    assert_eq!(
        capability.write(ready.block, 0..3),
        Err(Error::TransferSize)
    );

    let queue = SplitQueue::new(8, 8).unwrap();
    let mut state = SplitState::<1>::new(queue, rings(), 0x2000..0x9000).unwrap();
    assert_eq!(
        state.submit_write(write, [0x4000, 0x4100, 0x4800]),
        Err(QueueError::Block(Error::DmaOverlap))
    );
    let submission = state.submit_write(write, [0x4000, 0x4100, 0x5100]).unwrap();
    assert_eq!(
        submission.encoded,
        [
            [0, 0x40, 0, 0, 0, 0, 0, 0, 16, 0, 0, 0, 1, 0, 1, 0],
            [0, 0x41, 0, 0, 0, 0, 0, 0, 0, 16, 0, 0, 1, 0, 2, 0],
            [0, 0x51, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0],
        ]
    );
    assert_eq!(
        state
            .complete(
                1,
                Used {
                    head: 0,
                    written: 1
                },
                |_| 0
            )
            .unwrap()
            .result,
        Ok(())
    );
    state.submit_write(write, [0x4000, 0x4100, 0x5100]).unwrap();
    assert_eq!(
        state.complete(
            2,
            Used {
                head: 0,
                written: 2
            },
            |_| 0
        ),
        Err(QueueError::Block(Error::CompletionLength))
    );
}
