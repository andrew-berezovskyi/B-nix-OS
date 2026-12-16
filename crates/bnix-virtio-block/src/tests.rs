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
        SplitState::<3>::new(queue),
        Err(QueueError::Slots)
    ));
    let mut state = SplitState::<2>::new(queue).unwrap();
    let read = small_read();
    assert_eq!(
        state.submit(read, [0, 0x1100, 0x1300], 0x1000..0x2000),
        Err(QueueError::Block(Error::DmaAddress))
    );
    let a = state
        .submit(read, [0x1000, 0x1100, 0x1300], 0x1000..0x2000)
        .unwrap();
    let b = state
        .submit(read, [0x2000, 0x2100, 0x2300], 0x2000..0x3000)
        .unwrap();
    assert_eq!(
        (a.descriptors, a.available_slot, a.next_available_index),
        ([0, 1, 2], 0, 1)
    );
    assert_eq!(
        (b.descriptors, b.available_slot, b.next_available_index),
        ([3, 4, 5], 1, 2)
    );
    assert_eq!(state.submit(read, [0; 3], 0..0), Err(QueueError::Full));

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
            .submit(read, [0x1000, 0x1100, 0x1300], 0x1000..0x2000)
            .unwrap()
            .descriptors,
        [0, 1, 2]
    );
}

#[test]
fn split_queue_wraps_both_wire_indices_through_u16() {
    let mut state = SplitState::<1>::new(SplitQueue::new(4, 4).unwrap()).unwrap();
    let read = small_read();
    for index in 0..=u16::MAX {
        let next = index.wrapping_add(1);
        let slot = index % 4;
        let submission = state
            .submit(read, [0x1000, 0x1100, 0x1300], 0x1000..0x2000)
            .unwrap();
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
        let mut state = SplitState::<2>::new(queue).unwrap();
        state
            .submit(read, [0x1000, 0x1100, 0x1300], 0x1000..0x2000)
            .unwrap();
        assert_eq!(
            state.complete(index, Used { head, written }, |validated| {
                assert_eq!(validated, 0);
                0
            }),
            Err(error)
        );
        assert_eq!(state.next_used_slot(1), Err(QueueError::ResetRequired));
        assert_eq!(
            state.submit(read, [0; 3], 0..0),
            Err(QueueError::ResetRequired)
        );
    }
}
