//! Ordinary-image AP-local supervisor timer ownership trial.
//!
//! The BSP's PIC, PIT and native scheduler remain unchanged. This owner can
//! open only a bounded CPL0 interrupt window after live firmware agreement.

use core::arch::global_asm;
use core::mem::size_of;
use core::ptr::{addr_of, read_volatile, with_exposed_provenance_mut, write_volatile};
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

mod receipt;
use super::{local_apic, mp, paging};
use crate::boot::mp::MAX_CPUS;
pub(super) use receipt::Pulse;
use receipt::Receipt;

pub(super) const VECTOR: u8 = 0xf2;
pub(super) const WAKE_VECTOR: u8 = 0xf3;
pub(super) const SPURIOUS: u8 = 0xff;
const MASKED: u32 = 1 << 16;
const SOFTWARE_ENABLE: u32 = 1 << 8;
const ID: usize = 0x20;
const VERSION: usize = 0x30;
const TPR: usize = 0x80;
const EOI: usize = 0xb0;
const SVR: usize = 0xf0;
const ISR: usize = 0x100;
const IRR: usize = 0x200;
const TIMER: usize = 0x320;
const INITIAL: usize = 0x380;
const CURRENT: usize = 0x390;
const DIVIDE: usize = 0x3e0;
const LVTS: [usize; 7] = [TIMER, 0x330, 0x340, 0x350, 0x360, 0x370, 0x2f0];
const POLLS: usize = 20_000_000;

impl Pulse {
    fn generation(self) -> u64 {
        match self {
            Self::Boot => mp::TIMER_CONTROL,
            Self::Rearm => mp::PARKED_HANDOFF,
            Self::Wake => mp::DIRECTED_WAKE,
        }
    }

    fn vector(self) -> u8 {
        match self {
            Self::Boot | Self::Rearm => VECTOR,
            Self::Wake => WAKE_VECTOR,
        }
    }
}

global_asm!(include_str!("local_apic_timer.S"));

unsafe extern "C" {
    fn bnix_ap_boot_timer_window();
    pub(super) fn bnix_ap_boot_timer_gate();
    pub(super) fn bnix_ap_boot_timer_spurious();
    static bnix_ap_boot_timer_resume: u8;
}

struct Slot {
    receipt: Receipt,
    lapic: AtomicU32,
    root: AtomicU64,
    stack_top: AtomicU64,
    stack_bytes: AtomicU64,
}

impl Slot {
    const fn new() -> Self {
        Self {
            receipt: Receipt::new(),
            lapic: AtomicU32::new(u32::MAX),
            root: AtomicU64::new(0),
            stack_top: AtomicU64::new(0),
            stack_bytes: AtomicU64::new(0),
        }
    }
}

static SLOTS: [Slot; MAX_CPUS] = [const { Slot::new() }; MAX_CPUS];

/// The BSP reads only the per-generation events. It separately requires
/// publication after the AP's masked restoration and queue transition.
pub(super) fn counts(slot: usize, pulse: Pulse) -> (usize, usize) {
    SLOTS[slot].receipt.counts(pulse)
}

mod directed;
pub(super) use directed::send;

/// A private local register accessor. Creation requires the CPU-local root,
/// registry identity, current physical base/PAT, and published observation.
struct Controller;

impl Controller {
    fn local(slot: usize, id: u32, pulse: Pulse) -> Option<Self> {
        let observation = local_apic::observation()?;
        let hardware = local_apic::detect(false).ok()?;
        if slot >= observation.cpus
            || !mp::timer_control_owned(slot, id, pulse.generation())
            || !paging::interrupts_disabled()
            || hardware.physical() != observation.physical
            || hardware.id() != id
        {
            return None;
        }
        let device = Self;
        (device.read(ID) >> 24 == id).then_some(device)
    }

    fn read(&self, register: usize) -> u32 {
        debug_assert!(register < 4096 && register.is_multiple_of(16));
        // SAFETY: This scope owns the verified CPU-local xAPIC strong-UC
        // page. Private callers use defined aligned 32-bit registers.
        unsafe {
            read_volatile(with_exposed_provenance_mut(
                local_apic::VIRTUAL_PAGE as usize + register,
            ))
        }
    }

    fn write(&self, register: usize, value: u32) {
        debug_assert!(register < 4096 && register.is_multiple_of(16));
        // SAFETY: As for read. Only the owning CPU accesses its private registers.
        unsafe {
            write_volatile(
                with_exposed_provenance_mut(local_apic::VIRTUAL_PAGE as usize + register),
                value,
            )
        };
    }

    fn no_pending(&self) -> bool {
        (0..8).all(|bank| self.read(IRR + bank * 16) == 0)
    }

    fn no_in_service(&self) -> bool {
        (0..8).all(|bank| self.read(ISR + bank * 16) == 0)
    }

    fn only_vector(&self, registers: usize, vector: u8) -> bool {
        let bank = usize::from(vector) / 32;
        let bit = 1_u32 << (vector % 32);
        (0..8).all(|index| self.read(registers + index * 16) == if index == bank { bit } else { 0 })
    }

    fn mask_timer(&self) -> bool {
        self.write(TIMER, MASKED | u32::from(VECTOR));
        self.write(INITIAL, 0);
        self.read(TIMER) & (MASKED | 0xff | 3 << 17) == MASKED | u32::from(VECTOR)
            && self.read(INITIAL) == 0
            && self.read(CURRENT) == 0
    }

    fn acknowledge(&self, vector: u8) -> bool {
        if !self.only_vector(ISR, vector) {
            return false;
        }
        self.write(EOI, 0);
        self.no_in_service()
    }
}

struct ParkedRegisters {
    count: usize,
    lvt: [u32; LVTS.len()],
    tpr: u32,
    svr: u32,
    divide: u32,
}

impl ParkedRegisters {
    fn capture(device: &Controller) -> Option<Self> {
        let version = device.read(VERSION);
        let last_lvt = (version >> 16) & 0xff;
        if !matches!(last_lvt, 5 | 6) || !(0x10..=0xfe).contains(&(version & 0xff)) {
            return None;
        }
        let count = last_lvt as usize + 1;
        let mut lvt = [0; LVTS.len()];
        for (index, register) in LVTS[..count].iter().enumerate() {
            lvt[index] = device.read(*register);
        }
        Some(Self {
            count,
            lvt,
            tpr: device.read(TPR),
            svr: device.read(SVR),
            divide: device.read(DIVIDE),
        })
    }

    /// Park *all* known local sources. The previous firmware LVT routing is
    /// retained masked; no original unmasked local route is re-admitted.
    fn park(&self, device: &Controller) -> bool {
        for (index, register) in LVTS[..self.count].iter().enumerate() {
            device.write(*register, self.lvt[index] | MASKED);
        }
        device.write(INITIAL, 0);
        // Exclude read-only delivery-status and remote-IRR bits. Keep the
        // original programmable vector/mode/polarity/trigger bits masked.
        const ROUTE: u32 = 0xff | (7 << 8) | (1 << 13) | (1 << 15) | MASKED | (3 << 17);
        LVTS[..self.count]
            .iter()
            .enumerate()
            .all(|(index, register)| {
                device.read(*register) & ROUTE == (self.lvt[index] | MASKED) & ROUTE
            })
            && device.read(INITIAL) == 0
            && device.read(CURRENT) == 0
    }

    fn all_masked(&self, device: &Controller) -> bool {
        LVTS[..self.count]
            .iter()
            .all(|register| device.read(*register) & MASKED != 0)
    }

    fn restore(&self, device: &Controller) -> bool {
        let parked = self.park(device);
        device.write(DIVIDE, self.divide);
        device.write(TPR, self.tpr);
        device.write(SVR, self.svr);
        parked
            && device.read(DIVIDE) == self.divide
            && device.read(TPR) == self.tpr
            && device.read(SVR) == self.svr
            && paging::interrupts_disabled()
    }
}

/// Return false only when local access was never enabled or the private
/// controller is demonstrably parked again. Failed mask restoration halts
/// this AP and never retires its owner generation.
pub(super) fn run(
    slot: usize,
    id: u32,
    root: u64,
    stack_top: u64,
    stack_bytes: u64,
    pulse: Pulse,
) -> bool {
    let Some(device) = Controller::local(slot, id, pulse) else {
        return false;
    };
    let owner = &SLOTS[slot];
    if pulse != Pulse::Boot
        && (owner.receipt.counts(Pulse::Boot) != (1, 1)
            || (pulse == Pulse::Wake && owner.receipt.counts(Pulse::Rearm) != (1, 1))
            || owner.lapic.load(Ordering::Relaxed) != id
            || owner.root.load(Ordering::Relaxed) != root
            || owner.stack_top.load(Ordering::Relaxed) != stack_top
            || owner.stack_bytes.load(Ordering::Relaxed) != stack_bytes)
    {
        return false;
    }
    let Some(saved) = ParkedRegisters::capture(&device) else {
        return false;
    };
    if paging::root() != root || !mp::normal_timer_stack_valid(slot, id, stack_top, stack_bytes) {
        return false;
    }
    if !saved.park(&device) || !device.no_pending() || !device.no_in_service() {
        if !saved.restore(&device) {
            super::halt();
        }
        return false;
    }
    device.write(TPR, 0xe0); // Admit only the high vector priority class.
    let svr = (saved.svr & !0x1ff) | SOFTWARE_ENABLE | u32::from(SPURIOUS);
    device.write(SVR, svr);
    device.write(DIVIDE, 3); // One shot; no calibrated period is claimed.
    if device.read(TPR) != 0xe0
        || device.read(SVR) != svr
        || device.read(DIVIDE) != 3
        || !saved.all_masked(&device)
        || !device.no_pending()
        || !device.no_in_service()
    {
        if !saved.restore(&device) {
            super::halt();
        }
        return false;
    }
    // Only the registered AP can reach this point, with local IF clear.
    // The first arm publishes the immutable binding. Its successor cannot
    // replace the CPU, root, or stack, or consume an incomplete receipt.
    if pulse == Pulse::Boot {
        owner.lapic.store(id, Ordering::Relaxed);
        owner.root.store(root, Ordering::Relaxed);
        owner.stack_top.store(stack_top, Ordering::Relaxed);
        owner.stack_bytes.store(stack_bytes, Ordering::Relaxed);
    }
    if !owner.receipt.arm(pulse) {
        if !saved.restore(&device) {
            super::halt();
        }
        return false;
    }
    let armed = if pulse == Pulse::Wake {
        // IF stays clear until the BSP confirms its one physical send and
        // only that vector is pending. The timer remains stopped and masked.
        device.mask_timer()
            && saved.all_masked(&device)
            && device.no_pending()
            && device.no_in_service()
            && mp::wait_for_directed_send(slot, id)
            && (0..POLLS).any(|_| {
                let pending = device.only_vector(IRR, WAKE_VECTOR);
                if !pending {
                    core::hint::spin_loop();
                }
                pending
            })
            && device.no_in_service()
            && saved.all_masked(&device)
    } else {
        device.write(TIMER, u32::from(VECTOR));
        device.write(INITIAL, 250_000);
        device.read(TIMER) & (MASKED | 0xff | 3 << 17) == u32::from(VECTOR)
            && device.read(INITIAL) == 250_000
    };
    let arrived = armed
        && (0..POLLS).any(|_| {
            // SAFETY: The immutable private AP IDT is loaded, all other local
            // sources are masked, the exact owner and guarded stack are live.
            // The window has no HLT and closes with CLI on every return.
            unsafe { bnix_ap_boot_timer_window() };
            let delivered = owner.receipt.counts(pulse) == (1, 1);
            if !delivered {
                core::hint::spin_loop();
            }
            delivered
        });
    let stopped = device.mask_timer();
    let quiet = device.no_pending() && device.no_in_service();
    if !saved.restore(&device) || !stopped {
        super::halt();
    }
    let success = arrived
        && quiet
        && device.no_pending()
        && device.no_in_service()
        && paging::root() == root
        && mp::timer_control_owned(slot, id, pulse.generation())
        && paging::interrupts_disabled();
    if !success {
        owner.receipt.close();
    }
    success
}

#[repr(C)]
struct HardwareFrame {
    ip: u64,
    cs: u64,
    flags: u64,
    sp: u64,
    ss: u64,
}

#[unsafe(no_mangle)]
extern "C" fn bnix_ap_boot_timer_irq(frame: *const HardwareFrame) {
    let Ok(hardware) = local_apic::detect(false) else {
        super::halt();
    };
    let id = hardware.id();
    let Some((slot, owner, pulse)) = SLOTS.iter().enumerate().find_map(|(slot, owner)| {
        let pulse = owner.receipt.armed()?;
        (owner.lapic.load(Ordering::Relaxed) == id && mp::registered_ap(slot, id))
            .then_some((slot, owner, pulse))
    }) else {
        super::halt();
    };
    let Some(device) = Controller::local(slot, id, pulse) else {
        super::halt();
    };
    let top = owner.stack_top.load(Ordering::Relaxed);
    let bytes = owner.stack_bytes.load(Ordering::Relaxed);
    let address = frame.addr() as u64;
    let end = address.checked_add(size_of::<HardwareFrame>() as u64);
    let on_stack = top.checked_sub(bytes).is_some_and(|low| address >= low)
        && end.is_some_and(|end| end <= top)
        && frame.is_aligned();
    let context_valid = on_stack
        && (pulse != Pulse::Wake || mp::directed_send_observed(slot))
        && owner.root.load(Ordering::Relaxed) == paging::root()
        && mp::normal_timer_stack_valid(slot, id, top, bytes)
        && paging::interrupts_disabled();
    let frame_valid = if context_valid {
        // SAFETY: The complete five-word hardware frame is aligned and
        // contained in the local registered supervisor stack. No user bytes
        // or foreign CPU state are interpreted here.
        let frame = unsafe { &*frame };
        let end = end.expect("checked frame end");
        frame.cs == 0x08
            && frame.ss == 0x10
            && frame.flags & ((1 << 9) | (1 << 18)) == 1 << 9
            && frame.ip == addr_of!(bnix_ap_boot_timer_resume).addr() as u64
            && frame.sp >= end
            && frame.sp <= top
            && frame.sp - end < 16
    } else {
        false
    };
    let masked = device.mask_timer();
    let delivered = frame_valid && masked && owner.receipt.record_delivery(pulse);
    // The two immutable CPL0 gates share the same bounded resume stub.
    // Require the exact armed vector alone in ISR before writing its EOI.
    let acknowledged = device.acknowledge(pulse.vector());
    if !delivered || !acknowledged || !owner.receipt.record_eoi(pulse) {
        super::halt();
    }
}
