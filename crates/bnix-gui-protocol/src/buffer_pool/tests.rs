use super::*;

#[test]
fn releases_only_the_exact_frame_after_consumption() {
    let mut pool = BufferPool::new();
    let buffer = pool.attach().unwrap();
    let queued = pool.submit(buffer).unwrap();
    assert_eq!(queued.buffer(), buffer);
    assert_eq!(pool.submit(buffer), Err(BufferError::Busy));
    assert_eq!(pool.detach(buffer), Err(BufferError::Busy));
    let reading = pool.begin_read(queued).unwrap();
    assert_eq!(reading.buffer(), buffer);
    assert_eq!(pool.begin_read(queued), Err(BufferError::StaleCommit));
    assert_eq!(pool.discard(queued), Err(BufferError::StaleCommit));
    assert_eq!(pool.detach(buffer), Err(BufferError::Busy));
    assert_eq!(pool.finish_read(reading), Ok(buffer));
    assert_eq!(pool.finish_read(reading), Err(BufferError::StaleCommit));
    assert_eq!(pool.detach(buffer), Ok(()));
}

#[test]
fn stale_completion_cannot_end_a_later_frame_in_the_same_buffer() {
    let mut pool = BufferPool::new();
    let buffer = pool.attach().unwrap();
    let first = pool.submit(buffer).unwrap();
    let previous = pool.begin_read(first).unwrap();
    pool.finish_read(previous).unwrap();
    let second = pool.submit(buffer).unwrap();
    let present = pool.begin_read(second).unwrap();
    assert_ne!(present, previous);
    assert_eq!(pool.finish_read(previous), Err(BufferError::StaleCommit));
    assert_eq!(pool.begin_read(first), Err(BufferError::StaleCommit));
    assert_eq!(pool.submit(buffer), Err(BufferError::Busy));
    assert_eq!(pool.finish_read(present), Ok(buffer));
}

#[test]
fn queue_cancellation_cannot_release_a_replacement_buffer() {
    let mut pool = BufferPool::new();
    let original = pool.attach().unwrap();
    let obsolete = pool.submit(original).unwrap();
    assert_eq!(pool.discard(obsolete), Ok(original));
    assert_eq!(pool.begin_read(obsolete), Err(BufferError::StaleCommit));
    pool.detach(original).unwrap();
    let replacement = pool.attach().unwrap();
    assert_eq!(original.slot, replacement.slot);
    assert_ne!(original, replacement);
    let latest = pool.submit(replacement).unwrap();
    assert_eq!(pool.discard(obsolete), Err(BufferError::StaleBuffer));
    assert_eq!(pool.begin_read(obsolete), Err(BufferError::StaleBuffer));
    assert_eq!(pool.detach(original), Err(BufferError::StaleBuffer));
    assert_eq!(pool.discard(latest), Ok(replacement));
}

#[test]
fn capacity_and_counter_exhaustion_allow_existing_work_to_drain() {
    let mut pool = BufferPool::new();
    let first = pool.attach().unwrap();
    for _ in 1..MAX_BUFFERS {
        pool.attach().unwrap();
    }
    assert_eq!(pool.attach(), Err(BufferError::Capacity));
    pool.next_serial = Some(u64::MAX);
    let last = pool.submit(first).unwrap();
    assert_eq!(last.serial, u64::MAX);
    let draining = pool.begin_read(last).unwrap();
    assert_eq!(pool.finish_read(draining), Ok(first));
    assert_eq!(pool.submit(first), Err(BufferError::IdentityExhausted));
    assert_eq!(pool.detach(first), Ok(()));
    assert_eq!(pool.attach(), Err(BufferError::IdentityExhausted));
}

#[test]
fn independent_buffers_can_complete_out_of_order() {
    let mut pool = BufferPool::new();
    let a = pool.attach().unwrap();
    let b = pool.attach().unwrap();
    let qa = pool.submit(a).unwrap();
    let qb = pool.submit(b).unwrap();
    let ra = pool.begin_read(qa).unwrap();
    let rb = pool.begin_read(qb).unwrap();
    assert_eq!(pool.finish_read(rb), Ok(b));
    assert_eq!(pool.submit(a), Err(BufferError::Busy));
    assert_eq!(pool.detach(b), Ok(()));
    assert_eq!(pool.finish_read(ra), Ok(a));
}

#[test]
fn session_shutdown_fences_new_work_while_exact_outstanding_tokens_drain() {
    let mut pool = BufferPool::new();
    let reader = pool.attach().unwrap();
    let producer = pool.attach().unwrap();
    let free = pool.attach().unwrap();
    let previous = pool.submit(reader).unwrap();
    let previous_reading = pool.begin_read(previous).unwrap();
    assert_eq!(pool.finish_read(previous_reading), Ok(reader));
    let reading_commit = pool.submit(reader).unwrap();
    let reading = pool.begin_read(reading_commit).unwrap();
    let queued = pool.submit(producer).unwrap();

    pool.begin_shutdown();
    pool.begin_shutdown();
    assert!(!pool.shutdown_complete());
    assert_eq!(pool.attach(), Err(BufferError::ShuttingDown));
    assert_eq!(pool.submit(free), Err(BufferError::ShuttingDown));
    assert_eq!(pool.begin_read(queued), Err(BufferError::ShuttingDown));
    assert_eq!(pool.detach(reader), Err(BufferError::Busy));
    assert_eq!(pool.detach(producer), Err(BufferError::Busy));
    assert_eq!(
        pool.finish_read(previous_reading),
        Err(BufferError::StaleCommit)
    );
    assert_eq!(pool.discard(reading_commit), Err(BufferError::StaleCommit));

    assert_eq!(pool.discard(queued), Ok(producer));
    assert_eq!(pool.detach(producer), Ok(()));
    assert_eq!(pool.discard(queued), Err(BufferError::StaleBuffer));
    assert_eq!(pool.detach(free), Ok(()));
    assert!(!pool.shutdown_complete());
    assert_eq!(pool.finish_read(reading), Ok(reader));
    assert!(!pool.shutdown_complete());
    assert_eq!(pool.detach(reader), Ok(()));
    assert!(pool.shutdown_complete());
    assert_eq!(pool.finish_read(reading), Err(BufferError::StaleBuffer));
    assert_eq!(pool.attach(), Err(BufferError::ShuttingDown));
}

#[test]
fn shutting_down_one_pool_does_not_change_other_endpoint_pools() {
    let mut first = BufferPool::new();
    let mut sibling = BufferPool::new();
    assert!(!first.shutdown_complete());
    first.begin_shutdown();
    assert!(first.shutdown_complete());

    let buffer = sibling.attach().unwrap();
    let frame = sibling.submit(buffer).unwrap();
    let reading = sibling.begin_read(frame).unwrap();
    assert_eq!(sibling.finish_read(reading), Ok(buffer));
    assert_eq!(sibling.detach(buffer), Ok(()));
    assert!(!sibling.shutdown_complete());
}
