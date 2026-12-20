//! Kernel-owned framebuffer aperture for the isolated display VM profile.

use core::ptr::{read_volatile, with_exposed_provenance_mut, write_volatile};

use super::{ADDRESS, Error, FRAME_BYTES, FrameAllocator, NX, PRESENT, RW, Tables, USER, WRITABLE};
use crate::{arch, boot};

const BASE: u64 = 0xffff_fd00_0000_1000;
const LIMIT: u64 = 64 * 1024 * 1024;
const UC: u64 = (1 << 3) | (1 << 4);
const PAT: u64 = 1 << 7;

pub(crate) const ENABLED: bool =
    matches!(option_env!("BNIX_DISPLAY_TEST"), Some(value) if matches!(value.as_bytes(), [b'1']));

impl Tables {
    pub(super) fn install_display(
        &self,
        info: &boot::Info,
        frames: &mut FrameAllocator<'_>,
    ) -> Result<(), Error> {
        let Some(framebuffer) = info
            .framebuffer
            .as_ref()
            .map_err(|_| Error::InvalidBootMapping)?
        else {
            return Ok(());
        };
        let pages = framebuffer.pages.clone().ok_or(Error::InvalidBootMapping)?;
        if pages.is_empty()
            || pages.end - pages.start > LIMIT
            || !arch::paging::strong_uc_pat_slot()
        {
            return Err(Error::InvalidBootMapping);
        }
        for physical in pages.clone().step_by(FRAME_BYTES as usize) {
            if self.lookup(self.direct(physical)?) != Err(Error::NotMapped) {
                return Err(Error::AlreadyMapped);
            }
            let page = BASE + (physical - pages.start);
            self.map_boot_leaf(page, physical, RW.leaf(physical)? | UC, frames)?;
            self.check_display_page(page, physical)?;
        }
        if self.lookup(BASE - FRAME_BYTES) != Err(Error::NotMapped)
            || self.lookup(BASE + (pages.end - pages.start)) != Err(Error::NotMapped)
        {
            return Err(Error::InvalidBootMapping);
        }
        Ok(())
    }

    fn check_display_page(&self, page: u64, physical: u64) -> Result<(), Error> {
        let expected = physical | PRESENT | WRITABLE | NX | UC;
        if self.lookup(page)?.1 & (ADDRESS | PRESENT | WRITABLE | NX | USER | PAT | UC) != expected
        {
            return Err(Error::InvalidBootMapping);
        }
        Ok(())
    }

    pub(crate) fn verify_display(&self, info: &boot::Info) -> Result<(), Error> {
        if arch::paging::root() != self.root {
            return Err(Error::AccessDenied);
        }
        let Some(framebuffer) = info
            .framebuffer
            .as_ref()
            .map_err(|_| Error::InvalidBootMapping)?
        else {
            if self.lookup(BASE) != Err(Error::NotMapped) {
                return Err(Error::AlreadyMapped);
            }
            arch::serial::line(format_args!("BNIX_DISPLAY_PAGING headless=1 mapped=0"));
            return Ok(());
        };
        let pages = framebuffer
            .pages
            .as_ref()
            .ok_or(Error::InvalidBootMapping)?;
        for physical in pages.clone().step_by(FRAME_BYTES as usize) {
            self.check_display_page(BASE + (physical - pages.start), physical)?;
        }
        for offset in [0, framebuffer.last_visible_pixel_offset()] {
            let relative = framebuffer
                .page_offset
                .checked_add(offset)
                .ok_or(Error::InvalidBootMapping)?;
            if relative
                .checked_add(4)
                .is_none_or(|end| end > pages.end - pages.start)
            {
                return Err(Error::InvalidBootMapping);
            }
            let pixel = with_exposed_provenance_mut::<u32>((BASE + relative) as usize);
            let probe = framebuffer.diagnostic_pixel();
            // SAFETY: The validated descriptor covers both aligned visible
            // pixels and the checked page envelope. The installed supervisor
            // UC aperture owns access during this probe.
            let observed = unsafe {
                let saved = read_volatile(pixel);
                write_volatile(pixel, probe);
                let observed = read_volatile(pixel);
                write_volatile(pixel, saved);
                observed
            };
            if observed != probe {
                return Err(Error::Control("framebuffer readback differed"));
            }
        }
        arch::serial::line(format_args!(
            "BNIX_DISPLAY_PAGING headless=0 width={} height={} rw=1 nx=1 uc=1 user=0 guards=2 readback=1",
            framebuffer.width, framebuffer.height
        ));
        Ok(())
    }
}
