//! Bounded compositor input routing before transport delivery.

use crate::{
    clipboard::{self, Clipboard},
    input::Event,
};

pub const MAX_RECEIVERS: usize = 16;
pub const MAX_QUEUED: usize = 32;

/// Opaque identity for an authenticated endpoint within one router lifetime.
/// The transport must bind this identity to its endpoint and never reuse it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Receiver {
    slot: usize,
    generation: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Resync {
    epoch: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RouteError {
    ReceiversFull,
    ReceiverExhausted,
    UnknownReceiver,
    NoReceiver,
    Overflow,
    ResyncRequired,
    StaleResync,
    StaleDelivery,
    EpochExhausted,
    Locked,
    NotLocked,
    WrongLockEndpoint,
}

/// An opaque queued event. It must pass the current route check at dispatch.
pub struct Delivery {
    receiver: Receiver,
    epoch: u64,
    event: Event,
}

pub struct InputRouter {
    receivers: [Option<u64>; MAX_RECEIVERS],
    next_receiver: Option<u64>,
    focus: Option<Receiver>,
    capture: Option<Receiver>,
    queue: [Option<Delivery>; MAX_QUEUED],
    head: usize,
    len: usize,
    epoch: Option<u64>,
    needs_resync: bool,
    clipboard: Clipboard,
    locked: bool,
}

impl Default for InputRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl InputRouter {
    pub const fn new() -> Self {
        Self {
            receivers: [None; MAX_RECEIVERS],
            next_receiver: Some(1),
            focus: None,
            capture: None,
            queue: [const { None }; MAX_QUEUED],
            head: 0,
            len: 0,
            epoch: Some(1),
            needs_resync: false,
            clipboard: Clipboard::new(),
            locked: false,
        }
    }

    pub fn attach(&mut self) -> Result<Receiver, RouteError> {
        let slot = self
            .receivers
            .iter()
            .position(Option::is_none)
            .ok_or(RouteError::ReceiversFull)?;
        let generation = self.next_receiver.ok_or(RouteError::ReceiverExhausted)?;
        self.next_receiver = generation.checked_add(1);
        self.receivers[slot] = Some(generation);
        Ok(Receiver { slot, generation })
    }

    pub fn detach(&mut self, receiver: Receiver) -> Result<(), RouteError> {
        self.require_live(receiver)?;
        self.clipboard.detach(receiver);
        self.receivers[receiver.slot] = None;
        let focused = self.focus == Some(receiver);
        let captured = self.capture == Some(receiver);
        if focused {
            self.focus = None;
        }
        if captured {
            self.capture = None;
        }
        if focused || captured {
            self.invalidate()?;
        }
        Ok(())
    }

    pub fn set_focus(&mut self, receiver: Option<Receiver>) -> Result<(), RouteError> {
        if self.locked {
            return Err(RouteError::Locked);
        }
        if let Some(receiver) = receiver {
            self.require_live(receiver)?;
        }
        if self.focus != receiver {
            self.invalidate()?;
            self.focus = receiver;
        }
        Ok(())
    }

    pub fn set_capture(&mut self, receiver: Option<Receiver>) -> Result<(), RouteError> {
        if self.locked {
            return Err(RouteError::Locked);
        }
        if let Some(receiver) = receiver {
            self.require_live(receiver)?;
        }
        if self.capture != receiver {
            self.invalidate()?;
            self.capture = receiver;
        }
        Ok(())
    }

    /// The trusted compositor calls this at the session lock boundary.
    /// Locking clears ordinary clipboard contents before authentication UI.
    pub fn set_clipboard_locked(&mut self, locked: bool) {
        self.clipboard.set_locked(locked || self.locked);
    }

    /// Enter the lock route using an endpoint registered by the trusted
    /// session service for authentication UI. An existing lock route can be
    /// reattached only after its endpoint has been detached.
    pub fn lock(&mut self, authentication: Receiver) -> Result<(), RouteError> {
        self.require_live(authentication)?;
        if self.locked {
            match self.focus {
                Some(current) if current == authentication => return Ok(()),
                Some(_) => return Err(RouteError::Locked),
                None => {}
            }
        }
        self.locked = true;
        self.clipboard.set_locked(true);
        self.focus = Some(authentication);
        self.capture = None;
        self.invalidate()
    }

    /// Restore ordinary input only after the trusted service has validated
    /// authentication from the current live lock endpoint.
    pub fn unlock(
        &mut self,
        authentication: Receiver,
        focus: Option<Receiver>,
    ) -> Result<(), RouteError> {
        if !self.locked {
            return Err(RouteError::NotLocked);
        }
        if self.focus != Some(authentication) || self.require_live(authentication).is_err() {
            return Err(RouteError::WrongLockEndpoint);
        }
        if let Some(receiver) = focus {
            self.require_live(receiver)?;
        }
        self.invalidate()?;
        self.focus = focus;
        self.locked = false;
        self.clipboard.set_locked(false);
        Ok(())
    }

    /// Copy after an explicit user action on the authenticated focused
    /// endpoint. The transport authenticates the endpoint and user intent.
    pub fn copy_text(&mut self, receiver: Receiver, bytes: &[u8]) -> Result<(), clipboard::Error> {
        self.clipboard_access(receiver)?;
        self.clipboard.copy(receiver, bytes)
    }

    /// Deliver text synchronously after an explicit paste action. The
    /// transport must deliver only to the authenticated focused recipient.
    /// Paste is a text operation. The recipient decides how to edit its state.
    pub fn paste_text<T>(
        &self,
        receiver: Receiver,
        deliver: impl FnOnce(&str) -> T,
    ) -> Result<T, clipboard::Error> {
        self.clipboard_access(receiver)?;
        self.clipboard.paste(deliver)
    }

    fn clipboard_access(&self, receiver: Receiver) -> Result<(), clipboard::Error> {
        if self.clipboard.locked() {
            return Err(clipboard::Error::Locked);
        }
        if self.focus != Some(receiver) || self.require_live(receiver).is_err() {
            return Err(clipboard::Error::NotFocused);
        }
        if self.needs_resync || self.epoch.is_none() {
            return Err(clipboard::Error::ResyncRequired);
        }
        Ok(())
    }

    pub fn enqueue(&mut self, event: Event) -> Result<(), RouteError> {
        let epoch = self.epoch.ok_or(RouteError::EpochExhausted)?;
        if self.needs_resync {
            return Err(RouteError::ResyncRequired);
        }
        let receiver = self.target(event).ok_or(RouteError::NoReceiver)?;
        if self.len == MAX_QUEUED {
            self.invalidate()?;
            return Err(RouteError::Overflow);
        }
        let tail = (self.head + self.len) % MAX_QUEUED;
        self.queue[tail] = Some(Delivery {
            receiver,
            epoch,
            event,
        });
        self.len += 1;
        Ok(())
    }

    pub fn take_next(&mut self) -> Option<Delivery> {
        if self.len == 0 {
            return None;
        }
        let delivery = self.queue[self.head].take();
        self.head = (self.head + 1) % MAX_QUEUED;
        self.len -= 1;
        delivery
    }

    /// Check again immediately before synchronous delivery. The callback must
    /// send only to the authenticated endpoint represented by the receiver.
    /// Asynchronous transport buffers need their own endpoint lifetime fence.
    pub fn dispatch<T>(
        &self,
        delivery: Delivery,
        send: impl FnOnce(Receiver, Event) -> T,
    ) -> Result<T, RouteError> {
        if self.epoch != Some(delivery.epoch)
            || self.needs_resync
            || self.target(delivery.event) != Some(delivery.receiver)
            || self.require_live(delivery.receiver).is_err()
        {
            return Err(RouteError::StaleDelivery);
        }
        Ok(send(delivery.receiver, delivery.event))
    }

    /// Route changes, active teardown and overflow discard all pending
    /// events. Resume only after resetting affected clients' input state.
    /// A compositor may conservatively reset all attached clients.
    pub fn pending_resync(&self) -> Result<Option<Resync>, RouteError> {
        let epoch = self.epoch.ok_or(RouteError::EpochExhausted)?;
        Ok(self.needs_resync.then_some(Resync { epoch }))
    }

    /// Acknowledge the exact route epoch after the caller completes reset.
    pub fn acknowledge_resync(&mut self, ticket: Resync) -> Result<(), RouteError> {
        if self.pending_resync()? != Some(ticket) {
            return Err(RouteError::StaleResync);
        }
        self.needs_resync = false;
        Ok(())
    }

    fn target(&self, event: Event) -> Option<Receiver> {
        match event {
            Event::Key { .. } => self.focus,
            Event::Motion { .. } | Event::Button { .. } => self.capture.or(self.focus),
        }
    }

    pub(crate) const fn is_locked(&self) -> bool {
        self.locked
    }

    pub(crate) fn require_live(&self, receiver: Receiver) -> Result<(), RouteError> {
        if self.receivers[receiver.slot] != Some(receiver.generation) {
            return Err(RouteError::UnknownReceiver);
        }
        Ok(())
    }

    fn invalidate(&mut self) -> Result<(), RouteError> {
        self.queue = [const { None }; MAX_QUEUED];
        self.head = 0;
        self.len = 0;
        self.needs_resync = true;
        self.epoch = self.epoch.and_then(|epoch| epoch.checked_add(1));
        self.epoch.ok_or(RouteError::EpochExhausted)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
