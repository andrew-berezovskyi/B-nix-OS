//! Bounded frame admission for one authenticated compositor receiver.

use crate::{
    buffer_pool::{BufferError, BufferKey, BufferPool, Commit, Reading},
    damage::Region,
    input_router::{InputRouter, Receiver},
    surface::Surface,
    surface_registry::{AcceptedDamage, RegistryError, SurfaceKey, SurfaceRegistry},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    WrongReceiver,
    BackingExtent,
    Surface(RegistryError),
    Buffer(BufferError),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Buffer {
    owner: Receiver,
    surface: SurfaceKey,
    key: BufferKey,
}

/// The backing slice covers an immutable snapshot for the exact attachment.
/// This is compositor-local evidence and carries no native handle rights.
pub struct QueuedFrame<'a> {
    buffer: Buffer,
    commit: Commit,
    descriptor: Surface,
    pixels: &'a [u8],
    damage: AcceptedDamage,
}

pub struct FrameRead<'a> {
    frame: &'a QueuedFrame<'a>,
    reading: Reading,
    regions: &'a [Region],
}

impl FrameRead<'_> {
    pub const fn descriptor(&self) -> Surface {
        self.frame.descriptor
    }

    pub const fn pixels(&self) -> &[u8] {
        self.frame.pixels
    }

    pub const fn regions(&self) -> &[Region] {
        self.regions
    }
}

/// The trusted compositor owns one queue per authenticated receiver
/// generation and uses it with that session's router and surface registry.
/// It provides immutable backing bytes and independently controls visibility
/// and presentation. The queue governs local ordering and extent only.
pub struct ReceiverFrames {
    owner: Receiver,
    pool: BufferPool,
}

impl ReceiverFrames {
    pub const fn new(owner: Receiver) -> Self {
        Self {
            owner,
            pool: BufferPool::new(),
        }
    }

    pub fn attach(
        &mut self,
        surfaces: &SurfaceRegistry,
        router: &InputRouter,
        surface: SurfaceKey,
    ) -> Result<Buffer, Error> {
        surfaces
            .receiver_descriptor(router, self.owner, surface)
            .map_err(Error::Surface)?;
        let key = self.pool.attach().map_err(Error::Buffer)?;
        Ok(Buffer {
            owner: self.owner,
            surface,
            key,
        })
    }

    pub fn submit<'a>(
        &mut self,
        surfaces: &SurfaceRegistry,
        router: &InputRouter,
        buffer: Buffer,
        pixels: &'a [u8],
        damage: &[u8],
        region_limit: usize,
    ) -> Result<QueuedFrame<'a>, Error> {
        self.check_owner(buffer)?;
        let descriptor = surfaces
            .receiver_descriptor(router, self.owner, buffer.surface)
            .map_err(Error::Surface)?;
        let extent =
            usize::try_from(descriptor.backing_bytes()).map_err(|_| Error::BackingExtent)?;
        let pixels = pixels.get(..extent).ok_or(Error::BackingExtent)?;
        let damage = surfaces
            .accept_damage_for_receiver(router, self.owner, buffer.surface, damage, region_limit)
            .map_err(Error::Surface)?;
        let commit = self.pool.submit(buffer.key).map_err(Error::Buffer)?;
        Ok(QueuedFrame {
            buffer,
            commit,
            descriptor,
            pixels,
            damage,
        })
    }

    /// Revalidate the attachment before beginning a read. Rejected pending
    /// work can still be discarded to return its slot to the compositor.
    pub fn begin_read<'a>(
        &mut self,
        surfaces: &'a SurfaceRegistry,
        router: &'a InputRouter,
        pending: &'a QueuedFrame<'_>,
    ) -> Result<FrameRead<'a>, Error> {
        self.check_owner(pending.buffer)?;
        let regions = surfaces
            .current_regions_for_receiver(router, &pending.damage)
            .map_err(Error::Surface)?;
        let reading = self
            .pool
            .begin_read(pending.commit)
            .map_err(Error::Buffer)?;
        Ok(FrameRead {
            frame: pending,
            reading,
            regions,
        })
    }

    /// Call once the consumer and presenter have stopped accessing this
    /// exact snapshot. A rejected release returns the original read token.
    pub fn finish_read<'a>(
        &mut self,
        read: FrameRead<'a>,
    ) -> Result<Buffer, (Error, FrameRead<'a>)> {
        let buffer = read.frame.buffer;
        match self
            .check_owner(buffer)
            .and_then(|()| self.pool.finish_read(read.reading).map_err(Error::Buffer))
        {
            Ok(_) => Ok(buffer),
            Err(error) => Err((error, read)),
        }
    }

    pub fn discard(&mut self, pending: &QueuedFrame<'_>) -> Result<Buffer, Error> {
        self.check_owner(pending.buffer)?;
        self.pool.discard(pending.commit).map_err(Error::Buffer)?;
        Ok(pending.buffer)
    }

    pub fn detach(&mut self, buffer: Buffer) -> Result<(), Error> {
        self.check_owner(buffer)?;
        self.pool.detach(buffer.key).map_err(Error::Buffer)
    }

    pub fn begin_shutdown(&mut self) {
        self.pool.begin_shutdown();
    }

    pub fn shutdown_complete(&self) -> bool {
        self.pool.shutdown_complete()
    }

    fn check_owner(&self, buffer: Buffer) -> Result<(), Error> {
        if buffer.owner != self.owner {
            return Err(Error::WrongReceiver);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
