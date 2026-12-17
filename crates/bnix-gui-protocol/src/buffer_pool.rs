//! Compositor-local ordering for bounded software frame buffers.

pub const MAX_BUFFERS: usize = 16;

/// Local identity within one authenticated session's pool.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BufferKey {
    slot: usize,
    generation: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Commit {
    buffer: BufferKey,
    serial: u64,
}

impl Commit {
    pub const fn buffer(self) -> BufferKey {
        self.buffer
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Reading(Commit);

impl Reading {
    pub const fn buffer(self) -> BufferKey {
        self.0.buffer
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BufferError {
    Capacity,
    IdentityExhausted,
    StaleBuffer,
    StaleCommit,
    Busy,
    ShuttingDown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum State {
    Writable,
    Queued(u64),
    Reading(u64),
}

#[derive(Clone, Copy)]
struct Slot {
    generation: u64,
    state: State,
}

/// Tracks buffer protocol ordering only. The compositor separately enforces
/// stable bytes using an immutable snapshot or revoked producer write access.
pub struct BufferPool {
    slots: [Option<Slot>; MAX_BUFFERS],
    next_serial: Option<u64>,
    shutting_down: bool,
}

impl Default for BufferPool {
    fn default() -> Self {
        Self::new()
    }
}

impl BufferPool {
    pub const fn new() -> Self {
        Self {
            slots: [None; MAX_BUFFERS],
            next_serial: Some(1),
            shutting_down: false,
        }
    }

    /// Permanently stop admitting work for this endpoint. Repeated calls
    /// preserve the same shutdown state. The owner discards queued commits,
    /// waits for active readers to complete, then detaches the released keys.
    /// Caller-owned bytes and endpoint notification are managed separately.
    pub fn begin_shutdown(&mut self) {
        self.shutting_down = true;
    }

    /// Report that shutdown was requested and all pool entries were detached.
    pub fn shutdown_complete(&self) -> bool {
        self.shutting_down && self.slots.iter().all(Option::is_none)
    }

    pub fn attach(&mut self) -> Result<BufferKey, BufferError> {
        self.check_open()?;
        let slot = self
            .slots
            .iter()
            .position(Option::is_none)
            .ok_or(BufferError::Capacity)?;
        let generation = self.issue_serial()?;
        self.slots[slot] = Some(Slot {
            generation,
            state: State::Writable,
        });
        Ok(BufferKey { slot, generation })
    }

    /// Detach only after discarding queued work or completing the final read.
    pub fn detach(&mut self, buffer: BufferKey) -> Result<(), BufferError> {
        if self.slot(buffer)?.state != State::Writable {
            return Err(BufferError::Busy);
        }
        self.slots[buffer.slot] = None;
        Ok(())
    }

    /// Queue once the caller has established an immutable view for this commit.
    pub fn submit(&mut self, buffer: BufferKey) -> Result<Commit, BufferError> {
        self.check_open()?;
        if self.slot(buffer)?.state != State::Writable {
            return Err(BufferError::Busy);
        }
        let serial = self.issue_serial()?;
        self.slot(buffer)?.state = State::Queued(serial);
        Ok(Commit { buffer, serial })
    }

    pub fn begin_read(&mut self, commit: Commit) -> Result<Reading, BufferError> {
        self.check_open()?;
        let slot = self.slot(commit.buffer)?;
        if slot.state != State::Queued(commit.serial) {
            return Err(BufferError::StaleCommit);
        }
        slot.state = State::Reading(commit.serial);
        Ok(Reading(commit))
    }

    /// Cancel work that has not begun reading. The returned key may be
    /// released to a live producer only after the caller retires the snapshot.
    /// During shutdown the owner can detach the released key instead.
    pub fn discard(&mut self, commit: Commit) -> Result<BufferKey, BufferError> {
        self.release(commit, State::Queued(commit.serial))
    }

    /// Call only after the consumer has stopped accessing this exact buffer.
    /// During shutdown the owner can detach the released key.
    pub fn finish_read(&mut self, reading: Reading) -> Result<BufferKey, BufferError> {
        let commit = reading.0;
        self.release(commit, State::Reading(commit.serial))
    }

    fn release(&mut self, commit: Commit, required: State) -> Result<BufferKey, BufferError> {
        let slot = self.slot(commit.buffer)?;
        if slot.state != required {
            return Err(BufferError::StaleCommit);
        }
        slot.state = State::Writable;
        Ok(commit.buffer)
    }

    fn check_open(&self) -> Result<(), BufferError> {
        if self.shutting_down {
            return Err(BufferError::ShuttingDown);
        }
        Ok(())
    }

    fn slot(&mut self, key: BufferKey) -> Result<&mut Slot, BufferError> {
        self.slots[key.slot]
            .as_mut()
            .filter(|slot| slot.generation == key.generation)
            .ok_or(BufferError::StaleBuffer)
    }

    fn issue_serial(&mut self) -> Result<u64, BufferError> {
        let serial = self.next_serial.ok_or(BufferError::IdentityExhausted)?;
        self.next_serial = serial.checked_add(1);
        Ok(serial)
    }
}

#[cfg(test)]
mod tests;
