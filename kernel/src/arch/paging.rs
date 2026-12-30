//! x86-64 control-register operations for the local address space.

use core::arch::asm;
use core::arch::x86_64::{__cpuid, __cpuid_count};

const EFER: u32 = 0xc000_0080;
const NXE: u32 = 1 << 11;
const WP: u64 = 1 << 16;

mod user_policy;
pub(super) use user_policy::Policy;
use user_policy::{PCIDE, PGE};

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

pub(crate) fn strong_uc_pat_slot() -> bool {
    pat_low().is_some_and(|low| low >> 24 == 0)
}

#[cfg(any(feature = "vm-test", feature = "storage-service"))]
pub(crate) fn write_back_pat_slot() -> bool {
    pat_low().is_some_and(|low| low & 0xff == 6)
}

fn pat_low() -> Option<u32> {
    // SAFETY: Long mode provides leaf 1. PAT CPUID support is required before RDMSR.
    const MSR_PAT: u32 = (1 << 5) | (1 << 16);
    if unsafe { __cpuid(1).edx } & MSR_PAT != MSR_PAT {
        return None;
    }
    let low: u32;
    // SAFETY: CPUID confirmed IA32_PAT support and the current CPU runs at CPL0.
    unsafe {
        asm!("rdmsr", in("ecx") 0x277_u32, out("eax") low, out("edx") _, options(nomem, nostack, preserves_flags))
    };
    Some(low)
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
/// The caller owns its CPU and must have maskable interrupts disabled.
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

fn flags() -> u64 {
    let flags: u64;
    // SAFETY: This reads the current flags and restores the stack pointer.
    unsafe { asm!("pushfq", "pop {}", out(reg) flags, options(preserves_flags)) };
    flags
}

pub fn interrupts_disabled() -> bool {
    flags() & (1 << 9) == 0
}

/// Read only CPUID. The BSP can freeze this policy under the loader root
/// before AP launch, without touching CR4 or accessing a user mapping.
pub(super) fn user_capabilities() -> Policy {
    // SAFETY: Long mode supports CPUID. Leaf zero bounds leaf seven.
    let features = unsafe {
        if __cpuid(0).eax >= 7 {
            __cpuid_count(7, 0).ebx
        } else {
            0
        }
    };
    Policy::from_leaf7(features)
}

/// Caller owns the masked local CPU in its final supervisor-only kernel
/// root. Never configure another CPU or relax an inherited protection.
pub(super) fn apply_user_policy(policy: Policy) -> bool {
    if !interrupts_disabled() || !protections_enabled() {
        return false;
    }
    let Some(target) = policy.target(user_capabilities(), read_cr4()) else {
        return false;
    };
    // SAFETY: CPUID on this CPU authorized every requested bit. The bounded
    // change preserves unrelated control fields and the live supervisor root.
    unsafe { asm!("mov cr4, {}", in(reg) target, options(nostack, preserves_flags)) };
    if Policy::active(read_cr4()) != policy {
        return false;
    }
    if policy.smap {
        clear_user_access();
    }
    user_policy_confirmed(policy)
}

pub(super) fn user_policy_confirmed(policy: Policy) -> bool {
    policy.confirms(read_cr4(), flags(), protections_enabled())
}

pub fn enable_user_protections() -> (bool, bool) {
    let policy = user_capabilities();
    assert!(
        apply_user_policy(policy),
        "BSP user protection readback failed"
    );
    (policy.smep, policy.smap)
}

fn read_cr4() -> u64 {
    let value: u64;
    // SAFETY: CPL0 permits reading CR4 without modifying machine state.
    unsafe { asm!("mov {}, cr4", out(reg) value, options(nomem, nostack, preserves_flags)) };
    value
}

/// Only the executing CPU is observed here. The caller must separately
/// establish the masked owner, the actual CR3 switch and root restoration.
#[cfg(not(feature = "vm-test"))]
pub(crate) fn local_root_flush_enabled() -> bool {
    user_policy::flushes_on_root_switch(read_cr4())
}

pub fn clear_user_access() {
    if Policy::active(read_cr4()).smap {
        // SAFETY: Active SMAP implies CLAC is supported. Entry paths call
        // this before handling a frame that may have arrived with AC set.
        unsafe { asm!("clac", options(nostack)) };
    }
}

/// # Safety
/// Both roots must share the live kernel mappings. The bootstrap has disabled
/// PCID and global translations. The caller owns the BSP with IRQs disabled.
pub unsafe fn switch_root(root: u64) {
    // SAFETY: The caller keeps the code, stack, handlers, and root live.
    unsafe { asm!("mov cr3, {}", in(reg) root, options(nostack, preserves_flags)) };
}

/// # Safety
/// Both byte ranges must be valid for the entire copy in the current root,
/// nonoverlapping, and stable with IRQs and preemption disabled. The caller
/// has verified user permissions for the user operand and is at CPL0.
pub unsafe fn copy_user_bytes(dst: *mut u8, src: *const u8, len: usize) {
    if Policy::active(read_cr4()).smap {
        // SAFETY: Active SMAP implies STAC/CLAC support. Keep the override
        // inside one instruction sequence and clear it before returning.
        unsafe {
            asm!(
                "cld", "stac", "rep movsb", "clac",
                inout("rdi") dst => _, inout("rsi") src => _, inout("rcx") len => _,
                options(nostack),
            )
        };
    } else {
        // SAFETY: The caller validated both nonoverlapping byte ranges.
        unsafe { core::ptr::copy_nonoverlapping(src, dst, len) };
    }
}
