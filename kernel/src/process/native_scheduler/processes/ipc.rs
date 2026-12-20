//! One bounded sender-to-receiver mailbox, owned by the masked BSP scheduler.

use super::{Disposition, Event, Pid, Processes, Run};
use crate::{
    memory::paging::Error,
    process::{
        BAD_ADDRESS, IpcMessage, IpcReceive,
        ipc_slot::{IPC_ACCESS, IPC_BROKEN, IPC_SHORT, IpcSlot},
    },
};

pub(super) struct Mailbox {
    slot: IpcSlot,
    waiting: Option<IpcReceive>,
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
        let len = match mailbox.slot.send(sender, peer, message) {
            Ok(len) => len as i64,
            Err(error) => return self.reply_running(run, error),
        };
        let waiting = mailbox.waiting.as_ref().map(|_| mailbox.slot.receiver);
        if let Some(receiver) = waiting {
            // Preflight the blocked receiver before consuming its condition
            // or its destination memory. BSP owns both until wake completion.
            self.validate_wake(receiver);
            let target = self.mailbox.as_mut().unwrap().waiting.take().unwrap();
            let result = self.deliver_ipc(receiver, target);
            self.reply_wake(receiver, result);
        }
        self.reply_running(run, len)
    }

    pub(super) fn receive_ipc(&mut self, run: &Run, peer: u64, target: IpcReceive) -> Event {
        let receiver = run.thread();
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
                self.finish(run, Disposition::Blocked);
                self.mailbox.as_mut().unwrap().waiting = Some(target);
                Event::IpcParked(receiver)
            }
            Err(error) => self.reply_running(run, error),
        }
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

    fn reply_wake(&mut self, id: Pid, result: i64) {
        self.set_parked_result(id, result);
        self.wake(id);
    }

    pub(super) fn retire_ipc(&mut self, id: Pid) {
        if let Some(mailbox) = self.mailbox.as_ref()
            && id == mailbox.slot.sender
            && mailbox.waiting.is_some()
        {
            self.validate_wake(mailbox.slot.receiver);
        }
        let Some(mailbox) = self.mailbox.take() else {
            return;
        };
        if id == mailbox.slot.sender {
            if mailbox.waiting.is_some() {
                self.reply_wake(mailbox.slot.receiver, IPC_BROKEN);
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
