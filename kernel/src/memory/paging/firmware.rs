//! Bounded read-only access to ACPI tables admitted by the boot memory map.

use alloc::vec::Vec;
use bnix_acpi::{InterruptController, Madt, Root, Table};
use bnix_memory::{FRAME_BYTES, FrameAllocator};
use core::ptr::{read_volatile, with_exposed_provenance};

use super::{ADDRESS, Error, NX, PRESENT, RO, Tables, USER, WRITABLE};
use crate::{arch, boot};

const ROOT_BYTES: usize = bnix_acpi::SDT_HEADER_BYTES + bnix_acpi::MAX_ROOT_ENTRIES * 8;
const MAX_MADT_BYTES: usize = 64 * 1024;

impl Tables {
    pub(super) fn install_firmware(
        &self,
        ranges: &boot::firmware::Ranges,
        frames: &mut FrameAllocator<'_>,
    ) -> Result<(), Error> {
        for region in ranges.iter() {
            for physical in region.step_by(FRAME_BYTES as usize) {
                let page = self.direct(physical)?;
                if self.lookup(page) != Err(Error::NotMapped) {
                    return Err(Error::InvalidBootMapping);
                }
                self.map_boot_page(page, physical, RO, frames)?;
                self.validate_firmware_leaf(physical)?;
            }
        }
        Ok(())
    }

    fn validate_firmware_leaf(&self, physical: u64) -> Result<(), Error> {
        let (_, leaf) = self.lookup(self.direct(physical)?)?;
        if leaf & (ADDRESS | PRESENT | WRITABLE | USER | NX) != physical | PRESENT | NX {
            return Err(Error::InvalidBootMapping);
        }
        Ok(())
    }

    fn copy_firmware(
        &self,
        ranges: &boot::firmware::Ranges,
        physical: u64,
        output: &mut [u8],
    ) -> Result<(), &'static str> {
        if !ranges.contains(physical, output.len()) || arch::paging::root() != self.root {
            return Err("ACPI read outside validated region or root");
        }
        let first = physical & !(FRAME_BYTES - 1);
        let last = (physical + output.len() as u64 - 1) & !(FRAME_BYTES - 1);
        for page in (first..=last).step_by(FRAME_BYTES as usize) {
            self.validate_firmware_leaf(page)
                .map_err(|_| "ACPI leaf protection differs")?;
        }
        let base = self
            .hhdm
            .checked_add(physical)
            .ok_or("ACPI virtual address wraps")?;
        for (index, byte) in output.iter_mut().enumerate() {
            // SAFETY: The whole range is inside admitted ACPI RAM, every
            // leaf was verified read-only supervisor NX in the active root.
            // Copy each byte rather than retain a firmware-backed reference.
            *byte =
                unsafe { read_volatile(with_exposed_provenance((base + index as u64) as usize)) };
        }
        Ok(())
    }

    /// Observe the checked live MADT without activating firmware interrupt
    /// routes. The current Limine/PIC owner remains in control.
    pub(crate) fn firmware_topology(
        &self,
        info: &boot::Info,
        mp: &boot::mp::Boot,
    ) -> Result<(), &'static str> {
        let ranges = info.firmware.as_ref().map_err(|&error| error)?;
        let rsdp = info.rsdp;
        let mut denied = [0xa5; 2];
        if self.copy_firmware(ranges, 0, &mut denied).is_ok()
            || self.copy_firmware(ranges, u64::MAX, &mut denied).is_ok()
            || denied != [0xa5; 2]
        {
            return Err("ACPI invalid read was not rejected unchanged");
        }
        let mut rsdp_bytes = [0; bnix_acpi::MAX_RSDP_BYTES];
        self.copy_firmware(ranges, rsdp, &mut rsdp_bytes[..36])?;
        let rsdp_size = if rsdp_bytes[15] >= 2 {
            let length = u32::from_le_bytes(rsdp_bytes[20..24].try_into().unwrap()) as usize;
            if !(36..=rsdp_bytes.len()).contains(&length) {
                return Err("RSDP length out of bounds");
            }
            length
        } else {
            20
        };
        self.copy_firmware(ranges, rsdp, &mut rsdp_bytes[..rsdp_size])?;
        let root = bnix_acpi::root_pointer(&rsdp_bytes[..rsdp_size]).map_err(|_| "RSDP invalid")?;
        let root_address = match root {
            Root::Rsdt(address) => u64::from(address),
            Root::Xsdt(address) => address,
        };
        let mut root_bytes = [0; ROOT_BYTES];
        self.copy_firmware(
            ranges,
            root_address,
            &mut root_bytes[..bnix_acpi::SDT_HEADER_BYTES],
        )?;
        let root_length =
            bnix_acpi::sdt_length(&root_bytes).map_err(|_| "ACPI root length invalid")?;
        if root_length > root_bytes.len() {
            return Err("ACPI root entry budget exceeded");
        }
        self.copy_firmware(ranges, root_address, &mut root_bytes[..root_length])?;
        let root_table =
            Table::parse(&root_bytes[..root_length]).map_err(|_| "ACPI root invalid")?;
        let entries = root_table
            .root_entries(root)
            .map_err(|_| "ACPI root entries invalid")?;
        let mut madt = None;
        for address in entries {
            let mut header = [0; bnix_acpi::SDT_HEADER_BYTES];
            self.copy_firmware(ranges, address, &mut header)?;
            if &header[..4] == b"APIC" {
                let length = bnix_acpi::sdt_length(&header).map_err(|_| "MADT length invalid")?;
                if length > MAX_MADT_BYTES || madt.replace((address, length)).is_some() {
                    return Err("duplicate or oversized MADT");
                }
            }
        }
        let (address, length) = madt.ok_or("MADT absent")?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(length)
            .map_err(|_| "MADT snapshot allocation failed")?;
        bytes.resize(length, 0);
        self.copy_firmware(ranges, address, &mut bytes)?;
        let table = Table::parse(&bytes).map_err(|_| "MADT checksum invalid")?;
        let madt = Madt::parse(table).map_err(|_| "MADT records invalid")?;
        let local_apic = madt.local_apic_address();
        if local_apic == 0
            || local_apic >= self.physical_limit
            || !local_apic.is_multiple_of(FRAME_BYTES)
        {
            return Err("MADT local APIC extent invalid");
        }
        let mut seen = [false; boot::mp::MAX_CPUS];
        let mut io_apics = 0_usize;
        for record in madt.records() {
            match record {
                InterruptController::LocalApic { id, flags, .. }
                | InterruptController::LocalX2Apic { id, flags, .. }
                    if flags & 1 != 0 =>
                {
                    let slot = mp
                        .cpus()
                        .iter()
                        .position(|&cpu| cpu == id)
                        .ok_or("MADT CPU not in Limine set")?;
                    if core::mem::replace(&mut seen[slot], true) {
                        return Err("duplicate MADT CPU");
                    }
                }
                InterruptController::IoApic { address, .. } => {
                    if address == 0
                        || !u64::from(address).is_multiple_of(FRAME_BYTES)
                        || u64::from(address) >= self.physical_limit
                    {
                        return Err("MADT I/O APIC extent invalid");
                    }
                    io_apics += 1;
                }
                _ => {}
            }
        }
        if seen[..mp.cpus().len()].contains(&false) || io_apics == 0 {
            return Err("MADT does not enumerate Limine CPUs and I/O APIC");
        }
        arch::serial::line(format_args!(
            "BNIX_ACPI_MADT cpus={} ioapics={io_apics} lapic={local_apic:#x} pic={} ro=1 nx=1 denied=2 routes=unchanged",
            mp.cpus().len(),
            u8::from(madt.has_legacy_pic())
        ));
        if let Err(error) = self.observe_local_apic(madt, mp) {
            arch::serial::line(format_args!("BNIX_LAPIC_AUTHORITY_UNAVAILABLE {error}"));
        }
        Ok(())
    }

    fn observe_local_apic(&self, madt: Madt<'_>, mp: &boot::mp::Boot) -> Result<(), &'static str> {
        let physical = arch::local_apic::mapped_physical();
        if physical == 0 || physical != madt.local_apic_address() {
            return Err("MADT and hardware xAPIC mapping disagree");
        }
        if arch::paging::root() != self.root || !arch::paging::interrupts_disabled() {
            return Err("xAPIC observation requires the final masked BSP root");
        }
        self.verify_uc_mmio_page(arch::local_apic::VIRTUAL_PAGE, physical)
            .map_err(|_| "xAPIC mapping protection or alias changed")?;
        // SAFETY: The live snapshot established the exact Limine CPU set,
        // and the permanently mapped hardware page just passed leaf and
        // no-alias readback under the final root. Publication independently
        // revalidates strict MADT routing syntax and local CPU agreement.
        let observed = unsafe { arch::local_apic::publish_observation(madt, mp) }?;
        arch::serial::line(format_args!(
            "BNIX_LAPIC_AUTHORITY cpus={} base={:#x} mapped=1 uc=1 nx=1 supervisor=1 alias=0 madt=1 cpu_agreement={} routes=unchanged",
            observed.cpus, observed.physical, observed.cpus
        ));
        Ok(())
    }
}
