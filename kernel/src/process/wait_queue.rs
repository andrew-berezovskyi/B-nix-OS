//! Wait membership for a single scheduler owner.
//!
//! Hold the same IRQ-masked critical section across the condition check,
//! lifecycle change, and queue operation. Before blocking on a child or input,
//! the caller must check for an already pending outcome or input. Wait entries
//! contain identities, never borrowed user pointers or process roots.

#[cfg(any(feature = "vm-test", test))]
use super::scheduler::{EnqueueError, ReadyQueue};
use super::scheduler::{ThreadId, ownership::Wake};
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
    Deadline(u64),
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum BlockError {
    AlreadyBlocked,
    Full,
}

/// Standalone deadline fixtures use a raw thread identity. The ordinary
/// process scheduler instead retains its exact generation-specific Wake.
pub(crate) trait WaitKey: Copy {
    fn thread(self) -> ThreadId;
}

impl WaitKey for ThreadId {
    fn thread(self) -> ThreadId {
        self
    }
}

impl WaitKey for Wake {
    fn thread(self) -> ThreadId {
        Wake::thread(&self)
    }
}

#[derive(Clone, Copy)]
struct Waiter<W: WaitKey> {
    key: W,
    condition: Condition,
}

pub(crate) struct WaitQueue<const N: usize, W: WaitKey = ThreadId> {
    entries: [Option<Waiter<W>>; N],
    len: usize,
}

impl<const N: usize, W: WaitKey> WaitQueue<N, W> {
    pub(crate) const fn new() -> Self {
        Self {
            entries: [None; N],
            len: 0,
        }
    }

    /// Validate membership before the same exclusive owner parks a Run.
    /// Neither a duplicate wait nor insufficient capacity mutates the queue.
    pub(crate) fn validate_block(&self, thread: ThreadId) -> Result<(), BlockError> {
        if self.find(|waiter| waiter.key.thread() == thread).is_some() {
            return Err(BlockError::AlreadyBlocked);
        }
        if self.len == N {
            return Err(BlockError::Full);
        }
        Ok(())
    }

    /// Record the actual blocking identity under the exclusive scheduler.
    pub(crate) fn block(&mut self, key: W, condition: Condition) -> Result<(), BlockError> {
        self.validate_block(key.thread())?;
        self.entries[self.len] = Some(Waiter { key, condition });
        self.len += 1;
        Ok(())
    }

    /// Publish the wake through the caller's authoritative scheduler owner.
    /// If it rejects the exact key, original condition membership survives.
    #[cfg(any(feature = "vm-test", test))]
    pub(crate) fn notify_with<E>(
        &mut self,
        event: Event,
        wake: impl FnOnce(W) -> Result<(), E>,
    ) -> Result<Option<W>, E> {
        self.take_with(wake, |waiter| waiter.condition == Condition::Event(event))
            .map(|entry| entry.map(|(key, ())| key))
    }

    /// Transfer an authoritative claim and its exact event membership to
    /// the condition owner. A refused claim preserves the original FIFO.
    #[cfg(any(not(feature = "vm-test"), test))]
    pub(crate) fn notify_claim_with<T, E>(
        &mut self,
        event: Event,
        claim: impl FnOnce(W) -> Result<T, E>,
    ) -> Result<Option<(W, T)>, E> {
        self.take_with(claim, |waiter| waiter.condition == Condition::Event(event))
    }

    /// Claim the oldest due generation. The condition owner removes exactly
    /// that deadline before publishing readiness. Refusal keeps FIFO order.
    pub(crate) fn expire_claim_with<T, E>(
        &mut self,
        now: u64,
        claim: impl FnOnce(W) -> Result<T, E>,
    ) -> Result<Option<(W, T)>, E> {
        self.take_with(
            claim,
            |waiter| matches!(waiter.condition, Condition::Deadline(deadline) if now >= deadline),
        )
    }

    /// The serialized VM fixtures keep their original direct wake callback.
    #[cfg(any(feature = "vm-test", test))]
    pub(crate) fn expire_with<E>(
        &mut self,
        now: u64,
        wake: impl FnOnce(W) -> Result<(), E>,
    ) -> Result<Option<W>, E> {
        self.expire_claim_with(now, wake)
            .map(|entry| entry.map(|(key, ())| key))
    }

    #[cfg(not(feature = "vm-test"))]
    pub(crate) fn has_deadline(&self) -> bool {
        self.deadline_count() != 0
    }

    #[cfg(not(feature = "vm-test"))]
    pub(crate) fn deadline_count(&self) -> usize {
        self.entries[..self.len]
            .iter()
            .flatten()
            .filter(|waiter| matches!(waiter.condition, Condition::Deadline(_)))
            .count()
    }

    #[cfg(feature = "vm-test")]
    pub(crate) fn key_for(&self, thread: ThreadId) -> Option<W> {
        self.find(|waiter| waiter.key.thread() == thread)
            .map(|index| self.entries[index].expect("live wait membership").key)
    }

    #[cfg(test)]
    pub(crate) fn cancel(&mut self, thread: ThreadId) -> bool {
        let Some(index) = self.find(|waiter| waiter.key.thread() == thread) else {
            return false;
        };
        self.remove(index);
        true
    }

    fn find(&self, matches: impl Fn(Waiter<W>) -> bool) -> Option<usize> {
        self.entries[..self.len]
            .iter()
            .position(|entry| entry.is_some_and(&matches))
    }

    fn remove(&mut self, index: usize) {
        self.entries.copy_within(index + 1..self.len, index);
        self.len -= 1;
        self.entries[self.len] = None;
    }

    fn take_with<T, E>(
        &mut self,
        claim: impl FnOnce(W) -> Result<T, E>,
        matches: impl Fn(Waiter<W>) -> bool,
    ) -> Result<Option<(W, T)>, E> {
        let Some(index) = self.find(matches) else {
            return Ok(None);
        };
        let key = self.entries[index].expect("waiter in occupied span").key;
        let claimed = claim(key)?;
        self.remove(index);
        Ok(Some((key, claimed)))
    }
}

#[cfg(any(feature = "vm-test", test))]
impl<const N: usize> WaitQueue<N> {
    #[cfg(test)]
    pub(crate) fn notify<const M: usize>(
        &mut self,
        event: Event,
        ready: &mut ReadyQueue<M>,
    ) -> Result<Option<ThreadId>, EnqueueError> {
        self.notify_with(event, |thread| ready.enqueue(thread))
    }

    /// Wake the oldest expired waiter. Repeat until no expired entry remains.
    /// Deadlines and now use the same monotonic unit. The caller bounds clock
    /// arithmetic and guarantees that the clock will not wrap within a wait.
    pub(crate) fn expire<const M: usize>(
        &mut self,
        now: u64,
        ready: &mut ReadyQueue<M>,
    ) -> Result<Option<ThreadId>, EnqueueError> {
        self.expire_with(now, |thread| ready.enqueue(thread))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parent_wait_claim_preserves_membership_until_capacity_and_blocks_early_dispatch() {
        use super::super::scheduler::ownership::{Disposition, Error, Owners};
        let parent = ThreadId::new(1).unwrap();
        let child = ThreadId::new(2).unwrap();
        let peer = ThreadId::new(3).unwrap();
        let event = Event::ChildExited(child);
        let mut owners = Owners::<3, 1, 1>::new().unwrap();
        let mut waiting = WaitQueue::<2, Wake>::new();
        owners.register(parent, 1, 0).unwrap();
        let run = owners.dispatch(0).unwrap().unwrap();
        let wake = owners.park(0, &run).unwrap();
        waiting.block(wake, Condition::Event(event)).unwrap();
        owners.register(peer, 1, 0).unwrap();
        assert_eq!(
            waiting.notify_claim_with(event, |grant| owners.reserve_wake(0, &grant)),
            Err(Error::QueueFull)
        );
        assert_eq!(
            waiting.validate_block(parent),
            Err(BlockError::AlreadyBlocked)
        );
        let run = owners.dispatch(0).unwrap().unwrap();
        assert_eq!(run.thread(), peer);
        owners.finish(0, &run, Disposition::Retired).unwrap();
        assert_eq!(
            waiting.notify_claim_with(event, |grant| {
                if grant.thread() != peer {
                    return Err(Error::NotOwner);
                }
                owners.reserve_wake(0, &grant)
            }),
            Err(Error::NotOwner)
        );
        assert_eq!(
            waiting.validate_block(parent),
            Err(BlockError::AlreadyBlocked)
        );
        let (member, claim) = waiting
            .notify_claim_with(event, |grant| {
                assert_eq!(grant.thread(), parent);
                owners.reserve_wake(0, &grant)
            })
            .unwrap()
            .unwrap();
        assert_eq!(member, wake);
        assert_eq!(waiting.validate_block(parent), Ok(()));
        assert_eq!(
            waiting.notify_claim_with(event, |grant| owners.reserve_wake(0, &grant)),
            Ok(None)
        );
        assert_eq!(owners.validate_wake(0, &wake), Err(Error::StaleGrant));
        assert!(owners.dispatch(0).unwrap().is_none());
        // Only after the caller has installed the deferred wait result does
        // the exact consuming claim allow the parent to become runnable.
        owners.commit_wake(0, claim).unwrap();
        let run = owners.dispatch(0).unwrap().unwrap();
        assert_eq!(run.thread(), parent);
        owners.finish(0, &run, Disposition::Retired).unwrap();
        assert!(owners.is_drained());
    }

    fn id(value: u64) -> NonZeroU64 {
        NonZeroU64::new(value).unwrap()
    }

    #[test]
    fn typed_deadline_wake_is_exact_and_preserves_membership_on_rejection() {
        use super::super::scheduler::ownership::{Disposition, Error, Owners};
        let mut owners = Owners::<2, 1, 2>::new().unwrap();
        let mut waiting = WaitQueue::<2, Wake>::new();
        owners.register(id(1), 1, 0).unwrap();
        owners.register(id(2), 1, 0).unwrap();
        let sleeper = owners.dispatch(0).unwrap().unwrap();
        let sleep = owners.park(0, &sleeper).unwrap();
        waiting.block(sleep, Condition::Deadline(42)).unwrap();
        let peer = owners.dispatch(0).unwrap().unwrap();
        let event = Event::ChildExited(id(1));
        let peer_wait = owners.park(0, &peer).unwrap();
        waiting.block(peer_wait, Condition::Event(event)).unwrap();
        assert!(waiting.has_deadline());
        assert_eq!(
            waiting.expire_with(41, |grant| owners.wake(0, &grant)),
            Ok(None)
        );
        assert!(owners.is_empty(0).unwrap());
        assert_eq!(
            waiting.expire_with(42, |_| Err(Error::StaleGrant)),
            Err(Error::StaleGrant)
        );
        assert!(waiting.has_deadline());
        assert_eq!(
            waiting.expire_with(42, |grant| owners.wake(0, &grant)),
            Ok(Some(sleep))
        );
        assert!(!waiting.has_deadline());
        assert_eq!(
            waiting.expire_with(43, |grant| owners.wake(0, &grant)),
            Ok(None)
        );
        let resumed = owners.dispatch(0).unwrap().unwrap();
        assert_eq!(resumed.thread(), id(1));
        assert_eq!(owners.wake(0, &sleep), Err(Error::StaleGrant));
        owners.finish(0, &resumed, Disposition::Retired).unwrap();
        assert_eq!(
            waiting.notify_with(event, |grant| owners.wake(0, &grant)),
            Ok(Some(peer_wait))
        );
        let resumed = owners.dispatch(0).unwrap().unwrap();
        assert_eq!(resumed.thread(), id(2));
        owners.finish(0, &resumed, Disposition::Retired).unwrap();
        assert!(owners.is_drained());
    }

    #[test]
    fn due_claim_removes_one_fifo_member_before_dispatch_and_preserves_refusals() {
        use super::super::scheduler::ownership::{Disposition, Error, Owners};
        let mut owners = Owners::<3, 1, 1>::new().unwrap();
        let mut waiting = WaitQueue::<2, Wake>::new();
        for pid in [1, 2] {
            owners.register(id(pid), 1, 0).unwrap();
            let run = owners.dispatch(0).unwrap().unwrap();
            let grant = owners.park(0, &run).unwrap();
            waiting.block(grant, Condition::Deadline(7)).unwrap();
        }
        owners.register(id(3), 1, 0).unwrap();
        assert_eq!(
            waiting.expire_claim_with(6, |grant| owners.reserve_wake(0, &grant)),
            Ok(None)
        );
        assert_eq!(
            waiting.expire_claim_with(7, |grant| owners.reserve_wake(0, &grant)),
            Err(Error::QueueFull)
        );
        assert_eq!(waiting.deadline_count(), 2);
        let peer = owners.dispatch(0).unwrap().unwrap();
        owners.finish(0, &peer, Disposition::Retired).unwrap();
        for pid in [1, 2] {
            let (member, claim) = waiting
                .expire_claim_with(7, |grant| owners.reserve_wake(0, &grant))
                .unwrap()
                .unwrap();
            assert_eq!(member.thread(), id(pid));
            assert_eq!(waiting.validate_block(id(pid)), Ok(()));
            assert!(owners.dispatch(0).unwrap().is_none());
            assert_eq!(owners.validate_wake(0, &member), Err(Error::StaleGrant));
            owners.commit_wake(0, claim).unwrap();
            let resumed = owners.dispatch(0).unwrap().unwrap();
            assert_eq!(resumed.thread(), id(pid));
            owners.finish(0, &resumed, Disposition::Retired).unwrap();
        }
        assert_eq!(waiting.deadline_count(), 0);
        assert!(owners.is_drained());
    }

    #[test]
    fn abandoned_deadline_cannot_wake_retired_owner() {
        use super::super::scheduler::ownership::{Error, Owners};
        let mut owners = Owners::<1, 1, 1>::new().unwrap();
        let mut waiting = WaitQueue::<1, Wake>::new();
        owners.register(id(1), 1, 0).unwrap();
        let run = owners.dispatch(0).unwrap().unwrap();
        let old = owners.park(0, &run).unwrap();
        waiting.block(old, Condition::Deadline(7)).unwrap();
        owners.revoke_inactive(0).unwrap();
        assert_eq!(
            waiting.expire_with(7, |grant| owners.wake(0, &grant)),
            Err(Error::UnknownThread)
        );
        assert_eq!(waiting.deadline_count(), 1);
        waiting = WaitQueue::new();
        assert_eq!(waiting.deadline_count(), 0);
        assert!(owners.is_drained());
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
        let grant = owners.park(0, &run).unwrap();
        let event = Event::ChildExited(id(3));
        let mut waiting = WaitQueue::<1, Wake>::new();
        waiting.block(grant, Condition::Event(event)).unwrap();
        owners.register(id(2), 1, 0).unwrap();
        assert_eq!(
            waiting.notify_with(event, |token| owners.wake(0, &token)),
            Err(Error::QueueFull)
        );
        let sibling = owners.dispatch(0).unwrap().unwrap();
        assert_eq!(sibling.thread(), id(2));
        owners.finish(0, &sibling, Disposition::Retired).unwrap();
        assert_eq!(
            waiting.notify_with(event, |token| owners.wake(0, &token)),
            Ok(Some(grant))
        );
        assert_eq!(
            waiting.notify_with(event, |token| owners.wake(0, &token)),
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
    fn stale_grant_cannot_consume_new_wait_membership() {
        use super::super::scheduler::ownership::{Disposition, Error, Owners};
        let mut owners = Owners::<1, 1, 1>::new().unwrap();
        let thread = id(1);
        let event = Event::ChildExited(id(2));
        let mut waiting = WaitQueue::<1, Wake>::new();
        owners.register(thread, 1, 0).unwrap();
        let first = owners.dispatch(0).unwrap().unwrap();
        let old = owners.park(0, &first).unwrap();
        waiting.block(old, Condition::Event(event)).unwrap();
        assert_eq!(
            waiting.notify_with(event, |token| owners.wake(0, &token)),
            Ok(Some(old))
        );
        let next = owners.dispatch(0).unwrap().unwrap();
        waiting.validate_block(thread).unwrap();
        let current = owners.park(0, &next).unwrap();
        waiting.block(current, Condition::Event(event)).unwrap();
        assert_eq!(
            waiting.validate_block(thread),
            Err(BlockError::AlreadyBlocked)
        );
        assert_eq!(
            waiting.notify_with(event, |_| owners.wake(0, &old)),
            Err(Error::StaleGrant)
        );
        assert!(owners.is_empty(0).unwrap());
        assert_eq!(
            waiting.notify_with(event, |token| owners.wake(0, &token)),
            Ok(Some(current))
        );
        assert_eq!(
            waiting.notify_with(event, |token| owners.wake(0, &token)),
            Ok(None)
        );
        let final_run = owners.dispatch(0).unwrap().unwrap();
        owners.finish(0, &final_run, Disposition::Retired).unwrap();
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
