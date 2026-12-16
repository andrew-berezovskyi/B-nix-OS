//! Disposable VM test for a leaf IRQ lock shared by the BSP and every AP.

use core::arch::asm;
use core::hint::spin_loop;
use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use super::{in8, irq_lock::IrqLock, out8, paging::interrupts_disabled, serial};
use crate::boot::mp::Boot;

pub(crate) const ENABLED: bool = match option_env!("BNIX_SMP_LOCK_TEST") {
    Some(value) => matches!(value.as_bytes(), [b'1']),
    None => false,
};

const ITERATIONS: u64 = 256;
const SPINS: usize = 20_000_000;
const BOOT_SPINS: usize = 250_000_000;
const CONTENDED: u8 = 1;
const COMPLETE: u8 = 2;
const FAILED: u8 = 3;

static ARM: AtomicBool = AtomicBool::new(false);
static RUN: AtomicBool = AtomicBool::new(false);
static STATES: [AtomicU8; u8::MAX as usize] = [const { AtomicU8::new(0) }; u8::MAX as usize];
static STATE: IrqLock<Shared> = IrqLock::new(Shared {
    per_cpu: [0; u8::MAX as usize],
    writes: 0,
    checksum: 0,
});

struct Shared {
    per_cpu: [u16; u8::MAX as usize],
    writes: u64,
    checksum: u64,
}

fn wait_until(limit: usize, mut ready: impl FnMut() -> bool) -> bool {
    for _ in 0..limit {
        if ready() {
            return true;
        }
        spin_loop();
    }
    false
}

pub(crate) fn run_ap(id: u32) {
    let state = &STATES[id as usize];
    let success = interrupts_disabled()
        && wait_until(BOOT_SPINS, || ARM.load(Ordering::Acquire))
        && STATE.try_lock().is_none()
        && interrupts_disabled();
    if !success {
        state.store(FAILED, Ordering::Release);
        return;
    }
    state.store(CONTENDED, Ordering::Release);
    let success = wait_until(SPINS, || RUN.load(Ordering::Acquire)) && write_all(id, true);
    state.store(if success { COMPLETE } else { FAILED }, Ordering::Release);
}

pub(crate) fn run_bsp(boot: &Boot) -> Result<(), &'static str> {
    let ids = boot.cpus();
    if ids.len() < 2 || !interrupts_disabled() {
        return Err("SMP lock requires an AP and masked BSP");
    }
    let (bsp, &id) = (boot.bsp(), &ids[boot.bsp()]);
    let aps = || {
        ids.iter()
            .enumerate()
            .filter_map(|(slot, &id)| (slot != bsp).then_some(id as usize))
    };
    let owner = STATE.try_lock().ok_or("SMP lock already held")?;
    ARM.store(true, Ordering::Release);
    for peer in aps() {
        if !wait_until(SPINS, || STATES[peer].load(Ordering::Acquire) != 0)
            || STATES[peer].load(Ordering::Acquire) != CONTENDED
        {
            return Err("AP did not observe a contended lock with IF clear");
        }
    }
    drop(owner);
    RUN.store(true, Ordering::Release);
    if !write_from_enabled_bsp(id) {
        return Err("BSP lock workload or IF restoration failed");
    }
    for peer in aps() {
        if !wait_until(SPINS, || STATES[peer].load(Ordering::Acquire) != CONTENDED)
            || STATES[peer].load(Ordering::Acquire) != COMPLETE
        {
            return Err("AP lock workload or IF restoration failed");
        }
    }
    let count = ids.len();
    let (writes, checksum) = {
        let data = STATE.try_lock().ok_or("SMP writers still hold lock")?;
        let expected_sum: u64 = ids.iter().map(|&id| ITERATIONS * (u64::from(id) + 1)).sum();
        if ids
            .iter()
            .any(|&id| u64::from(data.per_cpu[id as usize]) != ITERATIONS)
            || data.writes != count as u64 * ITERATIONS
            || data.checksum != expected_sum + count as u64 * ITERATIONS * (ITERATIONS + 1) / 2
        {
            return Err("SMP lock lost a write");
        }
        (data.writes, data.checksum)
    };
    let contention = count - 1;
    serial::line(format_args!(
        "BNIX_SMP_LOCK_OK cpus={count} workers={count} writes={writes} contention={contention} checksum={checksum} if=restored"
    ));
    Ok(())
}

fn write_from_enabled_bsp(id: u32) -> bool {
    let (primary, secondary) = (in8(0x21), in8(0xa1));
    out8(0x21, 0xff);
    out8(0xa1, 0xff);
    // SAFETY: BSP owns the initialized PIC, both IRQ masks are active, and
    // this isolated profile has no enabled LAPIC or IOAPIC interrupt routes.
    unsafe { asm!("sti", "nop") };
    let success = !interrupts_disabled() && write_all(id, false) && !interrupts_disabled();
    super::disable_interrupts();
    out8(0xa1, secondary);
    out8(0x21, primary);
    success && interrupts_disabled()
}

fn write_all(id: u32, initially_disabled: bool) -> bool {
    for ordinal in 1..=ITERATIONS {
        {
            let Some(mut owner) = STATE.lock_bounded(SPINS) else {
                return false;
            };
            if !interrupts_disabled() {
                return false;
            }
            owner.per_cpu[id as usize] += 1;
            owner.writes += 1;
            owner.checksum += u64::from(id) + 1 + ordinal;
        }
        if interrupts_disabled() != initially_disabled {
            return false;
        }
    }
    true
}
