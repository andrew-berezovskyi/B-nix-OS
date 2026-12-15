//! x86-64 control-register operations for the BSP address space.

use core::arch::asm;

const EFER: u32 = 0xc000_0080;
const NXE: u32 = 1 << 11;
const WP: u64 = 1 << 16;
const PGE: u64 = 1 << 7;
const PCIDE: u64 = 1 << 17;

pub fn stack_pointer() -> u64 {
    let rsp: u64;
    // SAFETY: Reading RSP does not change machine state.
    unsafe { asm!("mov {}, rsp", out(reg) rsp, options(nomem, nostack, preserves_flags)) };
    rsp
}

pub fn root() -> u64 {
    let value: u64;
    // SAFETY: This bootstrap HAL runs at CPL0.
    unsafe { asm!("mov {}, cr3", out(reg) value, options(nomem, nostack, preserves_flags)) };
    value & !0xfff
}

pub fn protections_enabled() -> bool {
    let cr0: u64;
    let low: u32;
    // SAFETY: EFER exists in long mode and both reads execute at CPL0.
    unsafe {
        asm!("mov {}, cr0", out(reg) cr0, options(nomem, nostack, preserves_flags));
        asm!("rdmsr", in("ecx") EFER, out("eax") low, out("edx") _, options(nomem, nostack, preserves_flags));
    }
    cr0 & WP != 0 && low & NXE != 0
}

/// # Safety
/// The BSP must be the only active CPU, with maskable interrupts disabled.
/// The new four-level root must map the live instruction, stack, descriptors,
/// and fault handlers before CR3 changes. CPUID must have confirmed NX.
pub unsafe fn activate(root: u64) -> Result<(), &'static str> {
    let cr4: u64;
    let cr0: u64;
    let low: u32;
    let high: u32;
    // SAFETY: All operations run at CPL0 with the mappings and features from
    // the function contract. Disabling PGE also flushes Limine's global entries.
    unsafe {
        asm!("mov {}, cr4", out(reg) cr4, options(nomem, nostack, preserves_flags));
        if cr4 & PCIDE != 0 {
            return Err("bootloader left PCID enabled");
        }
        asm!("rdmsr", in("ecx") EFER, out("eax") low, out("edx") high, options(nomem, nostack, preserves_flags));
        asm!("wrmsr", in("ecx") EFER, in("eax") (low | NXE), in("edx") high, options(nostack, preserves_flags));
        asm!("mov {}, cr0", out(reg) cr0, options(nomem, nostack, preserves_flags));
        asm!(
            "mov cr4, {cr4}",
            "mov cr0, {cr0}",
            "mov cr3, {root}",
            cr4 = in(reg) cr4 & !PGE,
            cr0 = in(reg) cr0 | WP,
            root = in(reg) root,
            options(nostack, preserves_flags),
        );
    }
    Ok(())
}

pub fn invalidate(page: u64) {
    // SAFETY: This HAL runs at CPL0. INVLPG takes a canonical virtual address
    // and does not access the target page.
    unsafe { asm!("invlpg [{}]", in(reg) page, options(nostack, preserves_flags)) };
}
