//! Bounded delivery after local root withdrawal. CPU registration, queue
//! authority, and the exact running grant remain with the caller. A row
//! stores only the undelivered value and its physical slot's replay floor.

use super::service_slots::SelectedOwner;
use crate::arch::irq_lock::{Guard, IrqLock};
use crate::process::scheduler::{ThreadId, ownership::Run};

enum Phase<T> {
    Vacant,
    Reserved,
    Published(T),
}

struct Row<T> {
    generation: u64,
    queue: usize,
    phase: Phase<T>,
}

pub(super) struct Inbox<T, const C: usize> {
    rows: IrqLock<[Row<T>; C]>,
}

/// A single-use publication for this borrowed inbox only. No guard or task
/// loan escapes reserve. Abandonment leaves the reservation visible to drain:
/// dropping a ticket cannot manufacture a receipt for an outstanding run.
#[must_use]
pub(super) struct Ticket<'owner, T, const C: usize> {
    inbox: &'owner Inbox<T, C>,
    physical: usize,
    queue: usize,
    generation: u64,
}

/// Stays with the dispatching reducer while the ticket travels to an executor.
/// No public constructor, cloning, cross-thread transfer or raw slot lookup.
#[must_use]
pub(super) struct Receiver<'owner, T, const C: usize> {
    inbox: &'owner Inbox<T, C>,
    physical: usize,
    queue: usize,
    generation: u64,
    local: core::marker::PhantomData<*mut ()>,
}

/// Keep the exact canonical ID and its service row on the reducer, even if
/// another physical row reports first. Neither key is a copied PID lookup.
#[must_use]
pub(super) struct BoundReceiver<'a, T, const C: usize> {
    receiver: Receiver<'a, T, C>,
    owner: SelectedOwner<'a, ThreadId>,
    live: &'a ThreadId,
}

/// Once the row is taken its publication key must still match the returned
/// grant and root receipt. A consumed receiver cannot take a second value.
#[must_use]
pub(super) struct ReturnWitness<'a> {
    owner: SelectedOwner<'a, ThreadId>,
    live: &'a ThreadId,
    physical: usize,
    queue: usize,
    generation: u64,
}

impl ReturnWitness<'_> {
    pub(super) fn confirms(&self, physical: usize, run: &Run, slot: usize) -> bool {
        self.physical == physical
            && self.queue == run.queue()
            && self.generation == run.generation()
            && *self.live == run.thread()
            && self.owner.confirms(slot, run.thread())
    }
}

impl<'a, T: Send + 'static, const C: usize> BoundReceiver<'a, T, C> {
    pub(super) fn try_receive(self) -> Result<(T, ReturnWitness<'a>), Self> {
        let Self {
            receiver,
            owner,
            live,
        } = self;
        let (physical, queue, generation) =
            (receiver.physical, receiver.queue, receiver.generation);
        match receiver.try_receive() {
            Ok(value) => Ok((
                value,
                ReturnWitness {
                    owner,
                    live,
                    physical,
                    queue,
                    generation,
                },
            )),
            Err(receiver) => Err(Self {
                receiver,
                owner,
                live,
            }),
        }
    }
}

impl<'a, T, const C: usize> Receiver<'a, T, C> {
    pub(super) fn bind(
        self,
        owner: SelectedOwner<'a, ThreadId>,
        live: &'a ThreadId,
    ) -> BoundReceiver<'a, T, C> {
        assert!(
            owner.confirms(owner.index(), *live),
            "dispatch row and registered ID disagree"
        );
        BoundReceiver {
            receiver: self,
            owner,
            live,
        }
    }
}

impl<T: Send + 'static, const C: usize> Receiver<'_, T, C> {
    /// Early polling must return the same authority, never reopen the row.
    pub(super) fn try_receive(self) -> Result<T, Self> {
        self.inbox
            .take_exact(self.physical, self.queue, self.generation)
            .ok_or(self)
    }
}

impl<T: Send + 'static, const C: usize> Inbox<T, C> {
    pub(super) const fn new() -> Self {
        Self {
            rows: IrqLock::new(
                [const {
                    Row {
                        generation: 0,
                        queue: 0,
                        phase: Phase::Vacant,
                    }
                }; C],
            ),
        }
    }

    // The leaf covers only fixed bookkeeping and moves. Never nest another
    // owner or run callbacks, task code, I/O or a payload destructor here.
    fn lock(&self) -> Guard<'_, [Row<T>; C]> {
        loop {
            if let Some(guard) = self.rows.try_lock() {
                return guard;
            }
            core::hint::spin_loop();
        }
    }

    /// Use the post-dispatch Run generation, never a ready FIFO stamp.
    /// A consumed MAX is terminal. No operation increments or wraps it here.
    fn reserve_exact(
        &self,
        physical: usize,
        queue: usize,
        generation: u64,
    ) -> Option<Ticket<'_, T, C>> {
        if queue >= C {
            return None;
        }
        let mut rows = self.lock();
        let row = rows.get_mut(physical)?;
        if !matches!(row.phase, Phase::Vacant) || generation <= row.generation {
            return None;
        }
        row.generation = generation;
        row.queue = queue;
        row.phase = Phase::Reserved;
        Some(Ticket {
            inbox: self,
            physical,
            queue,
            generation,
        })
    }

    pub(super) fn reserve_pair(
        &self,
        physical: usize,
        queue: usize,
        generation: u64,
    ) -> Option<(Ticket<'_, T, C>, Receiver<'_, T, C>)> {
        let ticket = self.reserve_exact(physical, queue, generation)?;
        let receiver = Receiver {
            inbox: self,
            physical,
            queue,
            generation,
            local: core::marker::PhantomData,
        };
        Some((ticket, receiver))
    }

    /// Only the consumer of the exact publication can reopen this row.
    /// Retain the high-water mark even after moving the result out.
    fn take_exact(&self, physical: usize, queue: usize, generation: u64) -> Option<T> {
        let mut rows = self.lock();
        let row = rows.get_mut(physical)?;
        if row.queue != queue
            || row.generation != generation
            || !matches!(row.phase, Phase::Published(_))
        {
            return None;
        }
        let Phase::Published(value) = core::mem::replace(&mut row.phase, Phase::Vacant) else {
            unreachable!("exact completion phase checked under the same leaf");
        };
        Some(value)
    }

    #[cfg(test)]
    pub(super) fn reserve(
        &self,
        physical: usize,
        queue: usize,
        generation: u64,
    ) -> Option<Ticket<'_, T, C>> {
        self.reserve_exact(physical, queue, generation)
    }

    #[cfg(test)]
    pub(super) fn take(&self, physical: usize, queue: usize, generation: u64) -> Option<T> {
        self.take_exact(physical, queue, generation)
    }

    /// A coherent snapshot, including every producer still executing.
    /// Stop new dispatch separately before using this as a shutdown check.
    pub(super) fn is_empty(&self) -> bool {
        self.lock()
            .iter()
            .all(|row| matches!(row.phase, Phase::Vacant))
    }
}

impl<T: Send + 'static, const C: usize> Ticket<'_, T, C> {
    /// The sole producer moves its entire completion or retains it on refusal.
    /// A failed publication must never implicitly release the running grant.
    pub(super) fn publish(self, value: T) -> Result<(), T> {
        let mut rows = self.inbox.lock();
        let Some(row) = rows.get_mut(self.physical) else {
            return Err(value);
        };
        if row.queue != self.queue
            || row.generation != self.generation
            || !matches!(row.phase, Phase::Reserved)
        {
            return Err(value);
        }
        row.phase = Phase::Published(value);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arch::irq_lock::test_interrupts_enabled;

    #[test]
    fn reducer_keeps_exact_authority_while_two_executors_publish_in_reverse() {
        let inbox = Inbox::<u64, 2>::new();
        let (a, first) = inbox.reserve_pair(0, 1, 7).unwrap();
        let (b, second) = inbox.reserve_pair(1, 0, 8).unwrap();
        std::thread::scope(|scope| {
            scope.spawn(move || b.publish(28).unwrap()).join().unwrap();
            let Err(first) = first.try_receive() else {
                panic!("consumed a peer result");
            };
            assert_eq!(second.try_receive().ok(), Some(28));
            assert!(!inbox.is_empty());
            scope.spawn(move || a.publish(17).unwrap()).join().unwrap();
            assert_eq!(first.try_receive().ok(), Some(17));
        });
        assert!(inbox.is_empty());
        assert!(inbox.reserve_pair(0, 1, 7).is_none());
        assert!(test_interrupts_enabled());
    }

    #[test]
    fn only_one_pending_or_published_value_per_physical_owner() {
        let inbox = Inbox::<String, 4>::new();
        assert!(inbox.is_empty());
        let ticket = inbox.reserve(3, 0, 7).unwrap();
        assert!(!inbox.is_empty());
        assert!(inbox.reserve(3, 0, 7).is_none());
        assert!(inbox.reserve(3, 1, 8).is_none());
        assert_eq!(inbox.take(3, 0, 7), None);
        ticket.publish(String::from("owned")).unwrap();
        assert!(inbox.reserve(3, 0, 8).is_none());
        for (slot, queue, generation) in [(0, 0, 7), (3, 3, 7), (3, 0, 6), (3, 0, 8), (3, 0, 0)] {
            assert_eq!(inbox.take(slot, queue, generation), None);
            assert!(!inbox.is_empty());
        }
        assert_eq!(inbox.take(3, 0, 7).as_deref(), Some("owned"));
        assert_eq!(inbox.take(3, 0, 7), None);
        assert!(inbox.is_empty());
        assert!(inbox.reserve(3, 0, 7).is_none());
        assert!(inbox.reserve(3, 1, 6).is_none());
        let next = inbox.reserve(3, 0, 8).unwrap();
        next.publish(String::from("later")).unwrap();
        assert_eq!(inbox.take(3, 0, 8).as_deref(), Some("later"));
        assert!(test_interrupts_enabled());
    }

    #[test]
    fn invalid_routes_zero_and_generation_exhaustion_never_consume_a_row() {
        let zero = Inbox::<(), 0>::new();
        assert!(zero.reserve(0, 0, 1).is_none());
        assert_eq!(zero.take(0, 0, 1), None);
        assert!(zero.is_empty());
        let inbox = Inbox::<u32, 2>::new();
        for (slot, queue, generation) in [
            (0, 0, 0),
            (0, 2, 1),
            (2, 0, 1),
            (usize::MAX, 0, 1),
            (0, usize::MAX, 1),
        ] {
            assert!(inbox.reserve(slot, queue, generation).is_none());
            assert_eq!(inbox.take(slot, queue, generation), None);
            assert!(inbox.is_empty());
        }
        inbox.reserve(0, 1, u64::MAX).unwrap().publish(6).unwrap();
        assert_eq!(inbox.take(0, 1, u64::MAX), Some(6));
        for generation in [0, 1, u64::MAX - 1, u64::MAX] {
            assert!(inbox.reserve(0, 1, generation).is_none());
        }
        inbox.reserve(1, 0, 1).unwrap().publish(7).unwrap();
        assert_eq!(inbox.take(1, 0, 1), Some(7));
        assert!(inbox.is_empty());
    }

    #[test]
    fn refused_publication_preserves_both_payloads_and_the_current_reservation() {
        let inbox = Inbox::<Box<u32>, 2>::new();
        let first = inbox.reserve(1, 0, 2).unwrap();
        let other = Inbox::<Box<u32>, 2>::new();
        let unrelated = other.reserve(1, 0, 2).unwrap();
        // Only these private tests can construct stale or duplicate evidence.
        let stale = Ticket { ..first };
        let duplicate = Ticket { ..first };
        let wrong_queue = Ticket { queue: 1, ..first };
        let absent = Ticket {
            physical: 2,
            ..first
        };
        let mut rejected = Box::new(12);
        let original = core::ptr::from_ref(rejected.as_ref());
        for grant in [wrong_queue, absent] {
            rejected = grant.publish(rejected).unwrap_err();
            assert_eq!(core::ptr::from_ref(rejected.as_ref()), original);
        }
        first.publish(Box::new(11)).unwrap();
        unrelated.publish(Box::new(20)).unwrap();
        rejected = duplicate.publish(rejected).unwrap_err();
        assert_eq!(inbox.take(1, 0, 2).as_deref(), Some(&11));
        assert_eq!(other.take(1, 0, 2).as_deref(), Some(&20));
        let successor = inbox.reserve(1, 0, 3).unwrap();
        rejected = stale.publish(rejected).unwrap_err();
        assert_eq!(core::ptr::from_ref(rejected.as_ref()), original);
        assert_eq!(inbox.take(1, 0, 2), None);
        successor.publish(rejected).unwrap();
        let value = inbox.take(1, 0, 3).unwrap();
        assert_eq!(core::ptr::from_ref(value.as_ref()), original);
        assert!(inbox.is_empty() && other.is_empty());
    }

    #[test]
    fn outstanding_tickets_keep_drain_closed_and_guards_restore_the_original_if() {
        let inbox = Inbox::<Result<u32, u32>, 2>::new();
        let local = IrqLock::new(());
        let guard = local.try_lock().unwrap();
        {
            let _abandoned = inbox.reserve(0, 1, 1).unwrap();
        }
        assert!(!inbox.is_empty());
        assert!(inbox.reserve(0, 1, 2).is_none());
        assert_eq!(inbox.take(0, 1, 1), None);
        inbox.reserve(1, 0, 4).unwrap().publish(Err(5)).unwrap();
        assert_eq!(inbox.take(1, 0, 4), Some(Err(5)));
        assert!(!test_interrupts_enabled());
        drop(guard);
        assert!(test_interrupts_enabled());
        assert!(!inbox.is_empty());
    }

    #[test]
    fn racing_producers_charge_only_one_run_and_destruction_happens_outside_the_leaf() {
        #[derive(Debug)]
        struct Payload(u64);

        impl Drop for Payload {
            fn drop(&mut self) {
                assert!(test_interrupts_enabled());
            }
        }

        let inbox = Inbox::<Payload, 2>::new();
        let start = std::sync::Barrier::new(2);
        let submit = |generation| {
            start.wait();
            let Some(grant) = inbox.reserve(1, 0, generation) else {
                assert!(test_interrupts_enabled());
                return None;
            };
            assert!(test_interrupts_enabled());
            grant.publish(Payload(generation)).unwrap();
            assert!(test_interrupts_enabled());
            Some(generation)
        };
        let winner = std::thread::scope(|scope| {
            let first = scope.spawn(|| submit(4));
            let second = scope.spawn(|| submit(5));
            match (first.join().unwrap(), second.join().unwrap()) {
                (Some(generation), None) | (None, Some(generation)) => generation,
                _ => panic!("one physical row must have exactly one producer"),
            }
        });
        assert!(!inbox.is_empty());
        assert!(inbox.take(1, 0, 9 - winner).is_none());
        let delivered = inbox.take(1, 0, winner).unwrap();
        assert!(inbox.is_empty());
        assert_eq!(delivered.0, winner);
        drop(delivered);
    }

    #[test]
    fn independent_producers_publish_before_the_single_consumer_releases_capacity() {
        let inbox = Inbox::<Box<usize>, 4>::new();
        let ready = std::sync::Barrier::new(4);
        std::thread::scope(|scope| {
            for slot in 0..4 {
                let inbox = &inbox;
                let ready = &ready;
                let ticket = inbox.reserve(slot, 3 - slot, 10 + slot as u64).unwrap();
                scope.spawn(move || {
                    assert!(test_interrupts_enabled());
                    ready.wait();
                    ticket.publish(Box::new(slot)).unwrap();
                    assert!(test_interrupts_enabled());
                });
            }
            assert!(!inbox.is_empty());
        });
        for slot in [1, 3, 0, 2] {
            assert!(!inbox.is_empty());
            assert_eq!(
                inbox.take(slot, 3 - slot, 10 + slot as u64).as_deref(),
                Some(&slot)
            );
        }
        assert!(inbox.is_empty());
        assert!(test_interrupts_enabled());
    }
}
