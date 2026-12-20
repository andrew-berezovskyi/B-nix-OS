//! One bounded sender-to-receiver mailbox, owned by the masked BSP scheduler.

use super::{Disposition, Event, Pid, Processes, Run, Wake};
#[cfg(not(feature = "vm-test"))]
use crate::memory::paging::space::RootIdentity;
use crate::{
    memory::paging::Error,
    process::{
        BAD_ADDRESS, IpcMessage, IpcReceive,
        ipc_slot::{IPC_ACCESS, IPC_BROKEN, IPC_SHORT, IpcSlot},
    },
};

pub(super) struct Mailbox {
    slot: IpcSlot,
    waiting: Option<(Wake, IpcReceive)>,
}

impl<const N: usize> Processes<'_, N> {
    pub(in crate::process) fn authorize_ipc(&mut self, sender: Pid, receiver: Pid) {
        assert!(self.mailbox.is_none());
        assert_ne!(sender, receiver);
        assert!(self.index(sender).is_some() && self.index(receiver).is_some());
        self.mailbox = Some(Mailbox {
            slot: IpcSlot::new(sender, receiver),
            waiting: None,
        });
    }

    pub(super) fn send_ipc(&mut self, run: &Run, peer: u64, message: IpcMessage) -> Event {
        let sender = run.thread();
        let Some(mailbox) = self.mailbox.as_mut() else {
            return self.reply_running(run, IPC_ACCESS);
        };
        let waiting = mailbox.waiting.as_ref().map(|(grant, _)| *grant);
        if let Some(grant) = waiting
            && mailbox.slot.sender == sender
            && mailbox.slot.receiver.get() == peer
        {
            assert_eq!(grant.thread(), mailbox.slot.receiver);
            // Preflight the exact blocked generation before publishing even
            // the mailbox payload. On rejection the condition and all data
            // remain untouched; an unauthorized sender still gets IPC_ACCESS.
            #[cfg(not(feature = "vm-test"))]
            let root = mailbox.waiting.as_ref().unwrap().1.root;
            self.validate_wake(&grant);
            #[cfg(not(feature = "vm-test"))]
            self.verify_ipc_destination(grant.thread(), root);
        }
        let len = match self
            .mailbox
            .as_mut()
            .unwrap()
            .slot
            .send(sender, peer, message)
        {
            Ok(len) => len as i64,
            Err(error) => return self.reply_running(run, error),
        };
        if waiting.is_some() {
            let (grant, target) = self.mailbox.as_mut().unwrap().waiting.take().unwrap();
            let result = self.deliver_ipc(grant.thread(), target);
            self.reply_wake(&grant, result);
        }
        self.reply_running(run, len)
    }

    pub(super) fn receive_ipc(&mut self, run: &Run, peer: u64, target: IpcReceive) -> Event {
        let receiver = run.thread();
        #[cfg(not(feature = "vm-test"))]
        self.verify_ipc_destination(receiver, target.root);
        let Some(mailbox) = self.mailbox.as_mut() else {
            return self.reply_running(run, IPC_ACCESS);
        };
        match mailbox.slot.payload_for(receiver, peer) {
            Ok(Some(_)) => {
                let result = self.deliver_ipc(receiver, target);
                self.reply_running(run, result)
            }
            Ok(None) => {
                assert!(mailbox.waiting.is_none());
                let grant = self.park(run);
                self.mailbox.as_mut().unwrap().waiting = Some((grant, target));
                Event::IpcParked(receiver)
            }
            Err(error) => self.reply_running(run, error),
        }
    }

    /// The scheduler holds the live task and mailbox exclusively through
    /// the corresponding send, receive or retirement transaction.
    #[cfg(not(feature = "vm-test"))]
    fn verify_ipc_destination(&self, receiver: Pid, root: RootIdentity) {
        let index = self.index(receiver).expect("live receiver");
        self.live[index]
            .as_ref()
            .unwrap()
            .task
            .verify_deferred_root(root)
            .expect("exact pending IPC destination root lifetime");
    }

    fn deliver_ipc(&mut self, receiver: Pid, target: IpcReceive) -> i64 {
        let index = self.index(receiver).expect("live receiver");
        let mailbox = self.mailbox.as_mut().expect("authorized mailbox");
        let source = mailbox
            .slot
            .payload_for(receiver, mailbox.slot.sender.get())
            .expect("authorized receiver")
            .expect("message present");
        if target.len < source.len() {
            return IPC_SHORT;
        }
        let space = &mut self.live[index].as_mut().unwrap().task.space;
        // A blocked destination belongs to the still-inactive receiver
        // address space. The checked copy validates the full supplied payload.
        match space.copy_to_user(target.address, source) {
            Ok(()) => (),
            Err(Error::InvalidAddress | Error::NotMapped | Error::AccessDenied) => {
                return BAD_ADDRESS;
            }
            Err(error) => panic!("IPC mailbox destination: {error:?}"),
        }
        let len = source.len() as i64;
        mailbox.slot.consume();
        #[cfg(not(feature = "vm-test"))]
        if self.console.enable_after_ipc(receiver) {
            crate::arch::serial::line(format_args!("BNIX_BOOT_IPC delivered=1 bytes={len}"));
        }
        len
    }

    fn reply_running(&mut self, run: &Run, result: i64) -> Event {
        let id = run.thread();
        self.set_parked_result(id, result);
        self.finish(run, Disposition::Ready);
        Event::IpcResolved(id, result)
    }

    fn reply_wake(&mut self, grant: &Wake, result: i64) {
        self.set_parked_result(grant.thread(), result);
        self.wake(grant);
    }

    pub(super) fn retire_ipc(&mut self, id: Pid) {
        if let Some(mailbox) = self.mailbox.as_ref()
            && id == mailbox.slot.sender
            && let Some((grant, _target)) = mailbox.waiting.as_ref()
        {
            assert_eq!(grant.thread(), mailbox.slot.receiver);
            self.validate_wake(grant);
            #[cfg(not(feature = "vm-test"))]
            self.verify_ipc_destination(grant.thread(), _target.root);
        }
        let Some(mailbox) = self.mailbox.take() else {
            return;
        };
        if id == mailbox.slot.sender {
            if let Some((grant, _)) = mailbox.waiting {
                self.reply_wake(&grant, IPC_BROKEN);
            }
        } else if id != mailbox.slot.receiver {
            self.mailbox = Some(mailbox);
        }
    }

    #[cfg(feature = "vm-test")]
    pub(in crate::process) fn ipc_closed(&self) -> bool {
        self.mailbox.is_none()
    }
}
