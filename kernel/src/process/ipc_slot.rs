//! Bounded owned IPC payload and one-way PID admission.

use bnix_lifecycle::Pid;

pub(crate) const IPC_LIMIT: usize = 32;
pub(crate) const IPC_ACCESS: i64 = -13;
pub(crate) const IPC_FULL: i64 = -11;
pub(crate) const IPC_SHORT: i64 = -90;
pub(crate) const IPC_BROKEN: i64 = -32;

pub(crate) struct IpcMessage {
    pub(super) bytes: [u8; IPC_LIMIT],
    pub(super) len: usize,
}

impl IpcMessage {
    #[cfg(feature = "vm-test")]
    pub(crate) fn from_slice(input: &[u8]) -> Option<Self> {
        if input.is_empty() || input.len() > IPC_LIMIT {
            return None;
        }
        let mut bytes = [0; IPC_LIMIT];
        bytes[..input.len()].copy_from_slice(input);
        Some(Self {
            bytes,
            len: input.len(),
        })
    }
}

pub(crate) struct IpcSlot {
    pub(crate) sender: Pid,
    pub(crate) receiver: Pid,
    queued: Option<IpcMessage>,
}

impl IpcSlot {
    pub(crate) fn new(sender: Pid, receiver: Pid) -> Self {
        Self {
            sender,
            receiver,
            queued: None,
        }
    }

    pub(crate) fn send(
        &mut self,
        sender: Pid,
        peer: u64,
        message: IpcMessage,
    ) -> Result<usize, i64> {
        if self.sender != sender || self.receiver.get() != peer {
            return Err(IPC_ACCESS);
        }
        if self.queued.is_some() {
            return Err(IPC_FULL);
        }
        let length = message.len;
        self.queued = Some(message);
        Ok(length)
    }

    pub(crate) fn payload_for(&self, receiver: Pid, peer: u64) -> Result<Option<&[u8]>, i64> {
        if self.receiver != receiver || self.sender.get() != peer {
            return Err(IPC_ACCESS);
        }
        Ok(self
            .queued
            .as_ref()
            .map(|message| &message.bytes[..message.len]))
    }

    /// Consume only after a successful copy while the endpoint owner is exclusive.
    pub(crate) fn consume(&mut self) {
        self.queued = None;
    }
}
