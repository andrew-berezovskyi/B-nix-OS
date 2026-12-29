//! BSP-only capability for the supervised interactive shell's COM1 receive path.

use super::{Error, Pid, Processes, Wake};
use crate::{
    arch::serial,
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
}

impl<const N: usize> Processes<'_, N> {
    pub(super) fn poll_console(&mut self) {
        if !self.console.waiting() || !serial::input_ready() {
            return;
        }
        let (grant, read) = self.console.pending.as_ref().unwrap();
        let grant = *grant;
        let pid = grant.thread();
        assert!(self.console.may_read(pid));
        // Validate the original destination lifetime before reserving the
        // exact wake. The BSP scheduler still owns the live task and condition.
        let index = self
            .index(pid)
            .expect("blocked console reader owns a live process");
        self.verify_live_root(index);
        self.live[index]
            .as_ref()
            .unwrap()
            .task
            .verify_deferred_root(read.root)
            .expect("exact pending console destination root lifetime");
        // Reserve runnable capacity before consuming UART data, then release
        // the owner lock while validating/copying the actual destination.
        let claim = self
            .owners
            .reserve_wake(super::BSP_QUEUE, &grant)
            .expect("exact pending console wake reservation");
        let (grant, read) = self.console.pending.take().unwrap();
        let space = &mut self.live[index].as_mut().unwrap().task.space;
        let result = match space.validate_user_write(read.address, read.len) {
            Ok(()) => {
                let mut bytes = [0; READ_LIMIT];
                let count = serial::read_available(&mut bytes[..read.len]);
                if count == 0 {
                    self.console.pending = Some((grant, read));
                    self.owners
                        .cancel_wake(super::BSP_QUEUE, claim)
                        .expect("restore exact blocked console reader");
                    return;
                }
                // The suspended root cannot change between this owner-only
                // full-range validation, the UART read, and the checked copy.
                space
                    .copy_to_user(read.address, &bytes[..count])
                    .expect("validated console destination");
                self.console.reads += 1;
                self.console.bytes += count as u64;
                count as i64
            }
            Err(Error::InvalidAddress | Error::NotMapped | Error::AccessDenied) => BAD_ADDRESS,
            Err(error) => panic!("console receive destination: {error:?}"),
        };
        self.set_parked_result(pid, result);
        self.owners
            .commit_wake(super::BSP_QUEUE, claim)
            .expect("publish exact reserved console wake");
    }
}
