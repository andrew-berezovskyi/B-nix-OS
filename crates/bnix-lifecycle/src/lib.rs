#![no_std]
#![forbid(unsafe_code)]

//! Bounded process identity, immutable credentials, and parent-owned reaping.

use core::num::NonZeroU64;

pub type Pid = NonZeroU64;
pub const INIT: Pid = NonZeroU64::MIN;

/// Effective UID and primary GID assigned by a trusted process admission
/// owner. No user-supplied identity or credential mutation is supported.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Credentials {
    pub uid: u32,
    pub gid: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExitStatus {
    Exited(u32),
    Fault { vector: u8, error: u64 },
    InvalidReturn,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Full,
    IdExhausted,
    Missing,
    ParentExited,
    NotChild,
    AlreadyExited,
    InitialProcess,
}

#[derive(Clone, Copy)]
struct Process {
    id: Pid,
    parent: Pid,
    credentials: Credentials,
    outcome: Option<ExitStatus>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExitNotification {
    pub parent: Pid,
    /// Init may already be waiting and must recheck its adopted children.
    pub init_adopted_zombie: bool,
}

/// Use under exclusive scheduler ownership. Retire execution and resources
/// before recording a terminal status. Synchronize waiter registration with
/// the status check before parking a parent.
pub struct ProcessTable<const N: usize> {
    slots: [Option<Process>; N],
    last: Pid,
}

impl<const N: usize> ProcessTable<N> {
    pub fn new(credentials: Credentials) -> Result<Self, Error> {
        let mut slots = [None; N];
        *slots.first_mut().ok_or(Error::Full)? = Some(Process {
            id: INIT,
            parent: INIT,
            credentials,
            outcome: None,
        });
        Ok(Self { slots, last: INIT })
    }

    /// Default admission inherits the current live parent's credentials.
    pub fn spawn(&mut self, parent: Pid) -> Result<Pid, Error> {
        self.admit(parent, None)
    }

    /// Explicit admission under a kernel-authenticated policy. The caller
    /// must independently authorize this identity before creating the task.
    pub fn spawn_with_credentials(
        &mut self,
        parent: Pid,
        credentials: Credentials,
    ) -> Result<Pid, Error> {
        self.admit(parent, Some(credentials))
    }

    /// Predict the next child identity without publishing it or consuming a
    /// slot. The caller must retain exclusive scheduler ownership until admit.
    /// Admission repeats the same validation before committing the record.
    pub fn preflight_spawn(&self, parent: Pid) -> Result<Pid, Error> {
        self.admission(parent).map(|(_, id, _)| id)
    }

    fn admission(&self, parent: Pid) -> Result<(usize, Pid, Credentials), Error> {
        let parent_slot = self.index(parent)?;
        let parent_record = self.slots[parent_slot].unwrap();
        if parent_record.outcome.is_some() {
            return Err(Error::ParentExited);
        }
        let slot = self
            .slots
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Full)?;
        // Native results use negative i64 values for errors, so even the
        // final process identity must fit the positive signed result range.
        let id = self
            .last
            .checked_add(1)
            .filter(|id| id.get() <= i64::MAX as u64)
            .ok_or(Error::IdExhausted)?;
        Ok((slot, id, parent_record.credentials))
    }

    fn admit(&mut self, parent: Pid, credentials: Option<Credentials>) -> Result<Pid, Error> {
        let (slot, id, inherited) = self.admission(parent)?;
        self.slots[slot] = Some(Process {
            id,
            parent,
            credentials: credentials.unwrap_or(inherited),
            outcome: None,
        });
        self.last = id;
        Ok(id)
    }

    /// Only a live process record can authorize an operation. Reaping and
    /// orphan adoption do not change credentials of other live identities.
    pub fn credentials(&self, id: Pid) -> Result<Credentials, Error> {
        let record = self.slots[self.index(id)?].unwrap();
        if record.outcome.is_some() {
            return Err(Error::AlreadyExited);
        }
        Ok(record.credentials)
    }

    /// Record one terminal outcome and return the parent to notify.
    /// Adopt both live children and zombies before publishing the outcome.
    pub fn exit(&mut self, id: Pid, outcome: ExitStatus) -> Result<ExitNotification, Error> {
        if id == INIT {
            return Err(Error::InitialProcess);
        }
        let index = self.index(id)?;
        let process = self.slots[index].unwrap();
        if process.outcome.is_some() {
            return Err(Error::AlreadyExited);
        }
        let mut init_adopted_zombie = false;
        for child in self.slots.iter_mut().flatten() {
            if child.parent == id {
                child.parent = INIT;
                init_adopted_zombie |= child.outcome.is_some();
            }
        }
        self.slots[index] = Some(Process {
            outcome: Some(outcome),
            ..process
        });
        Ok(ExitNotification {
            parent: process.parent,
            init_adopted_zombie,
        })
    }

    /// Retire the initial supervisor after its actual execution and resource
    /// ownership end. Keep the reserved identity as a terminal sentinel so
    /// it cannot authenticate an operation, admit a child or reap afterward.
    /// The caller must end dispatch and reclaim any remaining children if
    /// the supervisor terminated before its final reap.
    pub fn retire_init(&mut self, outcome: ExitStatus) -> Result<(), Error> {
        let index = self.index(INIT)?;
        let init = self.slots[index].unwrap();
        if init.outcome.is_some() {
            return Err(Error::AlreadyExited);
        }
        self.slots[index] = Some(Process {
            outcome: Some(outcome),
            ..init
        });
        Ok(())
    }

    /// A clean native shutdown has a terminal supervisor and no remaining
    /// child records, including unreaped zombies. An early supervisor exit
    /// cannot satisfy this condition merely by retiring its own record.
    pub fn shutdown_complete(&self) -> bool {
        let Some(Some(init)) = self.slots.first() else {
            return false;
        };
        init.id == INIT && init.outcome.is_some() && self.slots[1..].iter().all(Option::is_none)
    }

    /// Return `None` for a live child. Consume a terminal outcome at most
    /// once, freeing a slot while retaining monotonic process identities.
    pub fn reap(&mut self, parent: Pid, child: Pid) -> Result<Option<ExitStatus>, Error> {
        let parent_index = self.index(parent)?;
        if self.slots[parent_index].unwrap().outcome.is_some() {
            return Err(Error::ParentExited);
        }
        let index = self.index(child)?;
        let record = self.slots[index].unwrap();
        if child == INIT || record.parent != parent {
            return Err(Error::NotChild);
        }
        if record.outcome.is_some() {
            self.slots[index] = None;
        }
        Ok(record.outcome)
    }

    fn index(&self, id: Pid) -> Result<usize, Error> {
        self.slots
            .iter()
            .position(|slot| slot.is_some_and(|process| process.id == id))
            .ok_or(Error::Missing)
    }
}

#[cfg(test)]
mod tests;
