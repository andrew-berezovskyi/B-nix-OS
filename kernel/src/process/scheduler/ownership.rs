//! Bounded ownership policy for per-CPU ready queues.
//!
//! One scheduler lock must serialize this entire table, including every
//! queue and migration reservation. No thread references leave the table.
//! A grant moves only a ready thread, after removing it from dispatch.
//! Running contexts must return to their owner before any migration.
//! Ready entries, active Runs, pending child admissions, wake claims and
//! source rollback reservations occupy at most Q slots per CPU. Pending
//! publications reserve stamp capacity without assigning FIFO order early.
//! Logical draining closes admission before withdrawing an empty owner.

use super::{ReadyQueue, ThreadId};

pub(crate) type Cpu = usize;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Error {
    InvalidCpu,
    CpuUnavailable,
    InvalidAffinity,
    Duplicate,
    UnknownThread,
    ForbiddenCpu,
    NotOwner,
    #[cfg(any(feature = "vm-test", test))]
    WrongState,
    StaleGrant,
    ActiveGrant,
    TableFull,
    QueueFull,
    GenerationExhausted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Admission {
    Eligible,
    #[cfg(any(not(feature = "vm-test"), test))]
    ParkedKernel,
    #[cfg(any(not(feature = "vm-test"), test))]
    Absent,
    #[cfg(test)]
    Draining,
    #[cfg(test)]
    Drained,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Ready {
        cpu: Cpu,
        order: u64,
    },
    #[cfg(any(feature = "vm-test", test))]
    Moving {
        from: Cpu,
        to: Cpu,
        order: u64,
        generation: u64,
    },
    Running {
        cpu: Cpu,
        generation: u64,
    },
    #[cfg(any(not(feature = "vm-test"), test))]
    Returning {
        cpu: Cpu,
        generation: u64,
    },
    Blocked {
        cpu: Cpu,
        generation: u64,
    },
    #[cfg(any(not(feature = "vm-test"), test))]
    PendingChild {
        parent_cpu: Cpu,
        // The configured affinity mask limits queues to 64. Use the
        // discriminant padding instead of widening every live entry.
        child_cpu: u8,
        parent: ThreadId,
        parent_generation: u64,
    },
    Waking {
        cpu: Cpu,
        generation: u64,
    },
}

#[derive(Clone, Copy)]
struct Thread {
    id: ThreadId,
    affinity: u64,
    state: State,
}

#[cfg(any(feature = "vm-test", test))]
#[must_use]
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Migration {
    id: ThreadId,
    from: Cpu,
    to: Cpu,
    generation: u64,
}

#[must_use]
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Run {
    id: ThreadId,
    cpu: Cpu,
    generation: u64,
}

impl Run {
    /// Logical owner of this exact generation, independent of the CPU
    /// currently reducing its result. Never use it as a physical slot.
    pub(crate) fn queue(&self) -> Cpu {
        self.cpu
    }

    pub(crate) fn thread(&self) -> ThreadId {
        self.id
    }

    #[cfg(any(not(feature = "vm-test"), test))]
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }
}

/// A provisional child occupies canonical runnable capacity without being
/// dispatchable. The exact parent Run owns one consuming grant.
#[cfg(any(not(feature = "vm-test"), test))]
#[must_use]
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ChildGrant {
    child: ThreadId,
    parent: ThreadId,
    parent_cpu: Cpu,
    child_cpu: Cpu,
    parent_generation: u64,
}

/// Exact lifetime of one suspended running context. Copies may be retained
/// by condition membership, but only the matching current block can wake.
#[must_use]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Wake {
    id: ThreadId,
    cpu: Cpu,
    generation: u64,
}

impl Wake {
    pub(crate) fn destination(&self) -> Cpu {
        self.cpu
    }

    pub(crate) fn thread(&self) -> ThreadId {
        self.id
    }
}

/// Exact reserved wake publication. The suspended continuation remains
/// undispatched while the condition owner completes its operation.
#[must_use]
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct WakeClaim {
    wake: Wake,
}

impl WakeClaim {
    pub(crate) fn destination(&self) -> Cpu {
        self.wake.destination()
    }
}

/// Consuming IPC return authority. The Run remains the CPU's sole active
/// context, but cannot finish or park independently during publication.
#[cfg(any(not(feature = "vm-test"), test))]
#[must_use]
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ReturnGrant {
    sender: Run,
    peer: Option<WakeClaim>,
}

pub(crate) enum Disposition {
    Ready,
    Retired,
}

/// Boot observations convey no queue or task authority.
#[cfg(any(not(feature = "vm-test"), test))]
#[derive(Debug, Eq, PartialEq)]
pub(crate) struct BootSnapshot {
    pub(crate) bsp_slot: Cpu,
    pub(crate) parked: usize,
    pub(crate) parked_mask: u64,
    pub(crate) eligible: usize,
}

pub(crate) struct Owners<const N: usize, const C: usize, const Q: usize> {
    entries: [Option<Thread>; N],
    ready: [ReadyQueue<Q>; C],
    reservations: [usize; C],
    admission: [Admission; C],
    generation: u64,
}

impl<const N: usize, const C: usize, const Q: usize> Owners<N, C, Q> {
    pub(crate) fn new() -> Result<Self, Error> {
        if !(1..=64).contains(&C) {
            return Err(Error::InvalidCpu);
        }
        Ok(Self {
            entries: [None; N],
            ready: [const { ReadyQueue::new() }; C],
            reservations: [0; C],
            admission: [Admission::Eligible; C],
            generation: 0,
        })
    }

    /// Install the bootstrap policy before any task exists. The canonical
    /// table distinguishes parked kernel participants from nonexistent lanes.
    /// Neither class may admit, dispatch or receive a native task.
    #[cfg(any(not(feature = "vm-test"), test))]
    pub(crate) fn for_boot(secondary: [Option<usize>; C]) -> Result<Self, Error> {
        let mut table = Self::new()?;
        if secondary[0].is_some() {
            return Err(Error::InvalidCpu);
        }
        for (cpu, physical) in secondary.into_iter().enumerate().skip(1) {
            table.admission[cpu] = if physical.is_some() {
                Admission::ParkedKernel
            } else {
                Admission::Absent
            };
        }
        Ok(table)
    }

    /// Observe the installed admission policy and sole initial task together.
    /// Hardware slots are dense at boot, except that an unconfirmed cohort
    /// leaves only the BSP at its original physical slot.
    #[cfg(any(not(feature = "vm-test"), test))]
    pub(crate) fn boot_snapshot(&self, init: ThreadId, physical: &[u8; C]) -> Option<BootSnapshot> {
        let mut live = self.entries.iter().flatten();
        let initial = live.next()?;
        if live.next().is_some()
            || initial.id != init
            || initial.affinity != 1
            || initial.state != (State::Ready { cpu: 0, order: 1 })
            || self.generation != 1
            || self.reservations != [0; C]
        {
            return None;
        }

        let bsp_slot = usize::from(physical[0]);
        let mut parked_mask = 0_u64;
        let mut parked = 0;
        let mut eligible = 0;
        for (queue, (&admission, &slot)) in self.admission.iter().zip(physical).enumerate() {
            let fifo = &self.ready[queue];
            if fifo.head != 0
                || fifo.len != usize::from(queue == 0)
                || fifo
                    .slots
                    .iter()
                    .enumerate()
                    .any(|(index, &entry)| entry != (queue == 0 && index == 0).then_some(init))
            {
                return None;
            }
            match admission {
                Admission::Eligible if queue == 0 && bsp_slot < C => eligible += 1,
                Admission::Absent if queue != 0 && slot == u8::MAX => {}
                Admission::ParkedKernel if queue == parked + 1 => {
                    // Secondary queue ordinals skip the physical bootstrap slot.
                    let expected = queue - usize::from(queue <= bsp_slot);
                    if usize::from(slot) != expected {
                        return None;
                    }
                    parked_mask |= 1_u64 << expected;
                    parked += 1;
                }
                _ => return None,
            }
        }
        if parked != 0 && bsp_slot > parked {
            return None;
        }
        Some(BootSnapshot {
            bsp_slot,
            parked,
            parked_mask,
            eligible,
        })
    }

    pub(crate) fn register(&mut self, id: ThreadId, affinity: u64, cpu: Cpu) -> Result<(), Error> {
        let index = self.registration_slot(id, affinity, cpu)?;
        let order = self.stamp()?;
        self.entries[index] = Some(Thread {
            id,
            affinity,
            state: State::Ready { cpu, order },
        });
        self.ready[cpu]
            .enqueue(id)
            .expect("registered task owns one ready slot");
        Ok(())
    }

    fn registration_slot(&self, id: ThreadId, affinity: u64, cpu: Cpu) -> Result<usize, Error> {
        self.require_cpu(cpu)?;
        Self::require_affinity_mask(affinity)?;
        Self::require_affinity(affinity, cpu)?;
        let index = self.vacant_admission_slot(id)?;
        self.require_eligible(cpu)?;
        self.require_room(cpu)?;
        Ok(index)
    }

    /// Preflight the ordinary parent-first ready return and new child
    /// admission under the same exclusive owner. The active parent already
    /// reserves its own continuation. Charge only the new child to the
    /// requested queue, including when that queue also owns the parent.
    /// Both publications need a fresh stamp.
    #[cfg(any(not(feature = "vm-test"), test))]
    pub(crate) fn validate_child_after_return(
        &self,
        cpu: Cpu,
        run: &Run,
        child: ThreadId,
        affinity: u64,
        child_cpu: Cpu,
    ) -> Result<(), Error> {
        self.running_index(cpu, run)?;
        self.require_no_pending_child(run)?;
        self.registration_slot(child, affinity, child_cpu)?;
        self.require_stamps(2)
    }

    /// Reserve capacity before publishing a process identity. The child is
    /// neither queued nor runnable. Its two future stamps remain available
    /// until the exact parent-first publication or explicit cancellation.
    #[cfg(any(not(feature = "vm-test"), test))]
    pub(crate) fn reserve_child_after_return(
        &mut self,
        cpu: Cpu,
        run: &Run,
        child: ThreadId,
        affinity: u64,
        child_cpu: Cpu,
    ) -> Result<ChildGrant, Error> {
        self.validate_child_after_return(cpu, run, child, affinity, child_cpu)?;
        let index = self.registration_slot(child, affinity, child_cpu)?;
        self.entries[index] = Some(Thread {
            id: child,
            affinity,
            state: State::PendingChild {
                parent_cpu: cpu,
                child_cpu: u8::try_from(child_cpu).map_err(|_| Error::InvalidCpu)?,
                parent: run.id,
                parent_generation: run.generation,
            },
        });
        Ok(ChildGrant {
            child,
            parent: run.id,
            parent_cpu: cpu,
            child_cpu,
            parent_generation: run.generation,
        })
    }

    #[cfg(any(not(feature = "vm-test"), test))]
    fn child_grant_indices(
        &self,
        cpu: Cpu,
        run: &Run,
        grant: &ChildGrant,
    ) -> Result<(usize, usize), Error> {
        let parent_index = self.running_index(cpu, run)?;
        if grant.parent_cpu != cpu {
            return Err(Error::NotOwner);
        }
        if grant.parent != run.id || grant.parent_generation != run.generation {
            return Err(Error::StaleGrant);
        }
        let child_index = self.find(grant.child)?;
        if self.entry(child_index).state
            != (State::PendingChild {
                parent_cpu: cpu,
                child_cpu: u8::try_from(grant.child_cpu).map_err(|_| Error::StaleGrant)?,
                parent: run.id,
                parent_generation: run.generation,
            })
        {
            return Err(Error::StaleGrant);
        }
        Ok((parent_index, child_index))
    }

    /// Cancel the exact unpublished child without assigning either stamp or
    /// changing the active parent, so its ordinary failure return may proceed.
    #[cfg(any(not(feature = "vm-test"), test))]
    pub(crate) fn cancel_child(
        &mut self,
        cpu: Cpu,
        run: &Run,
        grant: ChildGrant,
    ) -> Result<(), Error> {
        let (_, child_index) = self.child_grant_indices(cpu, run, &grant)?;
        self.entries[child_index] = None;
        Ok(())
    }

    /// Consume the exact granted child and active parent after actual Live
    /// publication. Both already own queue capacity, and two stamps were
    /// reserved. A draining CPU can resolve its previously granted work.
    #[cfg(any(not(feature = "vm-test"), test))]
    pub(crate) fn commit_child_after_return(
        &mut self,
        cpu: Cpu,
        run: &Run,
        grant: ChildGrant,
    ) -> Result<(), Error> {
        let (parent_index, child_index) = self.child_grant_indices(cpu, run, &grant)?;
        self.require_stamps(0)?;
        let order = self
            .generation
            .checked_add(2)
            .ok_or(Error::GenerationExhausted)?;
        assert!(self.runnable_load(cpu) <= Q);
        assert!(self.runnable_load(grant.child_cpu) <= Q);
        self.generation = order;
        self.enqueue_ready(parent_index, cpu, order - 1);
        self.enqueue_ready(child_index, grant.child_cpu, order);
        Ok(())
    }

    /// Choose initial ready placement within a trusted, already eligible CPU
    /// mask. Charge ready work, the active Run and source rollback reservations.
    /// A blocked task retains its exact owner and does not contribute runnable
    /// load. Ties select the lowest logical CPU. Admission preserves the
    /// canonical register operation and never transfers an existing context.
    pub(crate) fn register_balanced(&mut self, id: ThreadId, affinity: u64) -> Result<Cpu, Error> {
        Self::require_affinity_mask(affinity)?;
        self.vacant_admission_slot(id)?;
        let cpu = self.least_loaded(affinity)?;
        self.register(id, affinity, cpu)?;
        Ok(cpu)
    }

    /// Caller supplies a validated affinity mask. This read-only choice is
    /// neither a grant nor a reservation. The minimum includes all committed
    /// capacity, so if it is full every admissible queue is full.
    fn least_loaded(&self, affinity: u64) -> Result<Cpu, Error> {
        let (load, cpu) = (0..C)
            .filter(|&cpu| {
                Self::require_affinity(affinity, cpu).is_ok() && self.require_eligible(cpu).is_ok()
            })
            .map(|cpu| (self.runnable_load(cpu), cpu))
            .min()
            .ok_or(Error::CpuUnavailable)?;
        (load < Q).then_some(cpu).ok_or(Error::QueueFull)
    }

    fn has_active(&self, cpu: Cpu) -> bool {
        self.entries
            .iter()
            .flatten()
            .any(|entry| match entry.state {
                State::Running { cpu: owner, .. } => owner == cpu,
                #[cfg(any(not(feature = "vm-test"), test))]
                State::Returning { cpu: owner, .. } => owner == cpu,
                _ => false,
            })
    }

    fn runnable_load(&self, cpu: Cpu) -> usize {
        let active = self.has_active(cpu);
        let pending = self
            .entries
            .iter()
            .flatten()
            .filter(|entry| match entry.state {
                #[cfg(any(not(feature = "vm-test"), test))]
                State::PendingChild { child_cpu, .. } => usize::from(child_cpu) == cpu,
                State::Waking { cpu: owner, .. } => owner == cpu,
                _ => false,
            })
            .count();
        self.ready[cpu].len + self.reservations[cpu] + usize::from(active) + pending
    }

    /// A CPU may hold only one current execution grant. Inspect the same
    /// authoritative entries used by finish/park before touching the FIFO
    /// or its sequence; no second context can become Running on that CPU.
    pub(crate) fn dispatch(&mut self, cpu: Cpu) -> Result<Option<Run>, Error> {
        self.require_cpu(cpu)?;
        #[cfg(any(not(feature = "vm-test"), test))]
        if self.admission[cpu] == Admission::ParkedKernel {
            return Err(Error::CpuUnavailable);
        }
        if self.has_active(cpu) {
            return Err(Error::ActiveGrant);
        }
        if self.ready[cpu].is_empty() {
            return Ok(None);
        }
        let generation = self.stamp()?;
        let id = self.ready[cpu].dequeue().expect("nonempty ready queue");
        let index = self
            .find(id)
            .expect("queued thread has an ownership record");
        assert!(
            matches!(self.entry(index).state, State::Ready { cpu: owner, order } if owner == cpu && order < generation)
        );
        self.set_state(index, State::Running { cpu, generation });
        Ok(Some(Run {
            id,
            cpu,
            generation,
        }))
    }

    /// The reducer has already verified the inactive root for this exact
    /// preempted or yielding Run. Move only its next ready publication:
    /// never transfer an executing grant or borrow a pending child's slot.
    /// The source still pays for the Run, so a gap of one would only swap
    /// the imbalance. A full or unavailable peer preserves the local FIFO.
    #[cfg(any(not(feature = "vm-test"), test))]
    pub(crate) fn requeue_after_slice(&mut self, cpu: Cpu, run: &Run) -> Result<Cpu, Error> {
        let index = self.running_index(cpu, run)?;
        self.require_no_pending_child(run)?;
        let peers = self.entry(index).affinity & !(1_u64 << cpu);
        let target = if peers != 0
            && let Ok(peer) = self.least_loaded(peers)
            && self.runnable_load(peer) + 1 < self.runnable_load(cpu)
        {
            peer
        } else {
            cpu
        };
        // One stamp replaces the exact Run under the same queue leaf.
        // A refused publication leaves the original grant fully charged.
        self.publish_ready(index, target)?;
        Ok(target)
    }

    pub(crate) fn finish(
        &mut self,
        cpu: Cpu,
        run: &Run,
        disposition: Disposition,
    ) -> Result<(), Error> {
        let index = self.running_index(cpu, run)?;
        #[cfg(any(not(feature = "vm-test"), test))]
        self.require_no_pending_child(run)?;
        match disposition {
            Disposition::Ready => self.publish_ready(index, cpu),
            Disposition::Retired => {
                self.entries[index] = None;
                Ok(())
            }
        }
    }

    /// Park the exact currently running grant, and return a typed wake for
    /// this block only. Re-dispatch always allocates a newer generation.
    pub(crate) fn park(&mut self, cpu: Cpu, run: &Run) -> Result<Wake, Error> {
        let index = self.running_index(cpu, run)?;
        #[cfg(any(not(feature = "vm-test"), test))]
        self.require_no_pending_child(run)?;
        self.set_state(
            index,
            State::Blocked {
                cpu,
                generation: run.generation,
            },
        );
        Ok(Wake {
            id: run.id,
            cpu,
            generation: run.generation,
        })
    }

    /// Validate an exact active continuation without consuming a queue stamp
    /// or publishing a disposition. Blocking and retirement are still legal
    /// when no further ready stamp is available.
    #[cfg(any(not(feature = "vm-test"), test))]
    pub(crate) fn verify_running(&self, cpu: Cpu, run: &Run) -> Result<(), Error> {
        self.running_index(cpu, run).map(|_| ())
    }

    fn running_index(&self, cpu: Cpu, run: &Run) -> Result<usize, Error> {
        self.require_cpu(cpu)?;
        if cpu != run.cpu {
            return Err(Error::NotOwner);
        }
        let index = self.find(run.id)?;
        if self.entry(index).state
            != (State::Running {
                cpu,
                generation: run.generation,
            })
        {
            return Err(Error::StaleGrant);
        }
        Ok(index)
    }

    #[cfg(any(not(feature = "vm-test"), test))]
    fn require_no_pending_child(&self, run: &Run) -> Result<(), Error> {
        if self.entries.iter().flatten().any(|entry| {
            matches!(
                entry.state,
                State::PendingChild { parent_cpu, parent, parent_generation, .. }
                    if parent_cpu == run.queue() && parent == run.id && parent_generation == run.generation
            )
        }) {
            return Err(Error::ActiveGrant);
        }
        Ok(())
    }

    /// Validate both halves under the same scheduler lock. The caller owns
    /// the sender. Only the exact suspended generation identifies the peer's
    /// destination. Its capacity cannot be borrowed from the sender's queue.
    #[cfg(any(not(feature = "vm-test"), test))]
    pub(crate) fn validate_return_with_wake(
        &self,
        cpu: Cpu,
        run: &Run,
        peer: Option<&Wake>,
    ) -> Result<(), Error> {
        self.running_index(cpu, run)?;
        self.require_no_pending_child(run)?;
        if let Some(grant) = peer {
            self.blocked_index(grant.cpu, grant)?;
            self.require_room(grant.cpu)?;
        }
        self.require_stamps(1 + u64::from(peer.is_some()))
    }

    /// Reserve the active return stamp and, if needed, the receiver's
    /// additional ready slot and stamp. No early FIFO order is assigned.
    #[cfg(any(not(feature = "vm-test"), test))]
    pub(crate) fn reserve_return_with_wake(
        &mut self,
        cpu: Cpu,
        run: &Run,
        peer: Option<&Wake>,
    ) -> Result<ReturnGrant, Error> {
        self.validate_return_with_wake(cpu, run, peer)?;
        let index = self.running_index(cpu, run)?;
        let peer = peer
            .map(|wake| self.reserve_wake(wake.cpu, wake))
            .transpose()?;
        self.set_state(
            index,
            State::Returning {
                cpu,
                generation: run.generation,
            },
        );
        Ok(ReturnGrant {
            sender: Run {
                id: run.id,
                cpu,
                generation: run.generation,
            },
            peer,
        })
    }

    /// Resolve both continuations in one transaction after installing results.
    /// A refused send leaves the peer on the same mailbox block generation.
    #[cfg(any(not(feature = "vm-test"), test))]
    pub(crate) fn commit_return(
        &mut self,
        cpu: Cpu,
        grant: ReturnGrant,
        peer_replied: bool,
    ) -> Result<(), Error> {
        self.require_cpu(cpu)?;
        if grant.sender.cpu != cpu {
            return Err(Error::NotOwner);
        }
        let sender = self.find(grant.sender.id)?;
        if self.entry(sender).state
            != (State::Returning {
                cpu,
                generation: grant.sender.generation,
            })
        {
            return Err(Error::StaleGrant);
        }
        if peer_replied && grant.peer.is_none() {
            return Err(Error::StaleGrant);
        }
        let receiver = grant
            .peer
            .as_ref()
            .map(|claim| self.waking_index(claim.wake.cpu, claim))
            .transpose()?;
        self.require_stamps(0)?;
        let last = self
            .generation
            .checked_add(1 + u64::from(peer_replied))
            .ok_or(Error::GenerationExhausted)?;
        assert!(self.runnable_load(cpu) <= Q);
        if let (Some(index), Some(claim)) = (receiver, grant.peer) {
            let destination = claim.wake.cpu;
            assert!(self.runnable_load(destination) <= Q);
            if peer_replied {
                self.enqueue_ready(index, destination, last - 1);
            } else {
                self.set_state(
                    index,
                    State::Blocked {
                        cpu: destination,
                        generation: claim.wake.generation,
                    },
                );
            }
        }
        self.generation = last;
        self.enqueue_ready(sender, cpu, last);
        Ok(())
    }

    /// Validate the exact pending block before the exclusive scheduler
    /// consumes input or changes a condition. Failure cannot mutate state.
    pub(crate) fn validate_wake(&self, cpu: Cpu, grant: &Wake) -> Result<(), Error> {
        self.blocked_index(cpu, grant)?;
        self.require_room(cpu)?;
        self.require_stamps(1)
    }

    #[cfg(any(feature = "vm-test", test))]
    pub(crate) fn wake(&mut self, cpu: Cpu, grant: &Wake) -> Result<(), Error> {
        let index = self.blocked_index(cpu, grant)?;
        self.publish_ready(index, cpu)
    }

    pub(crate) fn reserve_condition(&mut self, grant: &Wake) -> Result<WakeClaim, Error> {
        self.reserve_wake(grant.destination(), grant)
    }

    pub(crate) fn commit_condition(&mut self, claim: WakeClaim) -> Result<(), Error> {
        self.commit_wake(claim.destination(), claim)
    }

    /// Reserve a blocked task's exact ready slot and future stamp before a
    /// condition owner begins an operation that cannot hold the queue lock.
    pub(crate) fn reserve_wake(&mut self, cpu: Cpu, grant: &Wake) -> Result<WakeClaim, Error> {
        self.validate_wake(cpu, grant)?;
        let index = self.blocked_index(cpu, grant)?;
        self.set_state(
            index,
            State::Waking {
                cpu,
                generation: grant.generation,
            },
        );
        Ok(WakeClaim { wake: *grant })
    }

    fn waking_index(&self, cpu: Cpu, claim: &WakeClaim) -> Result<usize, Error> {
        self.require_cpu(cpu)?;
        if claim.wake.cpu != cpu {
            return Err(Error::NotOwner);
        }
        let index = self.find(claim.wake.id)?;
        let entry = self.entry(index);
        Self::require_affinity(entry.affinity, cpu)?;
        if entry.state
            != (State::Waking {
                cpu,
                generation: claim.wake.generation,
            })
        {
            return Err(Error::StaleGrant);
        }
        Ok(index)
    }

    /// Restore the original suspended generation if no condition result was
    /// produced. No stamp or ready position has been assigned yet.
    #[cfg(any(not(feature = "vm-test"), test))]
    pub(crate) fn cancel_wake(&mut self, cpu: Cpu, claim: WakeClaim) -> Result<(), Error> {
        let index = self.waking_index(cpu, &claim)?;
        self.set_state(
            index,
            State::Blocked {
                cpu,
                generation: claim.wake.generation,
            },
        );
        Ok(())
    }

    /// Publish the exact reserved continuation only after the condition owner
    /// has installed its result. Consume the capacity originally reserved.
    pub(crate) fn commit_wake(&mut self, cpu: Cpu, claim: WakeClaim) -> Result<(), Error> {
        let index = self.waking_index(cpu, &claim)?;
        self.require_stamps(0)?;
        let order = self
            .generation
            .checked_add(1)
            .ok_or(Error::GenerationExhausted)?;
        assert!(self.runnable_load(cpu) <= Q);
        self.generation = order;
        self.enqueue_ready(index, cpu, order);
        Ok(())
    }

    fn blocked_index(&self, cpu: Cpu, grant: &Wake) -> Result<usize, Error> {
        self.require_cpu(cpu)?;
        let index = self.find(grant.id)?;
        let thread = self.entry(index);
        Self::require_affinity(thread.affinity, cpu)?;
        if grant.cpu != cpu {
            return Err(Error::NotOwner);
        }
        if thread.state
            != (State::Blocked {
                cpu: grant.cpu,
                generation: grant.generation,
            })
        {
            return Err(Error::StaleGrant);
        }
        Ok(index)
    }

    #[cfg(not(feature = "vm-test"))]
    pub(crate) fn is_empty(&self, cpu: Cpu) -> Result<bool, Error> {
        self.require_cpu(cpu)?;
        Ok(self.ready[cpu].is_empty())
    }

    /// Check every queue without releasing any authority. Only local ready
    /// and blocked records can be revoked without a prior grant resolution.
    pub(crate) fn verify_inactive(&self, cpu: Cpu) -> Result<(), Error> {
        self.require_cpu(cpu)?;
        if self.reservations.iter().any(|count| *count != 0) {
            return Err(Error::ActiveGrant);
        }
        for entry in self.entries.iter().flatten() {
            match entry.state {
                State::Ready { cpu: owner, .. } | State::Blocked { cpu: owner, .. }
                    if owner == cpu => {}
                State::Ready { .. } | State::Blocked { .. } => return Err(Error::NotOwner),
                _ => return Err(Error::ActiveGrant),
            }
        }
        Ok(())
    }

    /// Withdraw the whole inactive owner before its process roots are
    /// released. A running or migrating grant, or a different CPU owner,
    /// prevents shutdown without changing any queue or token. The consumer
    /// must separately cancel all conditions and prevent further dispatch.
    /// The generation is retained so an old grant cannot revive on reuse.
    pub(crate) fn revoke_inactive(&mut self, cpu: Cpu) -> Result<(), Error> {
        self.verify_inactive(cpu)?;
        self.ready[cpu] = ReadyQueue::new();
        self.entries.fill(None);
        assert!(self.is_drained());
        Ok(())
    }

    pub(crate) fn is_drained(&self) -> bool {
        self.entries.iter().all(Option::is_none)
            && self.ready.iter().all(ReadyQueue::is_empty)
            && self.reservations.iter().all(|count| *count == 0)
    }

    /// Close new admission while existing exact owners can finish or transfer
    /// ready work away. Repeat requests are refused without changing state.
    /// This logical model does not stop or reconfigure hardware.
    #[cfg(test)]
    pub(crate) fn begin_drain(&mut self, cpu: Cpu) -> Result<(), Error> {
        self.require_cpu(cpu)?;
        self.require_eligible(cpu)?;
        self.admission[cpu] = Admission::Draining;
        Ok(())
    }

    /// Make a draining owner terminal only after every local record and
    /// related migration grant has resolved. A drained slot cannot reopen.
    #[cfg(test)]
    pub(crate) fn complete_drain(&mut self, cpu: Cpu) -> Result<(), Error> {
        self.require_cpu(cpu)?;
        if self.admission[cpu] != Admission::Draining {
            return Err(Error::WrongState);
        }
        if !self.ready[cpu].is_empty()
            || self.reservations[cpu] != 0
            || self
                .entries
                .iter()
                .flatten()
                .any(|entry| match entry.state {
                    State::Ready { cpu: owner, .. }
                    | State::Running { cpu: owner, .. }
                    | State::Blocked { cpu: owner, .. }
                    | State::Returning { cpu: owner, .. }
                    | State::Waking { cpu: owner, .. } => owner == cpu,
                    State::PendingChild {
                        parent_cpu,
                        child_cpu,
                        ..
                    } => parent_cpu == cpu || usize::from(child_cpu) == cpu,
                    State::Moving { from, to, .. } => from == cpu || to == cpu,
                })
        {
            return Err(Error::ActiveGrant);
        }
        self.admission[cpu] = Admission::Drained;
        Ok(())
    }

    #[cfg(any(feature = "vm-test", test))]
    pub(crate) fn begin_migration(
        &mut self,
        id: ThreadId,
        from: Cpu,
        to: Cpu,
    ) -> Result<Migration, Error> {
        self.require_cpu(from)?;
        self.require_cpu(to)?;
        if from == to {
            return Err(Error::WrongState);
        }
        let index = self.find(id)?;
        let thread = self.entry(index);
        Self::require_affinity(thread.affinity, to)?;
        let State::Ready { cpu, order } = thread.state else {
            return Err(Error::WrongState);
        };
        if cpu != from {
            return Err(Error::NotOwner);
        }
        self.require_eligible(to)?;
        let generation = self.stamp()?;
        assert!(self.ready[from].remove(id));
        self.reservations[from] += 1;
        self.set_state(
            index,
            State::Moving {
                from,
                to,
                order,
                generation,
            },
        );
        Ok(Migration {
            id,
            from,
            to,
            generation,
        })
    }

    #[cfg(any(feature = "vm-test", test))]
    pub(crate) fn accept(&mut self, cpu: Cpu, grant: &Migration) -> Result<(), Error> {
        self.require_cpu(cpu)?;
        if cpu != grant.to {
            return Err(Error::NotOwner);
        }
        let (index, order) = self.in_transit(grant)?;
        if let Err(error) = self
            .require_eligible(cpu)
            .and_then(|()| self.publish_ready(index, cpu))
        {
            self.rollback(index, grant.from, order);
            return Err(error);
        }
        self.reservations[grant.from] -= 1;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn cancel(&mut self, cpu: Cpu, grant: &Migration) -> Result<(), Error> {
        self.require_cpu(cpu)?;
        if cpu != grant.from {
            return Err(Error::NotOwner);
        }
        let (index, order) = self.in_transit(grant)?;
        self.rollback(index, cpu, order);
        Ok(())
    }

    #[cfg(any(feature = "vm-test", test))]
    fn rollback(&mut self, index: usize, cpu: Cpu, order: u64) {
        let id = self.entry(index).id;
        self.reservations[cpu] -= 1;
        let ready = &mut self.ready[cpu];
        assert!(ready.len < Q);
        let position = (0..ready.len)
            .find(|&offset| {
                let sibling = ready.slots[ready.index(offset)].expect("ready entry is occupied");
                self.entries.iter().flatten().any(|entry| {
                    entry.id == sibling
                        && matches!(entry.state, State::Ready { order: newer, .. } if newer > order)
                })
            })
            .unwrap_or(ready.len);
        for offset in (position..ready.len).rev() {
            ready.slots[ready.index(offset + 1)] = ready.slots[ready.index(offset)];
        }
        ready.slots[ready.index(position)] = Some(id);
        ready.len += 1;
        self.set_state(index, State::Ready { cpu, order });
        assert!(self.runnable_load(cpu) <= Q);
    }

    #[cfg(any(feature = "vm-test", test))]
    fn in_transit(&self, grant: &Migration) -> Result<(usize, u64), Error> {
        let index = self.find(grant.id)?;
        match self.entry(index).state {
            State::Moving {
                from,
                to,
                order,
                generation,
            } if (from, to, generation) == (grant.from, grant.to, grant.generation) => {
                Ok((index, order))
            }
            _ => Err(Error::StaleGrant),
        }
    }

    fn publish_ready(&mut self, index: usize, cpu: Cpu) -> Result<(), Error> {
        if matches!(self.entry(index).state, State::Running { cpu: owner, .. } if owner == cpu) {
            // An exact finish converts the active Run's reserved capacity.
            // No additional slot is needed, even when committed load is Q.
            assert!(self.runnable_load(cpu) <= Q);
        } else {
            self.require_room(cpu)?;
        }
        let order = self.stamp()?;
        self.enqueue_ready(index, cpu, order);
        Ok(())
    }

    fn enqueue_ready(&mut self, index: usize, cpu: Cpu, order: u64) {
        let id = self.entry(index).id;
        self.ready[cpu]
            .enqueue(id)
            .expect("ownership record reserves one ready position");
        self.set_state(index, State::Ready { cpu, order });
    }

    /// Reserve capacity, not actual order stamps, for pending publications.
    /// Other publishers can advance FIFO order only with unreserved capacity.
    fn require_stamps(&self, count: u64) -> Result<(), Error> {
        let reserved = self
            .entries
            .iter()
            .flatten()
            .try_fold(0u64, |total, entry| {
                let count = match entry.state {
                    #[cfg(any(not(feature = "vm-test"), test))]
                    State::PendingChild { .. } => 2,
                    #[cfg(any(not(feature = "vm-test"), test))]
                    State::Returning { .. } => 1,
                    State::Waking { .. } => 1,
                    _ => 0,
                };
                total.checked_add(count).ok_or(Error::GenerationExhausted)
            })?;
        self.generation
            .checked_add(reserved)
            .and_then(|available| available.checked_add(count))
            .ok_or(Error::GenerationExhausted)?;
        Ok(())
    }

    fn stamp(&mut self) -> Result<u64, Error> {
        self.require_stamps(1)?;
        self.generation += 1;
        Ok(self.generation)
    }

    fn require_cpu(&self, cpu: Cpu) -> Result<(), Error> {
        if cpu >= C {
            return Err(Error::InvalidCpu);
        }
        #[cfg(any(not(feature = "vm-test"), test))]
        if self.admission[cpu] == Admission::Absent {
            return Err(Error::InvalidCpu);
        }
        Ok(())
    }

    fn require_eligible(&self, cpu: Cpu) -> Result<(), Error> {
        if self.admission[cpu] == Admission::Eligible {
            Ok(())
        } else {
            Err(Error::CpuUnavailable)
        }
    }

    fn require_affinity_mask(affinity: u64) -> Result<(), Error> {
        let configured = u64::MAX >> (64 - C);
        if affinity == 0 || affinity & !configured != 0 {
            return Err(Error::InvalidAffinity);
        }
        Ok(())
    }

    fn vacant_admission_slot(&self, id: ThreadId) -> Result<usize, Error> {
        if self.find(id).is_ok() {
            return Err(Error::Duplicate);
        }
        self.entries
            .iter()
            .position(Option::is_none)
            .ok_or(Error::TableFull)
    }

    fn require_affinity(affinity: u64, cpu: Cpu) -> Result<(), Error> {
        if affinity & (1 << cpu) != 0 {
            Ok(())
        } else {
            Err(Error::ForbiddenCpu)
        }
    }

    fn require_room(&self, cpu: Cpu) -> Result<(), Error> {
        if self.runnable_load(cpu) < Q {
            Ok(())
        } else {
            Err(Error::QueueFull)
        }
    }

    fn find(&self, id: ThreadId) -> Result<usize, Error> {
        self.entries
            .iter()
            .position(|entry| entry.is_some_and(|thread| thread.id == id))
            .ok_or(Error::UnknownThread)
    }

    fn entry(&self, index: usize) -> Thread {
        self.entries[index].expect("live ownership entry")
    }

    fn set_state(&mut self, index: usize, state: State) {
        self.entries[index]
            .as_mut()
            .expect("live ownership entry")
            .state = state;
    }
}

#[cfg(test)]
mod tests;
