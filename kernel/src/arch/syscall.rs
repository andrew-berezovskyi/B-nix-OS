//! Native x86-64 SYSCALL entry. The BSP uses IRETQ for every user return.

use core::arch::{asm, global_asm};
use core::mem::size_of;

use super::user;

global_asm!(include_str!("syscall.S"), scheduler = const cfg!(feature = "vm-test") as u8);

const EFER: u32 = 0xc000_0080;
const STAR: u32 = 0xc000_0081;
const LSTAR: u32 = 0xc000_0082;
const FMASK: u32 = 0xc000_0084;
const SYS_ENABLE: u32 = 1;
const USER_FLAGS: u64 = 0x8d5; // CF, PF, AF, ZF, SF, OF.

#[repr(C)]
pub(crate) struct Frame {
    r15: u64,
    r14: u64,
    r13: u64,
    r12: u64,
    r11: u64,
    pub(crate) r10: u64,
    r9: u64,
    r8: u64,
    rbp: u64,
    pub(crate) rdi: u64,
    pub(crate) rsi: u64,
    pub(crate) rdx: u64,
    rcx: u64,
    rbx: u64,
    pub(crate) rax: u64,
    pub(crate) ip: u64,
    cs: u64,
    flags: u64,
    pub(crate) sp: u64,
    ss: u64,
}

const _: () = {
    assert!(size_of::<Frame>() == 20 * size_of::<u64>());
    assert!(core::mem::offset_of!(Frame, rax) == 14 * size_of::<u64>());
    assert!(core::mem::offset_of!(Frame, ip) == 15 * size_of::<u64>());
    assert!(core::mem::offset_of!(Frame, sp) == 18 * size_of::<u64>());
};
impl Frame {
    pub(crate) fn enable_preemptible_return(&mut self) {
        self.flags |= 1 << 9;
    }
}

unsafe extern "C" {
    fn bnix_syscall_entry();
}

fn write_msr(register: u32, value: u64) {
    // SAFETY: This private helper runs at CPL0 with documented syscall MSRs.
    unsafe {
        asm!("wrmsr", in("ecx") register, in("eax") value as u32,
            in("edx") (value >> 32) as u32, options(nostack, preserves_flags));
    }
}

pub fn init() {
    assert!(super::paging::interrupts_disabled());
    let entry = bnix_syscall_entry as *const ();
    // STAR selects kernel CS 0x08 and SS 0x10. IRETQ uses explicit user selectors.
    write_msr(STAR, 0x08_u64 << 32);
    write_msr(LSTAR, entry.addr() as u64);
    // Mask TF, IF, DF, IOPL, NT, RF, and AC before touching any kernel state.
    write_msr(FMASK, 0x0005_7700);
    let low: u32;
    let high: u32;
    // SAFETY: CPUID confirmed SYSCALL in long mode. STAR/LSTAR/FMASK are live.
    unsafe {
        asm!("rdmsr", in("ecx") EFER, out("eax") low, out("edx") high, options(nomem, nostack, preserves_flags))
    };
    write_msr(EFER, (u64::from(high) << 32) | u64::from(low | SYS_ENABLE));
}

#[unsafe(no_mangle)]
extern "C" fn bnix_syscall_dispatch(raw: *mut Frame) -> u64 {
    assert!(raw.is_aligned() && user::on_rsp0(raw.addr(), size_of::<Frame>()));
    // SAFETY: Entry assembly owns the complete aligned frame on the guarded
    // RSP0 stack. The mutable borrow ends before assembly restores it.
    let frame = unsafe { &mut *raw };
    assert_eq!((frame.cs, frame.ss), (user::USER_CS, user::USER_SS));
    frame.flags = (frame.flags & USER_FLAGS) | 2;
    crate::process::dispatch(frame) as u64
}
