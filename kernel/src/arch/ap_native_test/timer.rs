//! Real AP-local preemption through the existing ordinary continuation.

use core::mem::size_of;
use core::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use super::{REQUEST, TIMER_ENABLED, apic, mp, paging, syscall, user};
use crate::{
    memory::paging::{Error, space::AddressSpace},
    process::{Outcome, ap_native_scheduler},
};

const IDLE: u8 = 0;
const ARMED: u8 = 1;
const DELIVERED: u8 = 2;
const SLICES: u64 = 2;
const SENTINEL: u64 = 0x1357_9bdf;
const FX_SENTINEL: u64 = 0x2468_ace0;
static STATE: AtomicU8 = AtomicU8::new(IDLE);
static TICKS: AtomicU64 = AtomicU64::new(0);
static FAILURE: AtomicU8 = AtomicU8::new(0);
static DEBUG_IP: AtomicU64 = AtomicU64::new(0);
static DEBUG_SP: AtomicU64 = AtomicU64::new(0);
static DEBUG_RAX: AtomicU64 = AtomicU64::new(0);
static DEBUG_PROGRESS: AtomicU64 = AtomicU64::new(0);
static DEBUG_R15: AtomicU64 = AtomicU64::new(0);
static DEBUG_FRAME: AtomicU64 = AtomicU64::new(0);
static DEBUG_FLAGS: AtomicU64 = AtomicU64::new(0);
static DEBUG_R12: AtomicU64 = AtomicU64::new(0);

pub(super) fn failure() -> impl core::fmt::Debug {
    (
        FAILURE.load(Ordering::Acquire),
        STATE.load(Ordering::Acquire),
        TICKS.load(Ordering::Acquire),
        DEBUG_IP.load(Ordering::Relaxed),
        DEBUG_SP.load(Ordering::Relaxed),
        DEBUG_RAX.load(Ordering::Relaxed),
        DEBUG_PROGRESS.load(Ordering::Relaxed),
        DEBUG_R15.load(Ordering::Relaxed),
        DEBUG_FRAME.load(Ordering::Relaxed),
        DEBUG_FLAGS.load(Ordering::Relaxed),
        DEBUG_R12.load(Ordering::Relaxed),
    )
}

pub(super) fn ticks() -> u64 {
    TICKS.load(Ordering::Acquire)
}

/// The caller holds the ordinary AP entry scope and immutable address-space
/// loan. The continuation remains on its local guarded supervisor stack.
pub(super) fn run(
    space: &AddressSpace<'_>,
    entry: u64,
    stack: u64,
    kernel_root: u64,
    lapic: u32,
) -> Result<Outcome, Error> {
    let device = apic::local_ap(lapic).map_err(Error::Control)?;
    let mut continuation = user::UserContinuation::new(entry, stack);
    let mut progress = 0;
    for expected in 1..=SLICES {
        let before = if expected == 1 { IDLE } else { DELIVERED };
        if paging::root() != kernel_root
            || !paging::interrupts_disabled()
            || !syscall::ap_entry_idle()
            || TICKS.load(Ordering::Acquire) != expected - 1
            || STATE
                .compare_exchange(before, ARMED, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            return Err(Error::Control(
                "ordinary AP timer scope lost its continuation owner",
            ));
        }
        device.arm_elf_timer();
        if !device.elf_timer_armed() {
            device.mask_elf_timer();
            return Err(Error::Control("ordinary AP timer did not arm"));
        }
        let result = ap_native_scheduler::run(space, &mut continuation);
        device.mask_elf_timer();
        if result?.is_some()
            || !device.elf_timer_masked()
            || STATE.load(Ordering::Acquire) != DELIVERED
            || TICKS.load(Ordering::Acquire) != expected
            || paging::root() != kernel_root
            || !paging::interrupts_disabled()
            || !syscall::ap_entry_idle()
        {
            return Err(Error::Control(
                "ordinary AP timer did not return a detached continuation",
            ));
        }
        let (sentinel, next_progress, count, tls) = continuation.native_timer_probe_state();
        let (ip, sp) = continuation.ip_sp();
        if sentinel != SENTINEL
            || next_progress <= progress
            || count != expected - 1
            || tls != REQUEST.tls.load(Ordering::Acquire) as u64
            || sp != stack
            || !(entry..entry + 512).contains(&ip)
        {
            return Err(Error::Control(
                "ordinary AP timer continuation witness changed",
            ));
        }
        progress = next_progress;
        continuation.set_syscall_result(expected as i64);
    }
    // The fixed linked probe now runs its bounded register/TLS checks and
    // terminal exit. No third one-shot is programmed.
    let outcome = ap_native_scheduler::run(space, &mut continuation)?
        .ok_or(Error::Control("ordinary AP timer probe did not exit"))?;
    if outcome != Outcome::Exited(31)
        || TICKS.load(Ordering::Acquire) != SLICES
        || !device.elf_timer_masked()
        || paging::root() != kernel_root
        || !paging::interrupts_disabled()
        || !syscall::ap_entry_idle()
    {
        return Err(Error::Control(
            "ordinary AP timer probe lost terminal register witness",
        ));
    }
    Ok(outcome)
}

#[repr(C)]
struct HardwareFrame {
    registers: [u64; 15],
    ip: u64,
    cs: u64,
    flags: u64,
    sp: u64,
    ss: u64,
}
const _: () = assert!(size_of::<HardwareFrame>() == 20 * size_of::<u64>());

#[unsafe(no_mangle)]
extern "C" fn bnix_ap_native_timer_irq(frame: *const HardwareFrame) -> bool {
    FAILURE.store(1, Ordering::Release);
    if !TIMER_ENABLED || !paging::interrupts_disabled() {
        return false;
    }
    let slot = REQUEST.target.load(Ordering::Acquire);
    let lapic = REQUEST.lapic.load(Ordering::Relaxed);
    let root = REQUEST.root.load(Ordering::Relaxed);
    let delivered = TICKS.load(Ordering::Relaxed);
    DEBUG_FRAME.store(frame.addr() as u64, Ordering::Relaxed);
    FAILURE.store(2, Ordering::Release);
    if !mp::registered_ap(slot, lapic)
        || syscall::ap_native_slot().map(mp::NativeCpuSlot::index) != Some(slot)
        || paging::root() != root
        || REQUEST.acknowledged.load(Ordering::Acquire) != 0
        || REQUEST.space.load(Ordering::Acquire).is_null()
        || delivered >= SLICES
        || STATE.load(Ordering::Acquire) != ARMED
        || !ap_native_scheduler::current_preemptible()
        || !syscall::ap_exception_frame(frame.addr(), size_of::<HardwareFrame>())
    {
        return false;
    }
    // SAFETY: The active ordinary AP owner and complete aligned GPR/hardware
    // frame were verified in this registered AP's actual TSS RSP0 stack.
    let frame = unsafe { &*frame };
    DEBUG_IP.store(frame.ip, Ordering::Relaxed);
    DEBUG_SP.store(frame.sp, Ordering::Relaxed);
    DEBUG_RAX.store(frame.registers[14], Ordering::Relaxed);
    DEBUG_PROGRESS.store(frame.registers[1], Ordering::Relaxed);
    DEBUG_R15.store(frame.registers[0], Ordering::Relaxed);
    DEBUG_FLAGS.store(frame.flags, Ordering::Relaxed);
    DEBUG_R12.store(frame.registers[3], Ordering::Relaxed);
    FAILURE.store(3, Ordering::Release);
    let entry = REQUEST.entry.load(Ordering::Relaxed);
    let frame_valid = frame.cs == user::USER_CS
        && frame.ss == user::USER_SS
        && frame.flags & ((1 << 9) | (3 << 12)) == 1 << 9
        && frame.sp == REQUEST.stack.load(Ordering::Relaxed)
        && (entry..entry + 512).contains(&frame.ip)
        && frame.registers[3] == SENTINEL
        && frame.registers[2] == FX_SENTINEL
        && frame.registers[1] != 0
        && frame.registers[14] == delivered
        && frame.registers[0] == REQUEST.tls.load(Ordering::Relaxed) as u64;
    let Ok(device) = apic::local_ap(lapic) else {
        return false;
    };
    device.mask_elf_timer();
    let acknowledged = device.acknowledge_elf_timer();
    if !frame_valid || !device.elf_timer_masked() || !acknowledged {
        FAILURE.store(
            if !frame_valid {
                4
            } else if !device.elf_timer_masked() {
                5
            } else {
                6
            },
            Ordering::Release,
        );
        return false;
    }
    FAILURE.store(7, Ordering::Release);
    if TICKS
        .compare_exchange(
            delivered,
            delivered + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        )
        .is_err()
    {
        return false;
    }
    STATE
        .compare_exchange(ARMED, DELIVERED, Ordering::Release, Ordering::Relaxed)
        .is_ok()
}
