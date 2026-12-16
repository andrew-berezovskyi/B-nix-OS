//! One BSP-owned, coherent x86 DMA32 frame for the disposable VirtIO probe.

use core::ptr::with_exposed_provenance_mut;

use bnix_memory::{FRAME_BYTES, FrameAllocator};

use super::{ADDRESS, Error, NX, PRESENT, Tables, USER, WRITABLE};
use crate::arch::paging;

/// Dropping an unreleased DMA frame intentionally keeps it allocated.
#[must_use = "release only after device reset and bus mastering shutdown"]
pub(crate) struct DmaFrame {
    root: u64,
    physical: u64,
    virtual_base: u64,
}

impl DmaFrame {
    pub(crate) fn allocate(
        tables: &Tables,
        frames: &mut FrameAllocator<'_>,
    ) -> Result<Self, Error> {
        if tables.mmio_policy.is_none()
            || paging::root() != tables.root
            || !paging::interrupts_disabled()
            || !paging::write_back_pat_slot()
        {
            return Err(Error::AccessDenied);
        }
        let physical = frames.allocate().ok_or(Error::OutOfFrames)?;
        let checked = (|| {
            if physical >= 1u64 << 32 {
                return Err(Error::OutOfFrames);
            }
            let virtual_base = tables.direct(physical)?;
            let (_, leaf) = tables.lookup(virtual_base)?;
            const MASK: u64 = PRESENT | WRITABLE | USER | NX | (1 << 3) | (1 << 4) | (1 << 7);
            if leaf & ADDRESS != physical || leaf & MASK != PRESENT | WRITABLE | NX {
                return Err(Error::InvalidHierarchy);
            }
            // SAFETY: A fresh allocator-owned frame has a writable kernel
            // HHDM leaf and its address has not been published to the device.
            unsafe {
                with_exposed_provenance_mut::<u8>(virtual_base as usize)
                    .write_bytes(0, FRAME_BYTES as usize);
            }
            Ok(Self {
                root: tables.root,
                physical,
                virtual_base,
            })
        })();
        if checked.is_err() {
            frames
                .free(physical)
                .expect("unpublished DMA frame remains owned");
        }
        checked
    }

    pub(crate) fn physical_page(&self) -> u64 {
        self.physical
    }

    pub(crate) fn read_u8(&self, offset: u16) -> Result<u8, Error> {
        let address = self.range(offset, 1)?;
        // SAFETY: range verifies the active owned direct mapping and byte bounds.
        Ok(unsafe { with_exposed_provenance_mut::<u8>(address).read_volatile() })
    }

    pub(crate) fn read_le16(&self, offset: u16) -> Result<u16, Error> {
        let address = self.aligned_word(offset)?;
        // SAFETY: The complete word is in the live frame and suitably aligned.
        Ok(u16::from_le(unsafe {
            with_exposed_provenance_mut::<u16>(address).read_volatile()
        }))
    }

    pub(crate) fn read_bytes(&self, offset: u16, output: &mut [u8]) -> Result<(), Error> {
        let address = self.range(offset, output.len())?;
        for (index, byte) in output.iter_mut().enumerate() {
            // SAFETY: The entire range was checked before the first access.
            *byte = unsafe { with_exposed_provenance_mut::<u8>(address + index).read_volatile() };
        }
        Ok(())
    }

    pub(crate) fn write_u8(&mut self, offset: u16, value: u8) -> Result<(), Error> {
        self.write_bytes(offset, &[value])
    }

    pub(crate) fn write_le16(&mut self, offset: u16, value: u16) -> Result<(), Error> {
        let address = self.aligned_word(offset)?;
        // SAFETY: The complete word is in the live frame and suitably aligned.
        unsafe { with_exposed_provenance_mut::<u16>(address).write_volatile(value.to_le()) };
        Ok(())
    }

    pub(crate) fn write_bytes(&mut self, offset: u16, input: &[u8]) -> Result<(), Error> {
        let address = self.range(offset, input.len())?;
        for (index, &byte) in input.iter().enumerate() {
            // SAFETY: The entire range was checked before the first access.
            unsafe { with_exposed_provenance_mut::<u8>(address + index).write_volatile(byte) };
        }
        Ok(())
    }

    fn aligned_word(&self, offset: u16) -> Result<usize, Error> {
        if !offset.is_multiple_of(2) {
            return Err(Error::InvalidAddress);
        }
        self.range(offset, 2)
    }

    fn range(&self, offset: u16, bytes: usize) -> Result<usize, Error> {
        if paging::root() != self.root || !paging::interrupts_disabled() {
            return Err(Error::AccessDenied);
        }
        let offset = usize::from(offset);
        if offset
            .checked_add(bytes)
            .is_none_or(|end| end > FRAME_BYTES as usize)
        {
            return Err(Error::InvalidAddress);
        }
        Ok(self.virtual_base as usize + offset)
    }

    /// # Safety
    /// Use the original allocator. If the frame address was ever published,
    /// the caller has observed device reset and disabled PCI bus mastering.
    /// The caller has retired all queue descriptors and CPU references.
    pub(crate) unsafe fn release(self, frames: &mut FrameAllocator<'_>) -> Result<(), Error> {
        if paging::root() != self.root || !paging::interrupts_disabled() {
            return Err(Error::AccessDenied);
        }
        frames
            .free(self.physical)
            .map_err(|_| Error::InvalidHierarchy)
    }
}
