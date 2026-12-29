//! Bootstrap-owned PIT and PIC for early timer checks and native scheduling.

use core::arch::asm;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::{disable_interrupts, out8};

#[unsafe(no_mangle)]
static BNIX_PIT_TICKS: AtomicU64 = AtomicU64::new(0);
static PIT_READY: AtomicBool = AtomicBool::new(false);
static PIT_OWNED: AtomicBool = AtomicBool::new(false);

fn pic(port: u16, value: u8) {
    out8(port, value);
    out8(0x80, 0); // I/O delay between controller writes.
}

pub fn probe() -> Result<u64, &'static str> {
    if super::mp::native_bsp_slot().is_none() || PIT_READY.load(Ordering::Acquire) {
        return Err("PIT setup requires the registered BSP before scheduler use");
    }
    disable_interrupts();
    pic(0x20, 0x11);
    pic(0xa0, 0x11);
    pic(0x21, 0x20);
    pic(0xa1, 0x28);
    pic(0x21, 4);
    pic(0xa1, 2);
    pic(0x21, 1);
    pic(0xa1, 1);
    pic(0x21, 0xff);
    pic(0xa1, 0xff);

    let divisor = 11_932_u16.to_le_bytes(); // Approximately 100 Hz.
    out8(0x43, 0x34); // Channel 0, low/high bytes, mode 2, binary.
    out8(0x40, divisor[0]);
    out8(0x40, divisor[1]);
    BNIX_PIT_TICKS.store(0, Ordering::Relaxed);
    pic(0x21, 0xfe); // Only IRQ0 has an enabled external interrupt gate.

    // SAFETY: GDT/TSS/IDT are live, both PIC masks are set, and IRQ0 has a gate.
    unsafe { asm!("sti", options(nostack)) };
    for _ in 0..2_000_000 {
        if BNIX_PIT_TICKS.load(Ordering::Relaxed) >= 2 {
            break;
        }
        core::hint::spin_loop();
    }
    disable_interrupts();
    pic(0x21, 0xff);
    let ticks = BNIX_PIT_TICKS.load(Ordering::Relaxed);
    if ticks < 2 {
        return Err("PIT did not deliver two interrupts");
    }
    PIT_READY.store(true, Ordering::Release);
    Ok(ticks)
}

pub(crate) fn scheduled_ticks() -> u64 {
    BNIX_PIT_TICKS.load(Ordering::Relaxed)
}

/// The legacy PIC is global. Only the verified bootstrap processor may
/// change its IRQ0 mask or idle on this source. Secondary processors need
/// their own local interrupt source, even when they share the tick count.
#[must_use]
pub(crate) struct PreemptionTimer {
    owner: super::mp::NativeCpuSlot,
    _local: core::marker::PhantomData<*const ()>,
}

impl PreemptionTimer {
    fn require_owner(&self) {
        assert!(super::paging::interrupts_disabled());
        assert_eq!(super::mp::native_bsp_slot(), Some(self.owner));
        assert!(PIT_OWNED.load(Ordering::Acquire));
    }

    pub(crate) fn ticks(&self) -> u64 {
        scheduled_ticks()
    }

    /// Sleep while the ready queue is empty. The caller owns scheduling state
    /// and checks that queue with interrupts masked before invoking this.
    pub(crate) fn idle_until_tick(&self) -> u64 {
        self.require_owner();
        let before = self.ticks();
        loop {
            // SAFETY: This BSP timer owner has initialized the IDT/PIC and
            // unmasked IRQ0 only. STI defers recognition until HLT, so an
            // already pending timer is serviced without missing wakeup.
            // CLI restores masked IRQs before examining scheduler state.
            unsafe { asm!("sti", "hlt", "cli") };
            let now = self.ticks();
            if now != before {
                return now;
            }
        }
    }

    /// Arm IRQ0 while the BSP remains masked. User slices and idle sleep control IF.
    pub(crate) fn unmask() -> Self {
        assert!(super::paging::interrupts_disabled());
        let owner = super::mp::native_bsp_slot().expect("IRQ0 requires the registered BSP");
        assert!(PIT_READY.load(Ordering::Acquire));
        assert!(!PIT_OWNED.swap(true, Ordering::AcqRel));
        let divisor = 2386_u16.to_le_bytes(); // Approximately 500 Hz.
        out8(0x43, 0x34);
        out8(0x40, divisor[0]);
        out8(0x40, divisor[1]);
        pic(0x21, 0xfe);
        Self {
            owner,
            _local: core::marker::PhantomData,
        }
    }
}

impl Drop for PreemptionTimer {
    fn drop(&mut self) {
        self.require_owner();
        pic(0x21, 0xff);
        PIT_OWNED.store(false, Ordering::Release);
    }
}

#[cfg(feature = "vm-test")]
#[unsafe(no_mangle)]
static BNIX_NESTED_IRQ_ARMED: AtomicBool = AtomicBool::new(false);
#[cfg(feature = "vm-test")]
#[unsafe(no_mangle)]
static BNIX_NESTED_IRQ_COUNT: AtomicU64 = AtomicU64::new(0);
#[cfg(feature = "vm-test")]
#[unsafe(no_mangle)]
static BNIX_NESTED_IRQ_FRAME: AtomicU64 = AtomicU64::new(0);
#[cfg(feature = "vm-test")]
#[unsafe(no_mangle)]
static BNIX_NESTED_IRQ_CS: AtomicU64 = AtomicU64::new(0);

#[cfg(feature = "vm-test")]
pub(crate) fn test_nested_syscall_tick(syscall_frame: usize) {
    use super::{paging, user};

    fn flags() -> u64 {
        let value: u64;
        // SAFETY: Read the live flags on this kernel-owned RSP0 stack.
        unsafe { asm!("pushfq", "pop {}", out(reg) value, options(preserves_flags)) };
        value
    }

    const IF_AC: u64 = (1 << 9) | (1 << 18);
    assert!(PIT_OWNED.load(Ordering::Acquire));
    assert!(user::on_rsp0(syscall_frame, 20 * size_of::<u64>()));
    assert_eq!(flags() & IF_AC, 0);
    let root = paging::root();
    let before = scheduled_ticks();
    let recorded = BNIX_NESTED_IRQ_COUNT.load(Ordering::Acquire);
    assert!(!BNIX_NESTED_IRQ_ARMED.swap(true, Ordering::AcqRel));
    // SAFETY: The focused guest exclusively owns and has armed PIC IRQ0.
    // Its installed CPL0 handler only records the frame, counts and
    // acknowledges the IRQ. No user pointer is accessed while IF is set.
    // Interrupt shadow closes the HLT race. CLI masks IRQs on resumption.
    unsafe { asm!("sti", "hlt", "cli") };
    BNIX_NESTED_IRQ_ARMED.store(false, Ordering::Release);
    assert_eq!(scheduled_ticks() - before, 1);
    assert_eq!(BNIX_NESTED_IRQ_COUNT.load(Ordering::Acquire) - recorded, 1);
    assert_eq!(BNIX_NESTED_IRQ_CS.load(Ordering::Acquire), 0x08);
    let nested = BNIX_NESTED_IRQ_FRAME.load(Ordering::Acquire) as usize;
    // Long mode pushes SS and RSP even for an interrupt at the same CPL.
    const IRQ_FRAME_BYTES: usize = 5 * size_of::<u64>();
    assert!(user::on_rsp0(nested, IRQ_FRAME_BYTES));
    assert!(nested + IRQ_FRAME_BYTES <= syscall_frame);
    assert_eq!(paging::root(), root);
    assert_eq!(flags() & IF_AC, 0);
}
