//! Exclusive, scoped supervisor MMIO for isolated one-BSP VM probes.

use super::{ADDRESS, Error, NX, PRESENT, RW, Tables, USER, WRITABLE};
use crate::{arch, boot};
use bnix_memory::FrameAllocator;

const PAGE: u64 = 0xffff_fc80_0000_0000;
const PWT_PCD: u64 = (1 << 3) | (1 << 4);
const PAT: u64 = 1 << 7;
const REQUIRED: u64 = ADDRESS | PRESENT | WRITABLE | USER | NX | PAT | PWT_PCD;

/// An exact hardware aperture with exclusive control of its decode lifetime.
///
/// # Safety
/// The implementer establishes the device and BAR identity by checked hardware
/// discovery, exclusive endpoint ownership, and containment of the whole page
/// within its assigned BAR and firmware-controlled forwarding aperture. The
/// physical page stays fixed during the borrow. For PCI, check_decode_off must
/// verify the same endpoint's live MEM and BME command bits are both clear. A
/// non-PCI implementer must verify its sole access path is quiescent.
pub(crate) unsafe trait HardwareMmioAuthority {
    fn physical_page(&self) -> u64;
    fn check_decode_off(&mut self) -> Result<(), &'static str>;
}

/// This lease intentionally has no automatic cleanup. Without a successful
/// decode-off check the aperture and its table frames remain quarantined.
#[must_use = "explicitly revoke and check the result before leaving the probe"]
pub(crate) struct PlatformMmioMapping<'a, 'map, A> {
    tables: &'a mut Tables,
    frames: &'a mut FrameAllocator<'map>,
    authority: &'a mut A,
    path: [u64; 4],
    before: usize,
}

impl<A: HardwareMmioAuthority> PlatformMmioMapping<'_, '_, A> {
    pub(crate) fn virtual_page(&self) -> u64 {
        PAGE
    }

    pub(crate) fn authority_mut(&mut self) -> &mut A {
        self.authority
    }

    pub(crate) fn revoke(self) -> Result<(), Error> {
        self.authority.check_decode_off().map_err(Error::Control)?;
        if arch::paging::root() != self.tables.root || !arch::paging::interrupts_disabled() {
            return Err(Error::AccessDenied);
        }
        let indices = Tables::indices(PAGE)?;
        if self.tables.path(indices)? != self.path
            || self.tables.lookup(PAGE)?.1 & REQUIRED
                != (self.authority.physical_page() | PRESENT | WRITABLE | NX | PWT_PCD)
        {
            return Err(Error::InvalidHierarchy);
        }
        self.tables
            .clear_platform_branch(indices, self.path, self.frames);
        if self.frames.available() != self.before
            || self.tables.lookup(PAGE) != Err(Error::NotMapped)
        {
            return Err(Error::InvalidHierarchy);
        }
        Ok(())
    }
}

impl Tables {
    pub(crate) fn map_platform_mmio<'a, 'map, A: HardwareMmioAuthority>(
        &'a mut self,
        authority: &'a mut A,
        frames: &'a mut FrameAllocator<'map>,
    ) -> Result<PlatformMmioMapping<'a, 'map, A>, Error> {
        if arch::paging::root() != self.root
            || !arch::paging::interrupts_disabled()
            || !arch::paging::strong_uc_pat_slot()
            || !arch::paging::protections_enabled()
        {
            return Err(Error::AccessDenied);
        }
        // A failed setup or staged-memory check must occur with decode off.
        authority.check_decode_off().map_err(Error::Control)?;
        let physical = authority.physical_page();
        let aperture = self
            .mmio_policy
            .as_ref()
            .and_then(|policy| policy.admit(physical, self.physical_limit))
            .ok_or(Error::AccessDenied)?;
        let indices = Self::indices(PAGE)?;
        if self.read(self.root, indices[0]) != 0
            || self.lookup(self.direct(physical)?) != Err(Error::NotMapped)
        {
            return Err(Error::AlreadyMapped);
        }
        let before = frames.available();
        let table = self.leaf_table(indices, frames, false)?;
        // From a vacant PML4 entry leaf_table builds exactly three fresh
        // branches. Neither a neighboring owner nor an AP can reach them.
        let path = self.path(indices)?;
        self.write(table, indices[3], RW.leaf(aperture.physical())? | PWT_PCD);
        arch::paging::invalidate(PAGE);
        let installed = self
            .lookup(PAGE)
            .is_ok_and(|(_, leaf)| leaf & REQUIRED == physical | PRESENT | WRITABLE | NX | PWT_PCD);
        if !installed || before.checked_sub(3) != Some(frames.available()) {
            self.clear_platform_branch(indices, path, frames);
            return Err(Error::InvalidHierarchy);
        }
        Ok(PlatformMmioMapping {
            tables: self,
            frames,
            authority,
            path,
            before,
        })
    }

    fn clear_platform_branch(
        &self,
        indices: [usize; 4],
        path: [u64; 4],
        frames: &mut FrameAllocator<'_>,
    ) {
        self.write(self.root, indices[0], 0);
        arch::paging::invalidate(PAGE);
        for frame in path[1..].iter().rev() {
            frames
                .free(*frame)
                .expect("scope owns the three private table frames");
        }
    }
}

/// Build-profile gate for the standalone lifecycle proof.
pub(crate) const PROBE: bool = match option_env!("BNIX_SCOPED_MMIO_TEST") {
    Some(value) => matches!(value.as_bytes(), [b'1']),
    None => false,
};

/// Non-PCI authority for the CPU-local xAPIC test. It is created only from
/// the verified IA32_APIC_BASE of the only online CPU in this profile.
struct LocalApic(u64);

// SAFETY: This authority is only minted from the verified hardware MSR inside
// run_probe. It exposes its address only there, has no BME or external endpoint,
// and only the test's masked BSP can issue a synchronous register read.
unsafe impl HardwareMmioAuthority for LocalApic {
    fn physical_page(&self) -> u64 {
        self.0
    }
    fn check_decode_off(&mut self) -> Result<(), &'static str> {
        if arch::paging::interrupts_disabled() && arch::apic::bsp_base() == Ok(self.0) {
            return Ok(());
        }
        Err("local APIC access did not quiesce")
    }
}

pub(crate) fn run_probe(
    tables: &mut Tables,
    frames: &mut FrameAllocator<'_>,
    topology: &boot::mp::Boot,
) -> Result<(), Error> {
    let mut authority = LocalApic(arch::apic::bsp_base().map_err(Error::Control)?);
    let mut lease = tables.map_platform_mmio(&mut authority, frames)?;
    let page = lease.virtual_page();
    let physical = lease.authority_mut().physical_page();
    // SAFETY: The checked lease installs the CPU-local MMIO page as UC. The
    // documented xAPIC ID register at offset 0x20 admits aligned 32-bit reads.
    let id = unsafe {
        core::ptr::read_volatile(core::ptr::with_exposed_provenance::<u32>(
            page as usize + 0x20,
        ))
    } >> 24;
    lease.revoke()?;
    if id != topology.cpus()[topology.bsp()] {
        return Err(Error::Control(
            "scoped xAPIC aperture returned the wrong identity",
        ));
    }
    arch::serial::line(format_args!(
        "BNIX_SCOPED_MMIO_OK physical={physical:#x} id={id} supervisor=rw-nx cache=uc frames=restored"
    ));
    Ok(())
}
