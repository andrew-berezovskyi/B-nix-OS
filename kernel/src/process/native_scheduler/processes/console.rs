//! BSP-only capability for the supervised interactive shell's COM1 receive path.

use super::{
    Error, Live, OWNER_QUEUES, Pid, Processes, RootIdentity, RootRegistry, RunnableOwner, Wake,
};
use crate::{
    arch::{mp::NativeCpuSlot, serial},
    process::{BAD_ADDRESS, ConsoleRead, READ_LIMIT},
};

#[derive(Default)]
pub(super) struct Console {
    owner: Option<Pid>,
    pending: Option<(Wake, ConsoleRead)>,
    ready_reported: bool,
    ipc_delivered: bool,
    reads: u64,
    bytes: u64,
    idle_ticks: u64,
}

impl Console {
    pub(super) fn owned_by(&self, pid: Pid) -> bool {
        self.owner == Some(pid)
    }

    pub(super) fn may_read(&self, pid: Pid) -> bool {
        self.owned_by(pid) && self.ipc_delivered
    }

    pub(super) fn enable_after_ipc(&mut self, receiver: Pid) -> bool {
        assert!(self.owned_by(receiver));
        !core::mem::replace(&mut self.ipc_delivered, true)
    }

    pub(super) fn has_owner(&self) -> bool {
        self.owner.is_some()
    }

    pub(super) fn grant(&mut self, pid: Pid) {
        assert!(self.owner.replace(pid).is_none());
        self.ready_reported = false;
    }

    pub(super) fn park(&mut self, grant: Wake, read: ConsoleRead) {
        assert!(self.may_read(grant.thread()));
        assert!(self.pending.replace((grant, read)).is_none());
        if !self.ready_reported {
            self.ready_reported = true;
            serial::line(format_args!("\nBNIX_BOOT_SESSION_READY console=blocked"));
        }
    }

    pub(super) fn waiting(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn retire(&mut self, pid: Pid) {
        if self.owned_by(pid) {
            self.revoke();
        }
    }

    pub(super) fn revoke(&mut self) {
        self.owner = None;
        self.ipc_delivered = false;
        self.pending = None;
    }

    pub(super) fn record_idle(&mut self, ticks: u64) {
        self.idle_ticks += ticks;
    }

    pub(super) fn totals(&self) -> (u64, u64, u64) {
        (self.reads, self.bytes, self.idle_ticks)
    }

    pub(super) fn ready_reader(&self) -> Option<Pid> {
        let (grant, _) = self.pending.as_ref()?;
        serial::input_ready().then_some(grant.thread())
    }

    /// The BSP supplies only the blocked reader. No descriptor table,
    /// ready peer or unrelated address space is needed to deliver input.
    pub(super) fn deliver<const N: usize>(
        &mut self,
        index: usize,
        entry: &mut Live<'_>,
        roots: &RootRegistry<RootIdentity, NativeCpuSlot, N>,
        owners: &RunnableOwner<N, OWNER_QUEUES, N>,
    ) {
        let (grant, read) = self.pending.as_ref().expect("pending console reader");
        let grant = *grant;
        let pid = grant.thread();
        assert!(self.may_read(pid));
        assert_eq!(entry.id, pid);
        // Validate the original destination lifetime before reserving the
        // exact wake. The BSP scheduler still owns the live task and condition.
        let task = &mut entry.task;
        roots
            .verify(index, Processes::<N>::root_reservation(task))
            .expect("registered native root lifetime");
        task.verify_deferred_root(read.root)
            .expect("exact pending console destination root lifetime");
        // Reserve runnable capacity before consuming UART data, then release
        // the owner lock while validating/copying the actual destination.
        let claim = owners
            .reserve_condition(&grant)
            .expect("exact pending console wake reservation");
        let (grant, read) = self.pending.take().unwrap();
        let space = &mut task.space;
        let result = match space.validate_user_write(read.address, read.len) {
            Ok(()) => {
                let mut bytes = [0; READ_LIMIT];
                let count = serial::read_available(&mut bytes[..read.len]);
                if count == 0 {
                    self.pending = Some((grant, read));
                    owners
                        .cancel_wake(claim)
                        .expect("restore exact blocked console reader");
                    return;
                }
                // The suspended root cannot change between this owner-only
                // full-range validation, the UART read, and the checked copy.
                space
                    .copy_to_user(read.address, &bytes[..count])
                    .expect("validated console destination");
                self.reads += 1;
                self.bytes += count as u64;
                count as i64
            }
            Err(Error::InvalidAddress | Error::NotMapped | Error::AccessDenied) => BAD_ADDRESS,
            Err(error) => panic!("console receive destination: {error:?}"),
        };
        roots
            .verify(index, Processes::<N>::root_reservation(task))
            .expect("registered native root lifetime");
        task.set_syscall_result(result);
        owners
            .commit_condition(claim)
            .expect("publish exact reserved console wake");
    }
}
