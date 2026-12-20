//! The VM owns one deferred native task until exact terminal retirement.

use core::{
    cell::UnsafeCell,
    sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering},
};

use super::{AddressSpace, FrameAllocator, Outcome, paging, user};
use crate::process::ap_native_scheduler::{self, DeferredSlice, DeferredWrite};
use bnix_lifecycle::Pid;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Job {
    generation: u64,
    pid: Pid,
    slot: usize,
    lapic: u32,
    kernel_root: u64,
    root: u64,
}

#[derive(Clone, Copy)]
pub(super) struct RequestToken {
    job: Job,
    epoch: u8,
}

impl RequestToken {
    pub(super) fn proves_reuse(self, newer: Self) -> bool {
        self.job.slot == newer.job.slot
            && self.job.lapic == newer.job.lapic
            && self.job.root == newer.job.root
            && self.job.kernel_root == newer.job.kernel_root
            && self.job.generation.checked_add(1) == Some(newer.job.generation)
            && self.job.pid != newer.job.pid
            && self.epoch == newer.epoch
    }

    pub(super) fn wrong_generation(self) -> Self {
        Self {
            job: Job {
                generation: self
                    .job
                    .generation
                    .checked_add(1)
                    .expect("test generation overflow"),
                ..self.job
            },
            ..self
        }
    }

    pub(super) fn foreign_root(self) -> Self {
        Self {
            job: Job {
                root: self.job.root ^ 4096,
                ..self.job
            },
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Terminal {
    Exited(u32),
    Cancelled,
}

#[repr(u8)]
#[derive(Clone, Copy)]
enum Phase {
    Vacant,
    Installing,
    ReadyFirst,
    RunningFirst,
    Parked,
    Servicing,
    ReadyResume,
    RunningResume,
    Cancelling,
    Cancelled,
    RetiringAp,
    Terminal,
    RetiringBsp,
}

const PHASE_BITS: u32 = 8;
const PHASE_MASK: u64 = (1 << PHASE_BITS) - 1;
const MAX_GENERATION: u64 = u64::MAX >> PHASE_BITS;
const REQUEST_EPOCH: u8 = 1;

fn stamp(generation: u64, phase: Phase) -> u64 {
    (generation << PHASE_BITS) | phase as u64
}

struct Task<'kernel> {
    space: AddressSpace<'kernel>,
    continuation: user::UserContinuation,
    pending: Option<DeferredWrite>,
    terminal: Option<Terminal>,
}

pub(super) struct Slot {
    state: AtomicU64,
    target: AtomicUsize,
    pid: AtomicU64,
    lapic: AtomicU32,
    kernel_root: AtomicU64,
    root: AtomicU64,
    task: UnsafeCell<Option<Task<'static>>>,
}

// SAFETY: state is the authoritative phase and checked nonwrapping job
// generation, in a single atomic. Only a successful exact claim creates an
// exclusive lease to touch task storage. The AP never destroys or changes
// mappings; BSP ownership is required for installation, service and retirement.
// Publication/release synchronizes all task access. No phase lease can be cloned.
unsafe impl Sync for Slot {}

struct Exclusive<'slot> {
    slot: &'slot Slot,
    generation: u64,
    phase: Phase,
    released: bool,
}

impl Exclusive<'_> {
    fn task(&mut self) -> &mut Option<Task<'static>> {
        // SAFETY: this lease alone owns the exact generation's exclusive phase.
        // No competing claim can succeed until release consumes the lease.
        unsafe { &mut *self.slot.task.get() }
    }

    fn release(mut self, next: Phase) {
        self.slot
            .state
            .compare_exchange(
                stamp(self.generation, self.phase),
                stamp(self.generation, next),
                Ordering::Release,
                Ordering::Relaxed,
            )
            .expect("deferred slot lost exclusive phase");
        self.released = true;
    }
}

impl Drop for Exclusive<'_> {
    fn drop(&mut self) {
        // Never silently release storage or resume on an incomplete operation.
        assert!(
            self.released,
            "deferred slot abandoned while exclusively owned"
        );
    }
}

impl Slot {
    pub(super) const fn new() -> Self {
        Self {
            state: AtomicU64::new(0),
            target: AtomicUsize::new(usize::MAX),
            pid: AtomicU64::new(0),
            lapic: AtomicU32::new(u32::MAX),
            kernel_root: AtomicU64::new(0),
            root: AtomicU64::new(0),
            task: UnsafeCell::new(None),
        }
    }

    fn identity_matches(&self, job: Job) -> bool {
        self.target.load(Ordering::Acquire) == job.slot
            && self.pid.load(Ordering::Acquire) == job.pid.get()
            && self.lapic.load(Ordering::Acquire) == job.lapic
            && self.kernel_root.load(Ordering::Acquire) == job.kernel_root
            && self.root.load(Ordering::Acquire) == job.root
    }

    fn claim(&self, job: Job, from: Phase, to: Phase) -> Option<Exclusive<'_>> {
        if !self.identity_matches(job) || job.generation == 0 || job.generation > MAX_GENERATION {
            return None;
        }
        self.state
            .compare_exchange(
                stamp(job.generation, from),
                stamp(job.generation, to),
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .ok()?;
        Some(Exclusive {
            slot: self,
            generation: job.generation,
            phase: to,
            released: false,
        })
    }

    fn bsp_owned(kernel_root: u64) -> bool {
        super::mp::native_bsp_slot().is_some()
            && paging::interrupts_disabled()
            && paging::root() == kernel_root
    }

    /// Own the task values in the static slot for this synchronous BSP scope.
    /// The closure must complete the hardware acknowledgements and call retire.
    pub(super) fn with_owned(
        &self,
        target: usize,
        lapic: u32,
        pid: Pid,
        space: AddressSpace<'_>,
        continuation: user::UserContinuation,
        run: impl FnOnce(Job),
    ) {
        let kernel_root = paging::root();
        assert!(Self::bsp_owned(kernel_root));
        let old = self.state.load(Ordering::Acquire);
        assert_eq!(old & PHASE_MASK, Phase::Vacant as u64);
        let generation = (old >> PHASE_BITS)
            .checked_add(1)
            .filter(|generation| *generation <= MAX_GENERATION)
            .expect("deferred generation exhausted");
        self.state
            .compare_exchange(
                old,
                stamp(generation, Phase::Installing),
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .expect("deferred slot installation raced");
        let mut exclusive = Exclusive {
            slot: self,
            generation,
            phase: Phase::Installing,
            released: false,
        };
        let root = space.root();
        assert_ne!(root, kernel_root);
        let task = exclusive.task();
        assert!(task.is_none());
        // SAFETY: AddressSpace contains a reference to the caller's kernel
        // Tables. This function keeps that borrow alive for the entire scoped
        // installation and synchronous hardware dispatch. The only way to
        // return is a matching Vacant stamp after taking/destroying the task;
        // all panic/error paths fail-stop the aborting kernel and retain it.
        // No erased reference is returned or stored elsewhere. The static
        // slot is inaccessible without its exact current generation/phase.
        let space =
            unsafe { core::mem::transmute::<AddressSpace<'_>, AddressSpace<'static>>(space) };
        *task = Some(Task {
            space,
            continuation,
            pending: None,
            terminal: None,
        });
        self.target.store(target, Ordering::Relaxed);
        self.pid.store(pid.get(), Ordering::Relaxed);
        self.lapic.store(lapic, Ordering::Relaxed);
        self.kernel_root.store(kernel_root, Ordering::Relaxed);
        self.root.store(root, Ordering::Relaxed);
        let job = Job {
            generation,
            pid,
            slot: target,
            lapic,
            kernel_root,
            root,
        };
        exclusive.release(Phase::ReadyFirst);
        run(job);
        assert_eq!(
            self.state.load(Ordering::Acquire),
            stamp(generation, Phase::Vacant)
        );
    }

    pub(super) fn current_job(&self, target: usize, lapic: u32, kernel_root: u64) -> Option<Job> {
        let observed = self.state.load(Ordering::Acquire);
        let job = Job {
            generation: observed >> PHASE_BITS,
            pid: Pid::new(self.pid.load(Ordering::Acquire))?,
            slot: target,
            lapic,
            kernel_root,
            root: self.root.load(Ordering::Acquire),
        };
        if self.identity_matches(job) && observed == stamp(job.generation, Phase::ReadyFirst) {
            Some(job)
        } else {
            None
        }
    }

    pub(super) fn run_ap(
        &self,
        job: Job,
        generation: u8,
        dispatch: impl FnOnce(
            &AddressSpace<'_>,
            &mut user::UserContinuation,
        ) -> Result<DeferredSlice, &'static str>,
    ) -> Result<(), &'static str> {
        if !super::mp::registered_ap(job.slot, job.lapic)
            || !paging::interrupts_disabled()
            || paging::root() != job.kernel_root
            || job.root == job.kernel_root
        {
            return Err("deferred AP kernel owner invalid");
        }
        // Cancelled work only performs a real AP control acknowledgement;
        // it never accesses the continuation or enters its user root again.
        if generation == 2
            && let Some(exclusive) = self.claim(job, Phase::Cancelled, Phase::RetiringAp)
        {
            exclusive.release(Phase::Terminal);
            return Ok(());
        }
        let (from, to) = match generation {
            1 => (Phase::ReadyFirst, Phase::RunningFirst),
            2 => (Phase::ReadyResume, Phase::RunningResume),
            _ => return Err("invalid deferred wake generation"),
        };
        let mut exclusive = self
            .claim(job, from, to)
            .ok_or("deferred AP generation/state mismatch")?;
        let task = exclusive
            .task()
            .as_mut()
            .expect("owned deferred task absent");
        let (ip, sp) = task.continuation.ip_sp();
        assert_eq!(task.space.root(), job.root);
        assert!(task.space.valid_return(ip, sp));
        assert!(task.pending.is_none() && task.terminal.is_none());
        let outcome =
            dispatch(&task.space, &mut task.continuation).expect("deferred AP dispatch failed");
        assert!(paging::interrupts_disabled() && paging::root() == job.kernel_root);
        let next = match (generation, outcome) {
            (1, DeferredSlice::Parked(request)) => {
                let (ip, sp) = task.continuation.ip_sp();
                assert!(task.space.valid_return(ip, sp));
                task.pending = Some(request);
                Phase::Parked
            }
            (2, DeferredSlice::Terminal(Outcome::Exited(status))) => {
                task.terminal = Some(Terminal::Exited(status));
                Phase::Terminal
            }
            _ => panic!("owned deferred task did not park then terminate"),
        };
        exclusive.release(next);
        Ok(())
    }

    /// The caller first observes the exact hardware wake acknowledgement.
    pub(super) fn parked_token(&self, job: Job) -> RequestToken {
        assert!(Self::bsp_owned(job.kernel_root) && self.identity_matches(job));
        assert_eq!(
            self.state.load(Ordering::Acquire),
            stamp(job.generation, Phase::Parked)
        );
        RequestToken {
            job,
            epoch: REQUEST_EPOCH,
        }
    }

    fn claim_request(&self, token: RequestToken, next: Phase) -> Option<Exclusive<'_>> {
        if !Self::bsp_owned(token.job.kernel_root) || token.epoch != REQUEST_EPOCH {
            return None;
        }
        self.claim(token.job, Phase::Parked, next)
    }

    pub(super) fn service(
        &self,
        token: RequestToken,
        expected_handle: u64,
        expected_null: bool,
        expected_count: u64,
    ) -> Option<i64> {
        let mut exclusive = self.claim_request(token, Phase::Servicing)?;
        let task = exclusive.task().as_mut().expect("parked task absent");
        assert_eq!(task.space.root(), token.job.root);
        let (ip, sp) = task.continuation.ip_sp();
        assert!(task.space.valid_return(ip, sp));
        let request = task.pending.take().expect("parked WRITE absent");
        assert_eq!(request.handle, expected_handle);
        assert_eq!(request.address == 0, expected_null);
        assert_eq!(request.count, expected_count);
        let result = ap_native_scheduler::execute_deferred_write(
            &task.space,
            token.job.kernel_root,
            request,
        )
        .expect("BSP deferred service failed");
        task.continuation.set_syscall_result(result);
        exclusive.release(Phase::ReadyResume);
        Some(result)
    }

    pub(super) fn cancel(&self, token: RequestToken, expected_count: u64) -> bool {
        let Some(mut exclusive) = self.claim_request(token, Phase::Cancelling) else {
            return false;
        };
        let task = exclusive.task().as_mut().expect("cancelled task absent");
        assert_eq!(task.space.root(), token.job.root);
        let request = task.pending.take().expect("cancelled WRITE absent");
        assert_eq!(request.handle, 1);
        assert_ne!(request.address, 0);
        assert_eq!(request.count, expected_count);
        task.terminal = Some(Terminal::Cancelled);
        exclusive.release(Phase::Cancelled);
        true
    }

    /// The caller has observed the terminal hardware acknowledgement. Only the
    /// BSP owns the allocator. Retire takes the whole task, then frees its root.
    pub(super) fn retire(&self, job: Job, frames: &mut FrameAllocator<'_>) -> Terminal {
        assert!(Self::bsp_owned(job.kernel_root));
        let mut exclusive = self
            .claim(job, Phase::Terminal, Phase::RetiringBsp)
            .expect("retirement before terminal acknowledgement");
        let task = exclusive.task().take().expect("retiring task absent");
        assert_eq!(task.space.root(), job.root);
        assert!(task.pending.is_none());
        let terminal = task.terminal.expect("terminal state absent");
        task.space.destroy(frames);
        exclusive.release(Phase::Vacant);
        terminal
    }
}
