//! Disposable fixed-vector xAPIC probe. Production AP interrupts stay masked.
use crate::{
    arch,
    boot::mp::Boot,
    memory::paging::{TLB_NEW, TLB_OLD, TLB_PAGE},
};
use core::arch::{asm, global_asm, x86_64::__cpuid};
use core::hint::spin_loop;
use core::ptr::{read_volatile, with_exposed_provenance_mut, write_volatile};
use core::sync::atomic::{AtomicU8, AtomicU64, Ordering};

global_asm!(include_str!("apic_probe.S"));
pub(crate) const TLB_TEST: bool = super::tlb_shootdown::ENABLED
    || match option_env!("BNIX_APIC_TLB_TEST") {
        Some(value) => matches!(value.as_bytes(), [b'1']),
        None => false,
    };
pub(crate) const ENABLED: bool = super::ap_native_test::ENABLED
    || super::ap_wake::ENABLED
    || super::smp_ipc_test::ENABLED
    || super::ap_syscall::ipc::ENABLED
    || super::ap_syscall::elf::WAKE_ENABLED
    || super::ap_ring3::QUEUE_TEST
    || TLB_TEST
    || match option_env!("BNIX_APIC_IPI_TEST") {
        Some(value) => matches!(value.as_bytes(), [b'1']),
        None => false,
    };
pub(crate) const VIRTUAL_PAGE: u64 = 0xffff_fd80_0000_0000;
pub(crate) const VECTOR: u8 = 0xf1;
pub(crate) const SPURIOUS_VECTOR: u8 = 0xff;
pub(super) const ELF_TIMER_VECTOR: u8 = 0xf2;
const TIMER_LVT: usize = 0x320;
const TIMER_INITIAL: usize = 0x380;
const TIMER_DIVIDE: usize = 0x3e0;
const ID: usize = 0x20;
const VERSION: usize = 0x30;
const TPR: usize = 0x80;
const EOI: usize = 0xb0;
const SVR: usize = 0xf0;
const ISR: usize = 0x100 + (VECTOR as usize / 32) * 0x10;
const ISR_MASK: u32 = 1 << (VECTOR % 32);
const ICR_LOW: usize = 0x300;
const ICR_HIGH: usize = 0x310;
const SOFTWARE_ENABLE: u32 = 1 << 8;
const MASKED: u32 = 1 << 16;
const WAIT_SPINS: usize = 20_000_000;
const REQUEST_SPINS: usize = 250_000_000;
const REQUESTED: u8 = 1;
const ARMED: u8 = 2;
const DELIVERED: u8 = 3;
const COMPLETE: u8 = 4;
const FAILED: u8 = 5;
static BASE: AtomicU64 = AtomicU64::new(0);
static STATE: [AtomicU8; u8::MAX as usize] = [const { AtomicU8::new(0) }; u8::MAX as usize];

unsafe extern "C" {
    pub(crate) fn bnix_apic_probe_gate();
    pub(crate) fn bnix_apic_spurious_gate();
}

fn read_msr(register: u32) -> u64 {
    let low: u32;
    let high: u32;
    // SAFETY: Executing at CPL0 and the caller checked the register's CPUID feature.
    unsafe {
        asm!("rdmsr", in("ecx") register, out("eax") low, out("edx") high, options(nomem, nostack, preserves_flags));
    }
    u64::from(high) << 32 | u64::from(low)
}

fn local_base(bsp: bool) -> Result<u64, &'static str> {
    const FEATURES: u32 = (1 << 9) | (1 << 16);
    const ADDRESS: u64 = 0x000f_ffff_ffff_f000;
    // SAFETY: Long-mode CPUs expose CPUID leaf 1.
    if unsafe { __cpuid(1).edx } & FEATURES != FEATURES {
        return Err("xAPIC or PAT unavailable");
    }
    let apic = read_msr(0x1b);
    let enabled = (1 << 11) | if bsp { 1 << 8 } else { 0 };
    let physical = apic & ADDRESS;
    if apic & !ADDRESS != enabled || physical == 0 {
        return Err("unexpected xAPIC base or processor mode");
    }
    // PAT index 3 is PCD=1, PWT=1, PAT=0. Type zero is strong UC.
    if ((read_msr(0x277) >> 24) & 0xff) != 0 {
        return Err("PAT slot 3 is not uncacheable");
    }
    Ok(physical)
}

pub(crate) fn bsp_base() -> Result<u64, &'static str> {
    local_base(true)
}

pub(crate) fn publish_base(physical: u64) {
    BASE.store(physical, Ordering::Release);
}

pub(super) struct Lapic;

impl Lapic {
    /// # Safety
    /// The active root must map the admitted xAPIC page RW/NX/UC and the
    /// current CPU's APIC base and PAT slot must match that mapping.
    pub(super) unsafe fn new() -> Self {
        Self
    }

    fn read(&self, offset: usize) -> u32 {
        // SAFETY: The private callers use defined, aligned 32-bit registers
        // within the permanently mapped xAPIC page.
        unsafe { read_volatile(with_exposed_provenance_mut(VIRTUAL_PAGE as usize + offset)) }
    }

    fn write(&self, offset: usize, value: u32) {
        // SAFETY: As for read. A CPU addresses its own xAPIC registers.
        unsafe {
            write_volatile(
                with_exposed_provenance_mut(VIRTUAL_PAGE as usize + offset),
                value,
            );
        }
    }

    pub(super) fn id(&self) -> u32 {
        self.read(ID) >> 24
    }

    pub(super) fn probe_pending(&self) -> bool {
        self.read(0x200 + (VECTOR as usize / 32) * 0x10) & ISR_MASK != 0
    }

    pub(super) fn acknowledge_probe(&self) -> bool {
        let in_service = self.read(ISR) & ISR_MASK != 0;
        self.write(EOI, 0);
        in_service && self.read(ISR) & ISR_MASK == 0
    }

    /// Program one bounded one-shot on the current AP while IF is clear.
    pub(super) fn arm_elf_timer(&self) {
        self.mask_elf_timer();
        self.write(TIMER_DIVIDE, 3); // Divide the local APIC clock by 16.
        self.write(TIMER_LVT, u32::from(ELF_TIMER_VECTOR));
        self.write(TIMER_INITIAL, 250_000);
    }

    pub(super) fn mask_elf_timer(&self) {
        self.write(TIMER_LVT, MASKED | u32::from(ELF_TIMER_VECTOR));
        self.write(TIMER_INITIAL, 0);
    }

    pub(super) fn acknowledge_elf_timer(&self) -> bool {
        const ISR: usize = 0x100 + (ELF_TIMER_VECTOR as usize / 32) * 0x10;
        const BIT: u32 = 1 << (ELF_TIMER_VECTOR % 32);
        if self.read(ISR) & BIT == 0 {
            return false;
        }
        self.write(EOI, 0);
        self.read(ISR) & BIT == 0
    }

    pub(super) fn send(&self, id: u32) -> Result<(), &'static str> {
        for _ in 0..WAIT_SPINS {
            if self.read(ICR_LOW) & (1 << 12) == 0 {
                self.write(ICR_HIGH, id << 24);
                self.write(ICR_LOW, u32::from(VECTOR));
                return Ok(());
            }
            spin_loop();
        }
        Err("xAPIC ICR busy")
    }
}

pub(super) fn with_bsp_lapic(
    boot: &Boot,
    run: impl FnOnce(&Lapic) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let base = BASE.load(Ordering::Acquire);
    if base == 0 || local_base(true)? != base || !arch::paging::interrupts_disabled() {
        return Err("xAPIC boot mapping or BSP interrupt state unavailable");
    }
    // SAFETY: Paging checked this mapping before publishing BASE. The BSP is
    // on the same kernel root and has checked its local xAPIC/PAT state.
    let lapic = unsafe { Lapic::new() };
    if lapic.id() != boot.cpus()[boot.bsp()] {
        return Err("xAPIC BSP ID disagrees with Limine");
    }
    let old_svr = lapic.read(SVR);
    lapic.write(
        SVR,
        (old_svr & !0x1ff) | SOFTWARE_ENABLE | u32::from(SPURIOUS_VECTOR),
    );
    let result = run(&lapic);
    lapic.write(SVR, old_svr);
    result
}

fn request(id: u32) -> Result<(), &'static str> {
    STATE[id as usize]
        .compare_exchange(0, REQUESTED, Ordering::AcqRel, Ordering::Acquire)
        .map(|_| ())
        .map_err(|_| "xAPIC target unavailable before request")
}

pub(crate) fn wake_target(boot: &Boot, id: u32) -> Result<(), &'static str> {
    if !boot.cpus().contains(&id) || boot.cpus()[boot.bsp()] == id {
        return Err("xAPIC target is absent or not an AP");
    }
    with_bsp_lapic(boot, |lapic| {
        request(id)?;
        wait_for(&STATE[id as usize], ARMED)?;
        lapic.send(id)?;
        wait_for(&STATE[id as usize], COMPLETE)
    })
}

pub(crate) fn run_bsp(
    boot: &Boot,
    remap: impl FnOnce() -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    with_bsp_lapic(boot, |lapic| {
        let ap_ids = || {
            boot.cpus()
                .iter()
                .enumerate()
                .filter_map(|(slot, &id)| (slot != boot.bsp()).then_some(id))
        };
        for id in ap_ids() {
            request(id)?;
        }
        for id in ap_ids() {
            wait_for(&STATE[id as usize], ARMED)?;
        }
        remap()?;
        for id in ap_ids() {
            lapic.send(id)?;
            wait_for(&STATE[id as usize], COMPLETE)?;
        }
        Ok(())
    })?;
    let cpus = boot.cpus().len();
    let aps = cpus - 1;
    if !TLB_TEST {
        arch::serial::line(format_args!(
            "BNIX_APIC_IPI_OK cpus={cpus} sent={aps} ack={aps} eoi={aps} if=masked"
        ));
    }
    Ok(())
}

fn wait_for(state: &AtomicU8, target: u8) -> Result<(), &'static str> {
    for _ in 0..WAIT_SPINS {
        match state.load(Ordering::Acquire) {
            current if current == target => return Ok(()),
            FAILED => return Err("xAPIC target reported a failed interrupt"),
            _ => spin_loop(),
        }
    }
    Err("xAPIC target did not acknowledge")
}

pub(crate) fn run_ap(id: u32) -> bool {
    if super::tlb_shootdown::ENABLED {
        return super::tlb_shootdown::run_ap(id);
    }
    let state = &STATE[id as usize];
    if !wait_for_request(state) {
        return false;
    }
    let Ok(lapic) = local_ap(id) else {
        state.store(FAILED, Ordering::Release);
        return false;
    };
    if !prepare_ap(&lapic) {
        state.store(FAILED, Ordering::Release);
        return false;
    }
    if TLB_TEST && !read_probe(TLB_OLD) {
        state.store(FAILED, Ordering::Release);
        return false;
    }
    state.store(ARMED, Ordering::Release);
    for _ in 0..WAIT_SPINS {
        // SAFETY: The AP has a guarded stack and probe IDT. Local routes are
        // masked. The interrupt window is bounded without relying on HLT.
        unsafe { asm!("sti", "nop", "cli") };
        match state.load(Ordering::Acquire) {
            DELIVERED if arch::paging::interrupts_disabled() => {
                state.store(COMPLETE, Ordering::Release);
                return true;
            }
            FAILED => return false,
            _ => spin_loop(),
        }
    }
    state.store(FAILED, Ordering::Release);
    false
}

fn wait_for_request(state: &AtomicU8) -> bool {
    for _ in 0..REQUEST_SPINS {
        if state.load(Ordering::Acquire) == REQUESTED {
            return true;
        }
        spin_loop();
    }
    // A last concurrent request owns the slot if it won the exchange.
    state.compare_exchange(0, FAILED, Ordering::AcqRel, Ordering::Acquire) == Err(REQUESTED)
}

pub(super) fn local_ap(id: u32) -> Result<Lapic, &'static str> {
    let physical = BASE.load(Ordering::Acquire);
    if physical == 0 || local_base(false) != Ok(physical) {
        return Err("xAPIC AP physical base or PAT changed");
    }
    // SAFETY: This parked AP entered the verified kernel root and confirmed
    // local mode, APIC base and uncacheable PAT before MMIO.
    let lapic = unsafe { Lapic::new() };
    if lapic.id() != id {
        return Err("xAPIC AP ID disagrees with the boot topology");
    }
    Ok(lapic)
}

pub(super) fn prepare_ap(lapic: &Lapic) -> bool {
    let last_lvt = (lapic.read(VERSION) >> 16) & 0xff;
    if last_lvt < 5 {
        return false;
    }
    for offset in [0x320, 0x330, 0x340, 0x350, 0x360, 0x370] {
        lapic.write(offset, lapic.read(offset) | MASKED);
    }
    if last_lvt >= 6 {
        lapic.write(0x2f0, lapic.read(0x2f0) | MASKED);
    }
    lapic.write(TPR, 0);
    lapic.write(SVR, SOFTWARE_ENABLE | u32::from(SPURIOUS_VECTOR));
    true
}

fn read_probe(expected: u64) -> bool {
    // SAFETY: The BSP initializes and reserves both backing frames before
    // arming APs and retains them until every requested AP has finished.
    unsafe {
        read_volatile(core::ptr::with_exposed_provenance::<u64>(TLB_PAGE as usize)) == expected
    }
}

#[unsafe(no_mangle)]
extern "C" fn bnix_apic_probe_irq(cs: u64, flags: u64) {
    // SAFETY: The private gate is reachable only after this AP established
    // its mapping and hardware preconditions, and opened its IF window.
    let lapic = unsafe { Lapic::new() };
    let completed = lapic.acknowledge_probe();
    if super::tlb_shootdown::ENABLED {
        super::tlb_shootdown::handle_irq(
            lapic.id(),
            completed && cs == 0x08 && flags & (1 << 9) != 0,
        );
        return;
    }
    let state = STATE.get(lapic.id() as usize);
    if let Some(state) = state {
        let from_maskable_window = cs == 0x08 && flags & (1 << 9) != 0;
        let expected = from_maskable_window && completed && state.load(Ordering::Relaxed) == ARMED;
        let result = if expected && (!TLB_TEST || verify_remote_translation()) {
            DELIVERED
        } else {
            FAILED
        };
        state.store(result, Ordering::Release);
    }
}

fn verify_remote_translation() -> bool {
    let stale = read_probe(TLB_OLD);
    arch::paging::invalidate(TLB_PAGE);
    let updated = read_probe(TLB_NEW);
    // Drop the new translation too. No target reads this VA after delivery.
    arch::paging::invalidate(TLB_PAGE);
    stale && updated
}
