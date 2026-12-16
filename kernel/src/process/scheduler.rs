//! FIFO of ready threads for the single-BSP scheduler.
//!
//! The caller serializes mutations with IRQs masked. The queue contains only
//! ready threads. The scheduler owns task state and enqueues a running thread
//! at the tail when it yields or is preempted. A blocked or exiting thread
//! stays outside the queue until a valid wakeup makes it ready again.

use core::num::NonZeroU64;

#[cfg(any(feature = "vm-test", test))]
pub(crate) mod ownership;

pub(crate) type ThreadId = NonZeroU64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EnqueueError {
    AlreadyReady,
    Full,
}

pub(crate) struct ReadyQueue<const N: usize> {
    slots: [Option<ThreadId>; N],
    head: usize,
    len: usize,
}

impl<const N: usize> ReadyQueue<N> {
    pub(crate) const fn new() -> Self {
        Self {
            slots: [None; N],
            head: 0,
            len: 0,
        }
    }

    /// Append a ready thread. Failure leaves the queue unchanged.
    pub(crate) fn enqueue(&mut self, id: ThreadId) -> Result<(), EnqueueError> {
        if self.position(id).is_some() {
            return Err(EnqueueError::AlreadyReady);
        }
        if self.len == N {
            return Err(EnqueueError::Full);
        }
        let tail = self.index(self.len);
        self.slots[tail] = Some(id);
        self.len += 1;
        Ok(())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub(crate) fn dequeue(&mut self) -> Option<ThreadId> {
        if self.is_empty() {
            return None;
        }
        let first = self.slots[self.head].take();
        self.head = self.index(1);
        self.len -= 1;
        first
    }

    /// Retire a ready thread without changing the order of its siblings.
    #[cfg(any(feature = "vm-test", test))]
    pub(crate) fn remove(&mut self, id: ThreadId) -> bool {
        let Some(position) = self.position(id) else {
            return false;
        };
        for offset in position..self.len - 1 {
            self.slots[self.index(offset)] = self.slots[self.index(offset + 1)];
        }
        let last = self.index(self.len - 1);
        self.slots[last] = None;
        self.len -= 1;
        true
    }

    fn position(&self, id: ThreadId) -> Option<usize> {
        (0..self.len).find(|&offset| self.slots[self.index(offset)] == Some(id))
    }

    // Every caller has a nonzero capacity and an offset at most N. Compute a
    // single wrap without adding the capacity to the head.
    fn index(&self, offset: usize) -> usize {
        let until_wrap = N - self.head;
        if offset < until_wrap {
            self.head + offset
        } else {
            offset - until_wrap
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(id: u64) -> ThreadId {
        ThreadId::new(id).unwrap()
    }

    #[test]
    fn rotates_sixteen_ready_threads_in_fifo_order() {
        let mut queue = ReadyQueue::<16>::new();
        for id in 1..=16 {
            queue.enqueue(thread(id)).unwrap();
        }
        for _ in 0..1000 {
            for id in 1..=16 {
                assert_eq!(queue.dequeue(), Some(thread(id)));
                queue.enqueue(thread(id)).unwrap();
            }
        }
        for id in 1..=16 {
            assert_eq!(queue.dequeue(), Some(thread(id)));
        }
        assert_eq!(queue.dequeue(), None);
    }

    #[test]
    fn rejects_duplicate_and_exhausted_wakeups_without_reordering() {
        let mut queue = ReadyQueue::<2>::new();
        queue.enqueue(thread(2)).unwrap();
        assert_eq!(queue.enqueue(thread(2)), Err(EnqueueError::AlreadyReady));
        queue.enqueue(thread(1)).unwrap();
        assert_eq!(queue.enqueue(thread(2)), Err(EnqueueError::AlreadyReady));
        assert_eq!(queue.enqueue(thread(3)), Err(EnqueueError::Full));
        assert_eq!(queue.dequeue(), Some(thread(2)));
        assert_eq!(queue.dequeue(), Some(thread(1)));
        assert_eq!(queue.dequeue(), None);
    }

    #[test]
    fn cancels_wrapped_entries_and_reuses_reclaimed_capacity() {
        let mut queue = ReadyQueue::<4>::new();
        for id in 1..=4 {
            queue.enqueue(thread(id)).unwrap();
        }
        assert_eq!(queue.dequeue(), Some(thread(1)));
        assert_eq!(queue.dequeue(), Some(thread(2)));
        queue.enqueue(thread(5)).unwrap();
        queue.enqueue(thread(6)).unwrap();
        assert!(queue.remove(thread(4)));
        assert!(queue.remove(thread(6)));
        assert!(!queue.remove(thread(9)));
        queue.enqueue(thread(4)).unwrap();
        assert!(queue.remove(thread(3)));
        assert_eq!(queue.dequeue(), Some(thread(5)));
        assert_eq!(queue.dequeue(), Some(thread(4)));
        assert_eq!(queue.dequeue(), None);
    }

    #[test]
    fn handles_empty_zero_capacity_and_single_slot() {
        let mut empty = ReadyQueue::<0>::new();
        assert_eq!(empty.enqueue(thread(1)), Err(EnqueueError::Full));
        assert_eq!(empty.dequeue(), None);
        assert!(!empty.remove(thread(1)));

        let mut single = ReadyQueue::<1>::new();
        assert_eq!(single.dequeue(), None);
        single.enqueue(thread(1)).unwrap();
        assert_eq!(single.dequeue(), Some(thread(1)));
        single.enqueue(thread(1)).unwrap();
        assert!(single.remove(thread(1)));
        assert_eq!(single.dequeue(), None);
    }
}
