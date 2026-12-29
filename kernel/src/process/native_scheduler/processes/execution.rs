//! Ordinary native dispatch has a short preparation phase, one exclusive
//! task execution, then scheduler-owned event handling. The execution phase
//! has no access to the queue, other tasks, conditions, frame owner or files.

use super::{
    BSP_QUEUE, Completion, Error, Live, Processes, RootIdentity, RootRegistry, Slice, Task,
    root_ledger::ExecutionPin,
    runnable_owner::{BoundRun, RunnableOwner},
};
use crate::arch::{mp::NativeCpuSlot, paging};
use crate::process::idle_native_owner;

/// A private, consuming lease tied to the original verified BSP. No lock
/// guard spans execution. Dropping a lease cannot release an unverified pin.
#[must_use]
pub(super) struct ExecutionLease<'scope, 'kernel, const N: usize> {
    task: &'scope mut Task<'kernel>,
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
        index: usize,
        live: &'scope mut Option<Live<'kernel>>,
        registry: &'scope RootRegistry<RootIdentity, NativeCpuSlot, N>,
        can_read: bool,
        external_files: bool,
    ) -> Self {
        let cpu = idle_native_owner().expect("entry requires its verified idle owner");
        assert_eq!(cpu, run.slot());
        assert!(paging::interrupts_disabled());
        let assigned = registry
            .assign(live, index, cpu, run.generation(), |entry| {
                assert_eq!(run.thread(), entry.id);
                entry
                    .task
                    .space
                    .require_dispatch_idle(cpu)
                    .expect("dispatch starts from the inactive root");
                Processes::<N>::root_reservation(&entry.task)
            })
            .expect("exact native root execution pin");
        ExecutionLease {
            task: &mut assigned.record.task,
            registry,
            pin: assigned.pin,
            run,
            index,
            kernel_root: paging::root(),
            can_read,
            external_files,
            _local: core::marker::PhantomData,
        }
    }

    pub(super) fn execute(self) -> PendingCompletion<'scope, 'kernel, N> {
        // Even a failed native entry must restore the kernel context before
        // the scheduler can withdraw the pin and retire the active grant.
        assert_eq!(idle_native_owner(), Some(self.run.slot()));
        let result =
            self.task
                .run_with_console(self.run.slot(), self.can_read, self.external_files);
        assert_eq!(idle_native_owner(), Some(self.run.slot()));
        assert_eq!(paging::root(), self.kernel_root);
        assert!(paging::interrupts_disabled());
        self.task
            .space
            .require_dispatch_idle(self.run.slot())
            .expect("dispatch returned to the inactive root");
        PendingCompletion {
            restored: self.task,
            registry: self.registry,
            pin: self.pin,
            bound: self.run,
            index: self.index,
            result,
            _local: core::marker::PhantomData,
        }
    }
}

/// A restored slice still owns its pin. Execution cannot acknowledge its own
/// queue state. The scheduler consumes this value before handling any result.
#[must_use]
pub(super) struct PendingCompletion<'scope, 'kernel, const N: usize> {
    restored: &'scope Task<'kernel>,
    registry: &'scope RootRegistry<RootIdentity, NativeCpuSlot, N>,
    pin: ExecutionPin<RootIdentity, NativeCpuSlot>,
    bound: BoundRun<NativeCpuSlot>,
    index: usize,
    result: Result<Slice, Error>,
    _local: core::marker::PhantomData<*const ()>,
}

impl<const N: usize> PendingCompletion<'_, '_, N> {
    pub(super) fn complete(
        self,
        owners: &RunnableOwner<N, { super::OWNER_QUEUES }, N>,
    ) -> Completion {
        assert!(paging::interrupts_disabled());
        let current_cpu = idle_native_owner().expect("return requires its verified idle owner");
        let accepted = owners
            .accept_return(BSP_QUEUE, current_cpu, self.bound)
            .expect("exact running generation and physical owner on return");
        // Only the value grant escaped the queue leaf. A mismatch above
        // must leave the execution pin charged, even on a failed slice.
        let receipt = self
            .registry
            .withdraw(
                self.pin,
                current_cpu,
                self.index,
                accepted.generation(),
                || {
                    if idle_native_owner() != Some(current_cpu) {
                        return None;
                    }
                    self.restored
                        .space
                        .require_dispatch_idle(current_cpu)
                        .ok()?;
                    Some(Processes::<N>::root_reservation(self.restored))
                },
            )
            .expect("exact native root execution withdrawal");
        Completion {
            accepted,
            receipt,
            result: self.result,
        }
    }
}
