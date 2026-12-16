//! QEMU PC-compatible PIT and PIC for the bootstrap timer smoke probe.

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

#[cfg(feature = "vm-test")]
pub(crate) fn scheduled_ticks() -> u64 {
    BNIX_PIT_TICKS.load(Ordering::Relaxed)
}

pub(crate) struct PreemptionTimer(());

impl PreemptionTimer {
    #[cfg(feature = "vm-test")]
    pub(crate) fn ticks(&self) -> u64 {
        scheduled_ticks()
    }

    /// Sleep while the ready queue is empty. The caller owns scheduling state
    /// and checks that queue with interrupts masked before invoking this.
    #[cfg(feature = "vm-test")]
    pub(crate) fn idle_until_tick(&self) -> u64 {
        assert!(super::paging::interrupts_disabled());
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
        assert!(PIT_READY.load(Ordering::Acquire));
        assert!(!PIT_OWNED.swap(true, Ordering::AcqRel));
        let divisor = 2386_u16.to_le_bytes(); // Approximately 500 Hz.
        out8(0x43, 0x34);
        out8(0x40, divisor[0]);
        out8(0x40, divisor[1]);
        pic(0x21, 0xfe);
        Self(())
    }
}

impl Drop for PreemptionTimer {
    fn drop(&mut self) {
        pic(0x21, 0xff);
        PIT_OWNED.store(false, Ordering::Release);
    }
}
