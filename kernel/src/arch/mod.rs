//! Bootstrap x86-64 HAL. The BSP owns devices and scheduling.

use core::arch::asm;

#[cfg(feature = "vm-test")]
pub(crate) mod ap_native_test;
#[cfg(feature = "vm-test")]
mod ap_owner;
#[cfg(feature = "vm-test")]
pub(crate) mod ap_ring3;
#[cfg(feature = "vm-test")]
pub(crate) mod ap_syscall;
#[cfg(feature = "vm-test")]
pub(crate) mod ap_wake;
#[cfg(feature = "vm-test")]
pub(crate) mod apic;
pub mod cpu;
pub mod exceptions;
#[cfg(any(feature = "vm-test", feature = "storage-write-service"))]
pub(crate) mod flush_clock;
#[cfg(any(feature = "vm-test", not(feature = "storage-service")))]
pub(crate) mod irq_lock;
pub(crate) mod local_apic;
#[cfg(not(feature = "vm-test"))]
mod local_apic_timer;
pub(crate) mod mp;
pub mod paging;
pub mod serial;
#[cfg(feature = "vm-test")]
pub(crate) mod smp_alloc_test;
#[cfg(feature = "vm-test")]
pub(crate) mod smp_ipc_test;
#[cfg(feature = "vm-test")]
pub(crate) mod smp_lock_test;
pub(crate) mod syscall;
mod syscall_entry;
pub mod timer;
#[cfg(feature = "vm-test")]
pub(crate) mod tlb_shootdown;
pub(crate) mod user;

fn out8(port: u16, value: u8) {
    // SAFETY: Private HAL callers use known I/O port assignments at CPL0.
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags))
    };
}

fn in8(port: u16) -> u8 {
    let value;
    // SAFETY: Private HAL callers use known I/O port assignments at CPL0.
    unsafe {
        asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack, preserves_flags))
    };
    value
}

pub fn disable_interrupts() {
    // SAFETY: Executing at CPL0 on the current processor.
    unsafe { asm!("cli", options(nostack)) };
}

pub fn halt() -> ! {
    disable_interrupts();
    loop {
        // SAFETY: CPL0 with interrupts disabled. Hardware NMIs may wake the CPU.
        unsafe { asm!("hlt", options(nomem, nostack)) };
    }
}

pub fn finish(_passed: bool) -> ! {
    #[cfg(feature = "vm-test")]
    {
        let code: u32 = if _passed { 0x10 } else { 0x11 };
        // SAFETY: VM-test builds run with the QEMU debug-exit device assigned to this port.
        unsafe {
            asm!("out dx, eax", in("dx") 0xf4_u16, in("eax") code, options(nomem, nostack, preserves_flags))
        };
    }
    halt()
}
