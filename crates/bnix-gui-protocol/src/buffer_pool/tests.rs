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
