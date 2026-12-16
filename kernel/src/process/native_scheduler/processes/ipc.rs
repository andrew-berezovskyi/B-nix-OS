//! One bounded sender-to-receiver mailbox, owned by the masked BSP scheduler.

use super::{Event, Pid, Processes};
use crate::{
    memory::paging::Error,
    process::{BAD_ADDRESS, IpcMessage, IpcReceive},
};

pub(in crate::process) const IPC_ACCESS: i64 = -13;
pub(in crate::process) const IPC_FULL: i64 = -11;
pub(in crate::process) const IPC_SHORT: i64 = -90;
pub(in crate::process) const IPC_BROKEN: i64 = -32;

pub(super) struct Mailbox {
    sender: Pid,
    receiver: Pid,
    queued: Option<IpcMessage>,
    waiting: Option<IpcReceive>,
}

impl<const N: usize> Processes<'_, N> {
    pub(in crate::process) fn authorize_ipc(&mut self, sender: Pid, receiver: Pid) {
        assert!(self.mailbox.is_none());
        assert_ne!(sender, receiver);
        assert!(self.index(sender).is_some() && self.index(receiver).is_some());
        self.mailbox = Some(Mailbox {
            sender,
            receiver,
            queued: None,
            waiting: None,
        });
    }

    pub(super) fn send_ipc(&mut self, sender: Pid, peer: u64, message: IpcMessage) -> Event {
        let Some(mailbox) = self
            .mailbox
            .as_mut()
            .filter(|m| m.sender == sender && m.receiver.get() == peer)
        else {
            return self.reply_ipc(sender, IPC_ACCESS);
        };
        if mailbox.queued.is_some() {
            return self.reply_ipc(sender, IPC_FULL);
        }
        let len = message.len as i64;
        mailbox.queued = Some(message);
        if let Some(target) = mailbox.waiting.take() {
            let receiver = mailbox.receiver;
            self.deliver_ipc(receiver, target);
        }
        self.reply_ipc(sender, len)
    }

    pub(super) fn receive_ipc(&mut self, receiver: Pid, peer: u64, target: IpcReceive) -> Event {
        let Some(mailbox) = self
            .mailbox
            .as_mut()
            .filter(|m| m.receiver == receiver && m.sender.get() == peer)
        else {
            return self.reply_ipc(receiver, IPC_ACCESS);
        };
        if mailbox.queued.is_some() {
            self.deliver_ipc(receiver, target)
        } else {
            assert!(mailbox.waiting.replace(target).is_none());
            Event::IpcParked(receiver)
        }
    }

    fn deliver_ipc(&mut self, receiver: Pid, target: IpcReceive) -> Event {
        let index = self.index(receiver).expect("live receiver");
        let mailbox = self.mailbox.as_mut().expect("authorized mailbox");
        let message = mailbox.queued.as_ref().expect("message present");
        if target.len < message.len {
            return self.reply_ipc(receiver, IPC_SHORT);
        }
        let source = &message.bytes[..message.len];
        let space = &mut self.live[index].as_mut().unwrap().task.space;
        // A blocked destination belongs to the still-inactive receiver
        // address space. The checked copy validates the full supplied payload.
        match space.copy_to_user(target.address, source) {
            Ok(()) => (),
            Err(Error::InvalidAddress | Error::NotMapped | Error::AccessDenied) => {
                return self.reply_ipc(receiver, BAD_ADDRESS);
            }
            Err(error) => panic!("IPC mailbox destination: {error:?}"),
        }
        let len = source.len() as i64;
        mailbox.queued = None;
        #[cfg(not(feature = "vm-test"))]
        if self.console.enable_after_ipc(receiver) {
            crate::arch::serial::line(format_args!("BNIX_BOOT_IPC delivered=1 bytes={len}"));
        }
        self.reply_ipc(receiver, len)
    }

    fn reply_ipc(&mut self, id: Pid, result: i64) -> Event {
        self.set_parked_result(id, result);
        self.ready.enqueue(id).expect("ready slot for IPC reply");
        Event::IpcResolved(id, result)
    }

    pub(super) fn retire_ipc(&mut self, id: Pid) {
        let Some(mailbox) = self.mailbox.take() else {
            return;
        };
        if id == mailbox.sender {
            if mailbox.waiting.is_some() {
                self.reply_ipc(mailbox.receiver, IPC_BROKEN);
            }
        } else if id != mailbox.receiver {
            self.mailbox = Some(mailbox);
        }
    }

    #[cfg(feature = "vm-test")]
    pub(in crate::process) fn ipc_closed(&self) -> bool {
        self.mailbox.is_none()
    }
}
