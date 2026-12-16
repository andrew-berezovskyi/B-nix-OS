//! Single-BSP user entry and return to the owning kernel call.

use core::arch::{asm, global_asm};
#[cfg(feature = "vm-test")]
use core::mem::size_of;
use core::ptr::addr_of;

global_asm!(include_str!("user.S"), vm_gate = const cfg!(feature = "vm-test") as u8);

pub(crate) const USER_CS: u64 = 0x23;
pub(crate) const USER_SS: u64 = 0x1b;

#[repr(C)]
#[cfg(feature = "vm-test")]
pub(crate) struct Frame {
    pub(crate) ip: u64,
    cs: u64,
    flags: u64,
    pub(crate) sp: u64,
    ss: u64,
}

unsafe extern "C" {
    #[cfg(feature = "vm-test")]
    pub(crate) fn bnix_user_gate();
    pub(crate) fn bnix_enter_user(entry: u64, stack: u64, argument: u64);
    pub(crate) fn bnix_resume_user_host() -> !;
    static bnix_rsp0_stack: u8;
    static bnix_rsp0_stack_top: u8;
}

pub(crate) fn on_rsp0(address: usize, bytes: usize) -> bool {
    let start = addr_of!(bnix_rsp0_stack).addr();
    let end = addr_of!(bnix_rsp0_stack_top).addr();
    address >= start && address.checked_add(bytes).is_some_and(|last| last <= end)
}

#[unsafe(no_mangle)]
#[cfg(feature = "vm-test")]
extern "C" fn bnix_user_gate_dispatch(frame: *const Frame, request: u64) -> u64 {
    super::paging::clear_user_access();
    assert!(frame.is_aligned() && on_rsp0(frame.addr(), size_of::<Frame>()));
    // SAFETY: The gate supplies the aligned, five-word CPU frame on the
    // kernel's RSP0 stack. This borrow ends before assembly consumes the frame.
    let frame = unsafe { &*frame };
    assert_eq!((frame.cs, frame.ss), (USER_CS, USER_SS));
    assert_eq!(frame.flags & 0x3200, 0); // IF and IOPL stay clear in the probe.
    crate::memory::paging::user_probe::handle_gate(frame, request)
}

/// Establish the single-BSP legacy user context policy before any CPL3 entry.
/// The kernel, including interrupt handlers, has no FP/SIMD or FS/GS-relative code.
pub(crate) fn init_extended_state(fsgsbase: bool) {
    const CR0_EM_TS: u64 = (1 << 2) | (1 << 3);
    const CR0_MP_NE: u64 = (1 << 1) | (1 << 5);
    const CR4_OSFXSR_XMMEXCPT: u64 = (1 << 9) | (1 << 10);
    const CR4_FSGSBASE: u64 = 1 << 16;
    const CR4_OSXSAVE: u64 = 1 << 18;
    const EFER: u32 = 0xc000_0080;
    const EFER_FFXSR: u32 = 1 << 14;
    // SAFETY: Boot calls once on the BSP at CPL0 before entering Ring 3.
    // CPUID verified the legacy FP features and gates FSGSBASE. Disable
    // XSAVE/AVX and AMD fast FXSAVE so CPL0 saves all legacy XMM registers.
    // Preserve unrelated control bits, including the already installed paging policy.
    unsafe {
        let mut cr0: u64;
        let mut cr4: u64;
        asm!("mov {}, cr0", out(reg) cr0, options(nomem, nostack, preserves_flags));
        asm!("mov {}, cr4", out(reg) cr4, options(nomem, nostack, preserves_flags));
        cr0 = (cr0 & !CR0_EM_TS) | CR0_MP_NE;
        cr4 = (cr4 & !(CR4_FSGSBASE | CR4_OSXSAVE)) | CR4_OSFXSR_XMMEXCPT;
        if fsgsbase {
            cr4 |= CR4_FSGSBASE;
        }
        asm!("mov cr0, {}", in(reg) cr0, options(nostack, preserves_flags));
        asm!("mov cr4, {}", in(reg) cr4, options(nostack, preserves_flags));
        // The bootloader selectors belong to its old GDT. Install owned null
        // selectors and explicitly clear the hidden bases before saving them.
        asm!("mov fs, ax", "mov gs, ax", in("ax") 0_u16,
            options(nomem, nostack, preserves_flags));
        for index in [0xc000_0100_u32, 0xc000_0101] {
            asm!("wrmsr", in("ecx") index, in("eax") 0_u32, in("edx") 0_u32,
                options(nostack, preserves_flags));
        }
        let low: u32;
        let high: u32;
        asm!("rdmsr", in("ecx") EFER, out("eax") low, out("edx") high, options(nomem, nostack, preserves_flags));
        if low & EFER_FFXSR != 0 {
            asm!("wrmsr", in("ecx") EFER, in("eax") low & !EFER_FFXSR, in("edx") high, options(nostack, preserves_flags));
        }
    }
}
