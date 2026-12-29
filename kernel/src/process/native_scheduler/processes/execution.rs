//! Ordinary native dispatch has a short preparation phase, one exclusive
//! task execution, then scheduler-owned event handling. The execution phase
//! has no access to the queue, other tasks, conditions, frame owner or files.

use super::{
    Completion, Live, Processes, RootIdentity, RootRegistry, Run, Task, root_ledger::ExecutionPin,
};
use crate::arch::{
    mp::{NativeCpuSlot, native_bsp_slot},
    paging,
};

/// A private, consuming lease tied to the original verified BSP. No lock
/// guard spans execution. Dropping a lease cannot release an unverified pin.
#[must_use]
pub(super) struct ExecutionLease<'scope, 'kernel, const N: usize> {
    task: &'scope mut Task<'kernel>,
    registry: &'scope RootRegistry<RootIdentity, NativeCpuSlot, N>,
    pin: ExecutionPin<RootIdentity, NativeCpuSlot>,
    run: Run,
    index: usize,
    cpu: NativeCpuSlot,
    kernel_root: u64,
    can_read: bool,
    external_files: bool,
    _local: core::marker::PhantomData<*const ()>,
}

impl<'scope, 'kernel, const N: usize> ExecutionLease<'scope, 'kernel, N> {
    /// Verify the exact slot before pinning. Only its task, rather than any
    /// file or process table authority, may be borrowed during execution.
    pub(super) fn enter(
        run: Run,
        index: usize,
        live: &'scope mut [Option<Live<'kernel>>; N],
        registry: &'scope RootRegistry<RootIdentity, NativeCpuSlot, N>,
        cpu: NativeCpuSlot,
        can_read: bool,
        external_files: bool,
    ) -> Completion {
        let assigned = registry
            .assign(live, index, cpu, run.generation(), |entry| {
                assert_eq!(run.thread(), entry.id);
                entry
                    .task
                    .space
                    .require_inactive()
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
            cpu,
            kernel_root: paging::root(),
            can_read,
            external_files,
            _local: core::marker::PhantomData,
        }
        .execute()
    }

    fn execute(self) -> Completion {
        // Even a failed native entry must restore the kernel context before
        // the scheduler can withdraw the pin and retire the active grant.
        let result = self
            .task
            .run_with_console(self.can_read, self.external_files);
        assert_eq!(paging::root(), self.kernel_root);
        assert!(paging::interrupts_disabled());
        let current_cpu = native_bsp_slot().expect("dispatch returned to verified BSP");
        assert_eq!(current_cpu, self.cpu);
        self.task
            .space
            .require_inactive()
            .expect("dispatch returned to the inactive root");
        self.registry
            .unpin(self.pin, current_cpu)
            .expect("exact native root execution withdrawal");
        Completion {
            run: self.run,
            index: self.index,
            result,
        }
    }
}
