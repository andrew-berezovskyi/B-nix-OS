//! Ordinary native dispatch has a short preparation phase, one exclusive
//! task execution, then scheduler-owned event handling. The execution phase
//! has no access to the queue, other tasks, conditions, frame owner or files.

use super::{
    Completion, Error, FrameAccess, Live, MappingLoan, Pid, Processes, ReturnedSlice, RootIdentity,
    RootRegistry, Slice,
    completion_inbox::{BoundReceiver, Inbox, Ticket},
    direct_map::{ActiveSlice, SlicePermit},
    native_files,
    root_ledger::ExecutionPin,
    runnable_owner::{BoundRun, RunnableOwner},
    service_slots::{SelectedOwner, ServiceSlots},
};
use crate::arch::{mp::NativeCpuSlot, paging};
use crate::memory::paging::space::AddressSpace;
use crate::process::idle_native_owner;

/// The caller supplies exactly one canonical slot. Keep its root charged
/// until the archive row is closed and teardown leaves only the root frame.
pub(super) fn retire_task<'kernel, const N: usize>(
    live: &mut Option<Live<'kernel>>,
    index: usize,
    id: Pid,
    registry: &RootRegistry<RootIdentity, NativeCpuSlot, N>,
    archive_files: &mut ServiceSlots<Pid, native_files::Files<'kernel>, N>,
    frames: &mut impl FrameAccess,
) {
    assert!(archive_files.owns(index, id));
    let detached = registry
        .detach(live, index, |entry| {
            assert_eq!(entry.id, id);
            Processes::<N>::root_reservation(&entry.task)
        })
        .expect("native root retirement accounting");
    assert!(archive_files.retire(index, id));
    let retained = detached.record.task.retire_retaining_root(frames);
    assert_eq!(retained.accounted_frames(), detached.reservation.frames);
    registry
        .commit_retirement(detached.retirement)
        .expect("withdraw exact closed reservation before root release");
    assert_eq!(retained.release(frames), detached.reservation.frames);
}

/// One canonical selection, consumed before guest entry.
pub(super) struct DispatchSlot<'scope, 'kernel, const N: usize> {
    pub(super) record: &'scope mut Option<Live<'kernel>>,
    pub(super) row: SelectedOwner<'scope, Pid>,
    pub(super) registry: &'scope RootRegistry<RootIdentity, NativeCpuSlot, N>,
    pub(super) permit: SlicePermit<'scope>,
    pub(super) inbox: &'scope Inbox<Completion, { super::OWNER_QUEUES }>,
}

/// The BSP retains only immutable evidence from the same slot. The executor
/// alone borrows the saved registers; neither half borrows a peer or a table.
#[must_use]
pub(super) struct PendingReturn<'scope, 'kernel, const N: usize> {
    receiver: BoundReceiver<'scope, Completion, { super::OWNER_QUEUES }>,
    space: &'scope AddressSpace<'kernel>,
    binding: &'scope super::super::MappingBinding,
    registry: &'scope RootRegistry<RootIdentity, NativeCpuSlot, N>,
}

// This local record is reducer bookkeeping, not an executor payload.
// A future change to Live or to a row key must not turn it into one.
const _: fn() = || {
    trait Local<Marker> {
        fn check() {}
    }
    struct Transfer;
    struct Share;
    impl<T> Local<()> for T {}
    impl<T: Send> Local<Transfer> for T {}
    impl<T: Sync> Local<Share> for T {}
    let _ = <PendingReturn<'static, 'static, 8> as Local<_>>::check;
};

/// Only the masked BSP may turn a published return into scheduler work.
/// Verify the queue grant before reading the selected record. Even a failed
/// slice must consume its exact inactive root receipt before error handling.
impl<'scope, 'kernel, const N: usize> PendingReturn<'scope, 'kernel, N> {
    pub(super) fn try_reduce(
        self,
        owners: &RunnableOwner<N, { super::OWNER_QUEUES }, N>,
    ) -> Result<ReturnedSlice, Self> {
        let reducer = Processes::<N>::dispatch_cpu().expect("masked completion reducer");
        let bsp = crate::arch::mp::native_bsp_slot();
        assert_eq!(Some(reducer), bsp);
        let (completion, witness) = match self.receiver.try_receive() {
            Ok(ready) => ready,
            Err(receiver) => return Err(Self { receiver, ..self }),
        };
        let Completion {
            accepted,
            receipt,
            result,
        } = completion;
        let (run, origin) = owners
            .accept_reduction(accepted.queue(), reducer, bsp, accepted)
            .expect("verified bootstrap reducer and exact returning generation");
        assert!(witness.confirms(origin.index(), &run, receipt.slot()));
        let current = Processes::<N>::mapping_reservation(self.space, self.binding);
        let index = self
            .registry
            .consume_return(receipt, origin, run.generation(), current)
            .expect("exact inactive continuation handoff");
        Ok(ReturnedSlice { run, index, result })
    }
}

/// A private, consuming lease tied to the original verified BSP. No lock
/// guard spans execution. Dropping a lease cannot release an unverified pin.
#[must_use]
pub(super) struct ExecutionLease<'scope, 'kernel, const N: usize> {
    active: ActiveSlice<'scope>,
    ticket: Ticket<'scope, Completion, { super::OWNER_QUEUES }>,
    loan: MappingLoan<'scope, 'kernel>,
    registry: &'scope RootRegistry<RootIdentity, NativeCpuSlot, N>,
    pin: ExecutionPin<RootIdentity, NativeCpuSlot>,
    run: BoundRun<NativeCpuSlot>,
    index: usize,
    kernel_root: u64,
    can_read: bool,
    external_files: bool,
    _local: core::marker::PhantomData<*const ()>,
}

impl<'scope, 'kernel, const N: usize> ExecutionLease<'scope, 'kernel, N> {
    /// Verify the exact slot before pinning. Only its task, rather than any
    /// file or process table authority, may be borrowed during execution.
    pub(super) fn prepare(
        run: BoundRun<NativeCpuSlot>,
        selected: DispatchSlot<'scope, 'kernel, N>,
        can_read: bool,
        external_files: bool,
    ) -> (Self, PendingReturn<'scope, 'kernel, N>) {
        let cpu = idle_native_owner().expect("entry requires its verified idle owner");
        assert_eq!(cpu, run.slot());
        assert!(paging::interrupts_disabled());
        // Bind the pre-dequeue loan to the independently observed physical
        // owner before the first guest resource can be exposed.
        let active = selected
            .permit
            .bind(cpu.index())
            .expect("exact physical direct map grant");
        let index = selected.row.index();
        assert!(selected.row.confirms(index, run.thread()));
        let (ticket, receiver) = selected
            .inbox
            .reserve_pair(cpu.index(), run.queue(), run.generation())
            .expect("unique completion capacity for active dispatch");
        let registry = selected.registry;
        let assigned = registry
            .assign(selected.record, index, cpu, run.generation(), |entry| {
                assert_eq!(run.thread(), entry.id);
                entry
                    .task
                    .space
                    .require_dispatch_idle(cpu)
                    .expect("dispatch starts from the inactive root");
                Processes::<N>::root_reservation(&entry.task)
            })
            .expect("exact native root execution pin");
        let loan = assigned.record.task.loan_mappings();
        let pending = PendingReturn {
            receiver: receiver.bind(selected.row, &assigned.record.id),
            space: loan.space,
            binding: loan.binding,
            registry,
        };
        (
            ExecutionLease {
                active,
                ticket,
                loan,
                registry,
                pin: assigned.pin,
                run,
                index,
                kernel_root: paging::root(),
                can_read,
                external_files,
                _local: core::marker::PhantomData,
            },
            pending,
        )
    }

    /// The local continuation has no scheduler queue handle. A returned
    /// value here is still pinned and cannot be sent to the scheduler.
    fn run_local(&mut self) -> Result<Slice, Error> {
        // Even a failed native entry must restore the kernel context before
        // the scheduler can withdraw the pin and retire the active grant.
        assert_eq!(idle_native_owner(), Some(self.run.slot()));
        self.loan
            .space
            .reserve_dispatch(self.run.slot(), self.run.generation())
            .expect("assigned slice reserves the exact local activation");
        let result =
            self.loan
                .run_with_console(self.run.slot(), self.can_read, self.external_files);
        assert_eq!(idle_native_owner(), Some(self.run.slot()));
        assert_eq!(paging::root(), self.kernel_root);
        assert!(paging::interrupts_disabled());
        self.loan
            .space
            .verify_dispatch_return(self.run.slot(), self.run.generation(), result.is_err())
            .expect("dispatch returned with its exact local root receipt");
        result
    }

    /// Consume all local task access on the executor. The first queue access
    /// occurs after the continuation has returned; no grant guard spans entry.
    /// Success and failure both produce only an owned, inactive-root result.
    pub(super) fn execute(mut self, owners: &RunnableOwner<N, { super::OWNER_QUEUES }, N>) {
        let result = self.run_local();
        assert!(paging::interrupts_disabled());
        // Keep the task, local owner and pin here. The reducer cannot finish
        // a withdrawal using its own later hardware observation.
        let current_cpu = idle_native_owner().expect("return requires its verified idle owner");
        // Use the queue that issued this generation. The independently
        // observed hardware slot must still match its registered route.
        let generation = self.run.generation();
        let queue = self.run.queue();
        let accepted = owners
            .accept_return(self.run.queue(), current_cpu, self.run)
            .expect("exact running generation and physical owner on return");
        // Only the value grant escaped the queue leaf. A mismatch above
        // must leave the execution pin charged, even on a failed slice.
        assert_eq!(accepted.generation(), generation);
        assert_eq!(accepted.queue(), queue);
        let receipt = self
            .active
            .withdraw(current_cpu.index(), || {
                let failed = result.is_err();
                let receipt = self.registry.withdraw(
                    self.pin,
                    current_cpu,
                    self.index,
                    accepted.generation(),
                    || {
                        if idle_native_owner() != Some(current_cpu) {
                            return None;
                        }
                        self.loan
                            .space
                            .verify_dispatch_return(current_cpu, accepted.generation(), failed)
                            .ok()?;
                        Some(Processes::<N>::mapping_reservation(
                            self.loan.space,
                            self.loan.binding,
                        ))
                    },
                )?;
                // A rejected transaction must not consume the local receipt.
                // The ledger now blocks pin and retirement until reduction.
                // A lost local scope leaves that charge and the map bit live.
                assert!(self.loan.space.withdraw_dispatch(
                    current_cpu,
                    accepted.generation(),
                    failed,
                ));
                Ok::<_, super::root_ledger::Error>(receipt)
            })
            .expect("exact native root execution withdrawal");
        // The kernel root, CPU and interrupt state were restored and
        // verified before withdrawal. No guest loan survives publication.
        if let Err(_retained) = self.ticket.publish(Completion {
            accepted,
            receipt,
            result,
        }) {
            panic!("native completion lost its exclusive reservation");
        }
    }
}
