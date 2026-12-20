//! Wait membership for a single scheduler owner.
//!
//! Hold the same IRQ-masked critical section across the condition check,
//! lifecycle change, and queue operation. Before blocking on a child or input,
//! the caller must check for an already pending outcome or input. Wait entries
//! contain identities, never borrowed user pointers or process roots.

use super::scheduler::ThreadId;
#[cfg(any(feature = "vm-test", test))]
use super::scheduler::{EnqueueError, ReadyQueue};
#[cfg(test)]
use core::num::NonZeroU64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Event {
    ChildExited(ThreadId),
    #[cfg(test)]
    InputReady(NonZeroU64),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Condition {
    Event(Event),
    #[cfg(any(feature = "vm-test", test))]
    Deadline(u64),
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum BlockError {
    AlreadyBlocked,
    Full,
}

#[derive(Clone, Copy)]
struct Waiter {
    thread: ThreadId,
    condition: Condition,
}

pub(crate) struct WaitQueue<const N: usize> {
    entries: [Option<Waiter>; N],
    len: usize,
}

impl<const N: usize> WaitQueue<N> {
    pub(crate) const fn new() -> Self {
        Self {
            entries: [None; N],
            len: 0,
        }
    }

    /// Park a running thread. The caller must keep it outside the ready queue.
    pub(crate) fn block(
        &mut self,
        thread: ThreadId,
        condition: Condition,
    ) -> Result<(), BlockError> {
        if self.find(|waiter| waiter.thread == thread).is_some() {
            return Err(BlockError::AlreadyBlocked);
        }
        if self.len == N {
            return Err(BlockError::Full);
        }
        self.entries[self.len] = Some(Waiter { thread, condition });
        self.len += 1;
        Ok(())
    }

    /// Notify the oldest waiter observing this event. Its membership survives
    /// a failed ready-queue insertion so the caller can retry without loss.
    #[cfg(test)]
    pub(crate) fn notify<const M: usize>(
        &mut self,
        event: Event,
        ready: &mut ReadyQueue<M>,
    ) -> Result<Option<ThreadId>, EnqueueError> {
        self.notify_with(event, |thread| ready.enqueue(thread))
    }

    /// Publish the wake through the caller's authoritative scheduler owner.
    /// If it rejects the transition, the original wait membership survives.
    pub(crate) fn notify_with<E>(
        &mut self,
        event: Event,
        wake: impl FnOnce(ThreadId) -> Result<(), E>,
    ) -> Result<Option<ThreadId>, E> {
        self.wake_with(wake, |waiter| waiter.condition == Condition::Event(event))
    }

    /// Wake the oldest expired waiter. Repeat until no expired entry remains.
    /// Deadlines and now use the same monotonic unit. The caller bounds clock
    /// arithmetic and guarantees that the clock will not wrap within a wait.
    #[cfg(any(feature = "vm-test", test))]
    pub(crate) fn expire<const M: usize>(
        &mut self,
        now: u64,
        ready: &mut ReadyQueue<M>,
    ) -> Result<Option<ThreadId>, EnqueueError> {
        self.wake_with(
            |thread| ready.enqueue(thread),
            |waiter| matches!(waiter.condition, Condition::Deadline(deadline) if now >= deadline),
        )
    }

    pub(crate) fn cancel(&mut self, thread: ThreadId) -> bool {
        let Some(index) = self.find(|waiter| waiter.thread == thread) else {
            return false;
        };
        self.remove(index);
        true
    }

    fn find(&self, matches: impl Fn(Waiter) -> bool) -> Option<usize> {
        self.entries[..self.len]
            .iter()
            .position(|entry| entry.is_some_and(&matches))
    }

    fn remove(&mut self, index: usize) {
        self.entries.copy_within(index + 1..self.len, index);
        self.len -= 1;
        self.entries[self.len] = None;
    }

    fn wake_with<E>(
        &mut self,
        wake: impl FnOnce(ThreadId) -> Result<(), E>,
        matches: impl Fn(Waiter) -> bool,
    ) -> Result<Option<ThreadId>, E> {
        let Some(index) = self.find(matches) else {
            return Ok(None);
        };
        let thread = self.entries[index].expect("waiter in occupied span").thread;
        wake(thread)?;
        self.remove(index);
        Ok(Some(thread))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(value: u64) -> NonZeroU64 {
        NonZeroU64::new(value).unwrap()
    }

    #[test]
    fn matching_events_wake_fifo_without_affecting_other_waits() {
        let mut ready = ReadyQueue::<4>::new();
        let mut wait = WaitQueue::<4>::new();
        let child = Event::ChildExited(id(9));
        let input = Event::InputReady(id(9));
        wait.block(id(1), Condition::Event(child)).unwrap();
        wait.block(id(2), Condition::Event(input)).unwrap();
        wait.block(id(3), Condition::Event(child)).unwrap();
        assert_eq!(wait.notify(child, &mut ready), Ok(Some(id(1))));
        assert_eq!(wait.notify(child, &mut ready), Ok(Some(id(3))));
        assert_eq!(wait.notify(child, &mut ready), Ok(None));
        assert_eq!(wait.notify(input, &mut ready), Ok(Some(id(2))));
        for thread in [id(1), id(3), id(2)] {
            assert_eq!(ready.dequeue(), Some(thread));
        }
        assert_eq!(ready.dequeue(), None);
    }

    #[test]
    fn full_ready_queue_preserves_pending_wakeup() {
        let mut ready = ReadyQueue::<1>::new();
        let mut wait = WaitQueue::<1>::new();
        let child = Event::ChildExited(id(3));
        ready.enqueue(id(4)).unwrap();
        wait.block(id(1), Condition::Event(child)).unwrap();
        assert_eq!(wait.notify(child, &mut ready), Err(EnqueueError::Full));
        assert_eq!(ready.dequeue(), Some(id(4)));
        assert_eq!(wait.notify(child, &mut ready), Ok(Some(id(1))));
        assert_eq!(wait.notify(child, &mut ready), Ok(None));
    }

    #[test]
    fn blocked_membership_survives_rejected_authoritative_wake() {
        use super::super::scheduler::ownership::{Disposition, Error, Owners};
        let mut owners = Owners::<2, 1, 1>::new().unwrap();
        owners.register(id(1), 1, 0).unwrap();
        let run = owners.dispatch(0).unwrap().unwrap();
        owners.finish(0, &run, Disposition::Blocked).unwrap();
        let event = Event::ChildExited(id(3));
        let mut waiting = WaitQueue::<1>::new();
        waiting.block(id(1), Condition::Event(event)).unwrap();
        owners.register(id(2), 1, 0).unwrap();
        assert_eq!(
            waiting.notify_with(event, |thread| owners.wake(thread, 0)),
            Err(Error::QueueFull)
        );
        let sibling = owners.dispatch(0).unwrap().unwrap();
        assert_eq!(sibling.thread(), id(2));
        owners.finish(0, &sibling, Disposition::Retired).unwrap();
        assert_eq!(
            waiting.notify_with(event, |thread| owners.wake(thread, 0)),
            Ok(Some(id(1)))
        );
        assert_eq!(
            waiting.notify_with(event, |thread| owners.wake(thread, 0)),
            Ok(None)
        );
        let renewed = owners.dispatch(0).unwrap().unwrap();
        assert_eq!(renewed.thread(), id(1));
        assert_eq!(
            owners.finish(0, &run, Disposition::Retired),
            Err(Error::StaleGrant)
        );
        owners.finish(0, &renewed, Disposition::Retired).unwrap();
        assert!(owners.is_drained());
    }

    #[test]
    fn deadline_wake_checks_monotonic_boundary_and_nonmatching_entries() {
        let mut ready = ReadyQueue::<3>::new();
        let mut wait = WaitQueue::<3>::new();
        wait.block(id(1), Condition::Deadline(12)).unwrap();
        wait.block(id(2), Condition::Deadline(8)).unwrap();
        wait.block(id(3), Condition::Event(Event::InputReady(id(1))))
            .unwrap();
        assert_eq!(wait.expire(7, &mut ready), Ok(None));
        assert_eq!(wait.expire(8, &mut ready), Ok(Some(id(2))));
        assert_eq!(wait.expire(8, &mut ready), Ok(None));
        assert_eq!(wait.expire(12, &mut ready), Ok(Some(id(1))));
        assert_eq!(wait.expire(u64::MAX, &mut ready), Ok(None));
        assert!(wait.cancel(id(3)));
    }

    #[test]
    fn rejects_duplicate_block_and_recovers_capacity_after_cancellation() {
        let mut empty = WaitQueue::<0>::new();
        assert_eq!(
            empty.block(id(1), Condition::Deadline(1)),
            Err(BlockError::Full)
        );
        let mut wait = WaitQueue::<1>::new();
        wait.block(id(1), Condition::Deadline(5)).unwrap();
        assert_eq!(
            wait.block(id(1), Condition::Deadline(9)),
            Err(BlockError::AlreadyBlocked)
        );
        assert_eq!(
            wait.block(id(2), Condition::Deadline(5)),
            Err(BlockError::Full)
        );
        assert!(wait.cancel(id(1)));
        assert!(!wait.cancel(id(1)));
        assert_eq!(wait.block(id(2), Condition::Deadline(5)), Ok(()));
    }
}
