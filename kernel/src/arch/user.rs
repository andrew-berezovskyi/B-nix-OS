//! Single-BSP user entry and return to the owning kernel call.

use core::arch::{asm, global_asm};
#[cfg(feature = "vm-test")]
use core::mem::size_of;
use core::ptr::addr_of;

global_asm!(
    include_str!("user.S"),
    vm_gate = const cfg!(feature = "vm-test") as u8,
    host_sp = const super::syscall_entry::SUPERVISOR_SP,
    scheduled_frame = const super::syscall_entry::SCHEDULED_FRAME,
    scheduled_extended = const super::syscall_entry::SCHEDULED_EXTENDED,
);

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
    #[cfg(feature = "vm-test")]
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

mod legacy_policy;
use legacy_policy::Controls;

const EFER: u32 = 0xc000_0080;
const TLS_BASES: [u32; 2] = [0xc000_0100, 0xc000_0101];

fn read_controls() -> Controls {
    let cr0: u64;
    let cr4: u64;
    // SAFETY: CPL0 reads the local control registers without changing them.
    unsafe {
        asm!("mov {}, cr0", out(reg) cr0, options(nomem, nostack, preserves_flags));
        asm!("mov {}, cr4", out(reg) cr4, options(nomem, nostack, preserves_flags));
    }
    Controls {
        cr0,
        cr4,
        efer: read_msr(EFER),
    }
}

fn read_msr(index: u32) -> u64 {
    let low: u32;
    let high: u32;
    // SAFETY: These private callers read only EFER and the architectural
    // FS/GS base registers on the initialized x86-64 CPU at CPL0.
    unsafe {
        asm!("rdmsr", in("ecx") index, out("eax") low, out("edx") high, options(nomem, nostack, preserves_flags));
    }
    u64::from(high) << 32 | u64::from(low)
}

/// Establish the same legacy save format on this CPU before its first entry.
/// The kernel, including interrupt handlers, has no FP/SIMD or FS/GS-relative code.
pub(crate) fn init_extended_state(fsgsbase: bool) {
    install_extended_state(fsgsbase);
    #[cfg(not(feature = "vm-test"))]
    assert!(
        idle_extended_state(fsgsbase),
        "BSP legacy context policy readback failed"
    );
}

/// CPU registration initializes the ordinary AP before installing its dormant
/// alternate GS scratch. This does not install a user gate or enable a syscall.
#[cfg(not(feature = "vm-test"))]
pub(super) fn init_parked_state(policy: bool, local_fsgsbase: bool) -> bool {
    if !super::paging::interrupts_disabled() || !legacy_policy::compatible(policy, local_fsgsbase) {
        return false;
    }
    install_extended_state(policy);
    idle_extended_state(policy)
}

fn install_extended_state(fsgsbase: bool) {
    let previous = read_controls();
    let target = previous.legacy(fsgsbase);
    // SAFETY: The local boot owner at CPL0 verified legacy FP support and
    // gates FSGSBASE. Only the owned control bits change. Null selectors and
    // hidden user bases are installed before any task can save them. The
    // privileged alternate GS base remains owned by the entry registrar.
    unsafe {
        asm!("mov cr0, {}", in(reg) target.cr0, options(nostack, preserves_flags));
        asm!("mov cr4, {}", in(reg) target.cr4, options(nostack, preserves_flags));
        asm!("mov fs, ax", "mov gs, ax", in("ax") 0_u16,
            options(nomem, nostack, preserves_flags));
        for index in TLS_BASES {
            asm!("wrmsr", in("ecx") index, in("eax") 0_u32, in("edx") 0_u32,
                options(nostack, preserves_flags));
        }
        if target.efer != previous.efer {
            // AMD fast FXSAVE must be clear so CPL0 saves every legacy XMM register.
            asm!("wrmsr", in("ecx") EFER, in("eax") target.efer as u32,
                in("edx") (target.efer >> 32) as u32, options(nostack, preserves_flags));
        }
    }
}

#[cfg(not(feature = "vm-test"))]
pub(super) fn idle_extended_state(fsgsbase: bool) -> bool {
    let fs: u16;
    let gs: u16;
    // SAFETY: Reading the local selectors neither loads a new selector nor
    // touches the CPU-private alternate GS scratch used by SWAPGS.
    unsafe {
        asm!("mov {0:x}, fs", "mov {1:x}, gs", out(reg) fs, out(reg) gs,
            options(nomem, nostack, preserves_flags));
    }
    super::paging::interrupts_disabled()
        && read_controls().parked(fsgsbase, [fs, gs], TLS_BASES.map(read_msr))
}

#[repr(C, align(16))]
pub(crate) struct UserContinuation {
    frame: [u64; 20],
    extended: Extended,
}

#[repr(C, align(16))]
struct Extended {
    fx: [u8; 512],
    fs_base: u64,
    gs_base: u64,
    fs: u16,
    gs: u16,
}

const _: () = {
    assert!(core::mem::offset_of!(Extended, fs_base) == 512);
    assert!(core::mem::offset_of!(Extended, gs_base) == 520);
    assert!(core::mem::offset_of!(Extended, fs) == 528);
    assert!(core::mem::offset_of!(Extended, gs) == 530);
};

impl UserContinuation {
    pub(crate) fn new(entry: u64, stack: u64) -> Self {
        let mut frame = [0; 20];
        frame[15..].copy_from_slice(&[entry, USER_CS, 0x202, stack, USER_SS]);
        let mut fx = [0; 512];
        fx[0..2].copy_from_slice(&0x037f_u16.to_le_bytes());
        fx[24..28].copy_from_slice(&0x1f80_u32.to_le_bytes());
        Self {
            frame,
            extended: Extended {
                fx,
                fs_base: 0,
                gs_base: 0,
                fs: 0,
                gs: 0,
            },
        }
    }

    pub(crate) fn set_syscall_result(&mut self, result: i64) {
        // The architectural frame stores RAX immediately before the five
        // IRET words. Only a blocked syscall owner sets this result.
        self.frame[14] = result as u64;
    }

    #[cfg(feature = "vm-test")]
    pub(crate) fn timer_probe_registers(&self) -> (u64, u64) {
        (self.frame[3], self.frame[1]) // R12 and R14
    }

    #[cfg(feature = "vm-test")]
    pub(crate) fn complete_timer_probe(&mut self) {
        self.frame[14] = 2; // Ring 3 witness in RAX
    }

    pub(crate) fn ip_sp(&self) -> (u64, u64) {
        (self.frame[15], self.frame[18])
    }

    /// # Safety
    /// IRQs must be disabled and the matching process root active. The IRET
    /// registers must be validated and the IRQ0 handler must own CPL3 ticks.
    pub(crate) unsafe fn run(&mut self) {
        unsafe extern "C" {
            fn bnix_enter_scheduled(frame: *mut u64, extended: *mut Extended);
        }
        // SAFETY: The caller establishes processor ownership and the frame
        // validity. Assembly borrows these stable, kernel-owned objects until
        // a timer preemption, blocking syscall, or terminal outcome.
        unsafe { bnix_enter_scheduled(self.frame.as_mut_ptr(), &raw mut self.extended) };
    }
}
