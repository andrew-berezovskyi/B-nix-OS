//! Native x86-64 SYSCALL entry. The BSP uses IRETQ for every user return.

use core::arch::{asm, global_asm};
use core::cell::UnsafeCell;
use core::mem::size_of;

use super::{
    syscall_entry::{self, EntryScratch},
    user,
};

global_asm!(
    include_str!("syscall_frame.S"),
    include_str!("syscall.S"),
    user_sp = const syscall_entry::USER_SP,
    rsp0 = const syscall_entry::RSP0,
    self_pointer = const syscall_entry::SELF_POINTER,
    user_cs = const user::USER_CS,
    user_ss = const user::USER_SS,
);

#[repr(transparent)]
struct BspEntry(UnsafeCell<EntryScratch>);

// SAFETY: Initialization requires the verified BSP with IRQs masked. Only
// the same BSP's native entry assembly writes the user RSP after publication.
unsafe impl Sync for BspEntry {}

#[unsafe(export_name = "bnix_bsp_entry_scratch")]
static BSP_ENTRY: BspEntry = BspEntry(UnsafeCell::new(EntryScratch::new(0, 0)));

const EFER: u32 = 0xc000_0080;
const STAR: u32 = 0xc000_0081;
const LSTAR: u32 = 0xc000_0082;
const FMASK: u32 = 0xc000_0084;
const KERNEL_GS_BASE: u32 = 0xc000_0102;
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
    static bnix_rsp0_stack_top: u8;
}

fn write_msr(register: u32, value: u64) {
    // SAFETY: This private helper runs at CPL0 with documented syscall MSRs.
    unsafe {
        asm!("wrmsr", in("ecx") register, in("eax") value as u32,
            in("edx") (value >> 32) as u32, options(nostack, preserves_flags));
    }
}

fn read_msr(register: u32) -> u64 {
    let low: u32;
    let high: u32;
    // SAFETY: This helper runs at CPL0 with documented, supported MSRs.
    unsafe {
        asm!("rdmsr", in("ecx") register, out("eax") low, out("edx") high,
            options(nostack, preserves_flags));
    }
    u64::from(high) << 32 | u64::from(low)
}

pub fn init() {
    assert!(super::paging::interrupts_disabled());
    assert!(super::mp::native_bsp_slot().is_some());
    let rsp0 = core::ptr::addr_of!(bnix_rsp0_stack_top).addr();
    assert!(rsp0.is_multiple_of(16) && user::on_rsp0(rsp0 - 16, 16));
    let scratch = BSP_ENTRY.0.get();
    // SAFETY: The verified BSP owns this immutable-address supervisor
    // storage and its guarded TSS RSP0. Native SYSCALL is not yet enabled.
    // The alternate GS base is a CPU-local MSR inaccessible to Ring 3.
    unsafe {
        scratch.write(EntryScratch::new(rsp0 as u64, scratch.addr() as u64));
    }
    write_msr(KERNEL_GS_BASE, scratch.addr() as u64);
    assert_eq!(read_msr(KERNEL_GS_BASE), scratch.addr() as u64);
    let entry = bnix_syscall_entry as *const ();
    // STAR selects kernel CS 0x08 and SS 0x10. IRETQ uses explicit user selectors.
    write_msr(STAR, 0x08_u64 << 32);
    write_msr(LSTAR, entry.addr() as u64);
    // Mask TF, IF, DF, IOPL, NT, RF, and AC before touching any kernel state.
    write_msr(FMASK, 0x0005_7700);
    // CPUID confirmed SYSCALL in long mode. STAR/LSTAR/FMASK are live.
    write_msr(EFER, read_msr(EFER) | u64::from(SYS_ENABLE));
}

#[unsafe(no_mangle)]
extern "C" fn bnix_syscall_dispatch(raw: *mut Frame, scratch: *const EntryScratch) -> u64 {
    assert!(super::paging::interrupts_disabled());
    assert!(super::mp::native_bsp_slot().is_some());
    assert!(core::ptr::eq(scratch, BSP_ENTRY.0.get()));
    assert!(raw.is_aligned() && user::on_rsp0(raw.addr(), size_of::<Frame>()));
    // SAFETY: Entry assembly owns the complete aligned frame on the guarded
    // RSP0 stack. The mutable borrow ends before assembly restores it.
    let frame = unsafe { &mut *raw };
    assert_eq!((frame.cs, frame.ss), (user::USER_CS, user::USER_SS));
    frame.flags = (frame.flags & USER_FLAGS) | 2;
    crate::process::dispatch(frame) as u64
}
