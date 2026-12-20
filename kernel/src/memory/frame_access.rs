//! Native frame bookkeeping through either an exclusive allocator or a
//! scoped, IRQ-serialized shared owner. No guard leaves a bitmap operation.

use bnix_memory::{FrameAllocator, FreeError};

pub(crate) trait FrameAccess {
    fn available(&self) -> usize;
    fn allocate(&mut self) -> Option<u64>;
    fn allocate_batch<const N: usize>(&mut self) -> Option<[u64; N]>;
    fn free(&mut self, frame: u64) -> Result<(), FreeError>;
}

impl FrameAccess for FrameAllocator<'_> {
    fn available(&self) -> usize {
        FrameAllocator::available(self)
    }

    fn allocate(&mut self) -> Option<u64> {
        FrameAllocator::allocate(self)
    }

    fn allocate_batch<const N: usize>(&mut self) -> Option<[u64; N]> {
        FrameAllocator::allocate_batch(self)
    }

    fn free(&mut self, frame: u64) -> Result<(), FreeError> {
        FrameAllocator::free(self, frame)
    }
}

/// Tracks the exact successful allocation and retirement operations of an
/// existing frame owner. Its caller still holds the physical frame authority.
pub(in crate::memory) struct AccountedFrames<'a, F> {
    frames: &'a mut F,
    owned: &'a mut usize,
}

impl<'a, F: FrameAccess> AccountedFrames<'a, F> {
    pub(in crate::memory) fn new(frames: &'a mut F, owned: &'a mut usize) -> Self {
        Self { frames, owned }
    }
}

impl<F: FrameAccess> FrameAccess for AccountedFrames<'_, F> {
    fn available(&self) -> usize {
        self.frames.available()
    }

    fn allocate(&mut self) -> Option<u64> {
        let next = self
            .owned
            .checked_add(1)
            .expect("owned frame count overflow");
        let frame = self.frames.allocate()?;
        *self.owned = next;
        Some(frame)
    }

    fn allocate_batch<const N: usize>(&mut self) -> Option<[u64; N]> {
        let next = self
            .owned
            .checked_add(N)
            .expect("owned frame count overflow");
        let frames = self.frames.allocate_batch::<N>()?;
        *self.owned = next;
        Some(frames)
    }

    fn free(&mut self, frame: u64) -> Result<(), FreeError> {
        let next = self
            .owned
            .checked_sub(1)
            .expect("owned frame count underflow");
        self.frames.free(frame)?;
        *self.owned = next;
        Ok(())
    }
}

#[cfg(any(test, not(any(feature = "vm-test", feature = "storage-service"))))]
use crate::arch::irq_lock::IrqLock;

/// The original allocator is exclusively borrowed for the entire owner
/// lifetime. Each shared handle can acquire only its bookkeeping lock.
/// Mapping, context lifetime and CPU admission authority remain separate.
#[cfg(any(test, not(any(feature = "vm-test", feature = "storage-service"))))]
pub(crate) struct SharedFrames<'owner, 'map> {
    allocator: IrqLock<&'owner mut FrameAllocator<'map>>,
}

#[cfg(any(test, not(any(feature = "vm-test", feature = "storage-service"))))]
impl<'owner, 'map> SharedFrames<'owner, 'map> {
    pub(crate) fn new(allocator: &'owner mut FrameAllocator<'map>) -> Self {
        Self {
            allocator: IrqLock::new(allocator),
        }
    }

    fn with_allocator<T>(&self, action: impl FnOnce(&mut FrameAllocator<'map>) -> T) -> T {
        // Every caller below performs only leaf bitmap bookkeeping. The
        // private guard is released before any mapping, I/O or scheduling.
        // On contention the CPU waits only for another such finite action.
        loop {
            if let Some(mut allocator) = self.allocator.try_lock() {
                return action(&mut allocator);
            }
            core::hint::spin_loop();
        }
    }
}

#[cfg(any(test, not(any(feature = "vm-test", feature = "storage-service"))))]
impl FrameAccess for &SharedFrames<'_, '_> {
    fn available(&self) -> usize {
        self.with_allocator(|allocator| allocator.available())
    }

    fn allocate(&mut self) -> Option<u64> {
        self.with_allocator(FrameAllocator::allocate)
    }

    fn allocate_batch<const N: usize>(&mut self) -> Option<[u64; N]> {
        self.with_allocator(FrameAllocator::allocate_batch)
    }

    fn free(&mut self, frame: u64) -> Result<(), FreeError> {
        self.with_allocator(|allocator| allocator.free(frame))
    }
}

#[cfg(test)]
mod tests;
