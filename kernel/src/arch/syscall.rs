//! Native x86-64 SYSCALL entry. The BSP uses IRETQ for every user return.

use core::arch::{asm, global_asm};
use core::cell::UnsafeCell;
use core::mem::size_of;
use core::sync::atomic::{AtomicBool, Ordering};
#[cfg(feature = "vm-test")]
use core::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize};

pub(crate) use super::syscall_entry::EntryPhase;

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
struct CpuEntry(UnsafeCell<EntryScratch>);

// SAFETY: Initialization requires the verified hardware owner with IRQs masked.
// Only that CPU's entry and continuation assembly may mutate its disjoint scratch.
unsafe impl Sync for CpuEntry {}

#[unsafe(export_name = "bnix_bsp_entry_scratch")]
static BSP_ENTRY: CpuEntry = CpuEntry(UnsafeCell::new(EntryScratch::new(0, 0)));

static AP_ENTRY: [CpuEntry; crate::boot::mp::MAX_CPUS] =
    [const { CpuEntry(UnsafeCell::new(EntryScratch::new(0, 0))) }; crate::boot::mp::MAX_CPUS];
static AP_PREPARED: [AtomicBool; crate::boot::mp::MAX_CPUS] =
    [const { AtomicBool::new(false) }; crate::boot::mp::MAX_CPUS];
#[cfg(feature = "vm-test")]
static AP_SLOT: AtomicUsize = AtomicUsize::new(usize::MAX);
#[cfg(feature = "vm-test")]
static AP_LAPIC: AtomicU32 = AtomicU32::new(u32::MAX);
#[cfg(feature = "vm-test")]
static AP_TOP: AtomicU64 = AtomicU64::new(0);
#[cfg(feature = "vm-test")]
static AP_BYTES: AtomicU64 = AtomicU64::new(0);

const EFER: u32 = 0xc000_0080;
const STAR: u32 = 0xc000_0081;
const LSTAR: u32 = 0xc000_0082;
const FMASK: u32 = 0xc000_0084;
const KERNEL_GS_BASE: u32 = 0xc000_0102;
const SYS_ENABLE: u32 = 1;
const CONTROLS: [u32; 4] = [STAR, LSTAR, FMASK, EFER];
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
    let installed = install_entry(scratch);
    // Read back the complete BSP policy, including preserved EFER bits.
    assert_eq!(CONTROLS.map(read_msr), installed);
    assert!(bsp_entry(EntryPhase::Idle).is_some());
}

/// Inspect only CPU-owned storage selected by the verified GDT/TSS owner.
/// The alternate GS value is compared, never converted into a pointer.
fn entry_bound(entry: &CpuEntry, top: u64, phase: EntryPhase) -> bool {
    let alternate = read_msr(KERNEL_GS_BASE);
    // SAFETY: Callers established this local CPU's registered entry and masked
    // IRQs. Assembly cannot mutate the scratch during this short observation.
    unsafe { (&*entry.0.get()).bound(top, alternate, phase) }
}

pub(crate) fn bsp_entry(phase: EntryPhase) -> Option<(super::mp::NativeCpuSlot, u64)> {
    if !super::paging::interrupts_disabled() {
        return None;
    }
    let (slot, top) = super::mp::registered_bsp_rsp0()?;
    entry_bound(&BSP_ENTRY, top, phase).then_some((slot, top))
}

fn install_entry(scratch: *mut EntryScratch) -> [u64; 4] {
    write_msr(KERNEL_GS_BASE, scratch.addr() as u64);
    assert_eq!(read_msr(KERNEL_GS_BASE), scratch.addr() as u64);
    let entry = bnix_syscall_entry as *const ();
    // STAR selects kernel CS 0x08 and SS 0x10. IRETQ uses explicit user selectors.
    let star = 0x08_u64 << 32;
    let lstar = entry.addr() as u64;
    // Mask TF, IF, DF, IOPL, NT, RF, and AC before touching any kernel state.
    let fmask = 0x0005_7700;
    let efer = read_msr(EFER) | u64::from(SYS_ENABLE);
    write_msr(STAR, star);
    write_msr(LSTAR, lstar);
    write_msr(FMASK, fmask);
    // CPUID confirmed SYSCALL in long mode. STAR/LSTAR/FMASK are live.
    write_msr(EFER, efer);
    [star, lstar, fmask, efer]
}

/// Reserve the ordinary CPU entry scratch during real boot control admission.
/// This records only a dormant AP owner; native user entry is still BSP-only.
/// No LSTAR, STAR, FMASK or EFER bit is changed on this path.
pub(super) fn register_parked_ap(slot: usize, lapic: u32, rsp0: u64, bytes: u64) -> bool {
    if !super::paging::interrupts_disabled()
        || super::mp::registered_ap_rsp0(slot, lapic) != Some((rsp0, bytes))
        || AP_PREPARED[slot].load(Ordering::Acquire)
    {
        return false;
    }
    let scratch = AP_ENTRY[slot].0.get();
    #[cfg(not(feature = "vm-test"))]
    let Some(root) = super::mp::parked_control_root(slot, lapic) else {
        return false;
    };
    let unchanged = CONTROLS.map(read_msr);
    #[cfg(not(feature = "vm-test"))]
    let initial = EntryScratch::parked(rsp0, scratch.addr() as u64, root, unchanged);
    #[cfg(feature = "vm-test")]
    let initial = EntryScratch::new(rsp0, scratch.addr() as u64);
    // SAFETY: The actual local AP claimed its first control generation under
    // its registered guarded TSS, with IRQs masked. This disjoint scratch
    // is stable and no user entry can access it before ordinary admission.
    unsafe { scratch.write(initial) };
    write_msr(KERNEL_GS_BASE, scratch.addr() as u64);
    if read_msr(KERNEL_GS_BASE) != scratch.addr() as u64 || CONTROLS.map(read_msr) != unchanged {
        return false;
    }
    AP_PREPARED[slot].store(true, Ordering::Release);
    true
}

pub(super) fn parked_ap_entry_valid(slot: usize, lapic: u32, rsp0: u64, bytes: u64) -> bool {
    if !super::paging::interrupts_disabled()
        || super::mp::registered_ap_rsp0(slot, lapic) != Some((rsp0, bytes))
        || !AP_PREPARED[slot].load(Ordering::Acquire)
    {
        return false;
    }
    let entry = &AP_ENTRY[slot];
    // The verified local TSS and idle scratch establish entry ownership.
    // A parked CPU must also have released its real task publication.
    if !entry_bound(entry, rsp0, EntryPhase::Idle) || !super::mp::secondary_context_vacant(slot) {
        return false;
    }
    #[cfg(not(feature = "vm-test"))]
    {
        let Some(root) = super::mp::parked_control_root(slot, lapic) else {
            return false;
        };
        let actual = CONTROLS.map(read_msr);
        // SAFETY: AP_PREPARED acquired the publication of this immutable local
        // snapshot. The verified AP has IF clear and no active continuation.
        // Firmware values are compared only, never installed as an entry.
        unsafe { (&*entry.0.get()).dormant_matches(root, actual) }
    }
    #[cfg(feature = "vm-test")]
    true
}

pub(super) fn parked_ap_entries() -> usize {
    AP_PREPARED
        .iter()
        .filter(|entry| entry.load(Ordering::Acquire))
        .count()
}

/// Resolve only a currently admitted registered AP. No other AP receives
/// ordinary native context authority even in this disposable profile.
#[cfg(feature = "vm-test")]
pub(crate) fn ap_native_slot() -> Option<super::mp::NativeCpuSlot> {
    if !super::ap_native_test::ENABLED || !super::paging::interrupts_disabled() {
        return None;
    }
    let slot = AP_SLOT.load(Ordering::Acquire);
    let entry = AP_ENTRY.get(slot)?;
    let owner = super::mp::native_ap_slot(slot, AP_LAPIC.load(Ordering::Relaxed))?;
    (read_msr(KERNEL_GS_BASE) == entry.0.get().addr() as u64).then_some(owner)
}

/// A scoped CPU identity alone does not establish whether a continuation
/// exists. Check the same local scratch contract used at BSP boundaries.
#[cfg(feature = "vm-test")]
pub(crate) fn ap_entry(phase: EntryPhase) -> Option<super::mp::NativeCpuSlot> {
    let slot = ap_native_slot()?;
    // The scoped owner published the verified stack before releasing AP_SLOT.
    // Do not inspect live SS here: exception entry can be mid-transition.
    let top = AP_TOP.load(Ordering::Relaxed);
    entry_bound(&AP_ENTRY[slot.index()], top, phase).then_some(slot)
}

/// Install a short-lived ordinary entry owner on the checked private AP.
/// The caller is the AP dispatcher that validated this TSS RSP0 at rendezvous.
#[cfg(feature = "vm-test")]
pub(super) fn with_ap_entry<T>(
    slot: usize,
    lapic: u32,
    rsp0: u64,
    bytes: u64,
    operation: impl FnOnce() -> T,
) -> Result<T, &'static str> {
    if !super::ap_native_test::ENABLED
        || !super::paging::interrupts_disabled()
        || !parked_ap_entry_valid(slot, lapic, rsp0, bytes)
        || !rsp0.is_multiple_of(16)
        || AP_SLOT
            .compare_exchange(
                usize::MAX,
                usize::MAX - 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err()
    {
        return Err("ordinary AP entry requires its registered private stack");
    }
    let scratch = AP_ENTRY[slot].0.get();
    let saved = [KERNEL_GS_BASE, STAR, LSTAR, FMASK, EFER].map(read_msr);
    // The real boot control queue already initialized and verified this
    // CPU-owned scratch. Only this scoped VM owner may now enable user entry.
    install_entry(scratch);
    AP_LAPIC.store(lapic, Ordering::Relaxed);
    AP_TOP.store(rsp0, Ordering::Relaxed);
    AP_BYTES.store(bytes, Ordering::Relaxed);
    AP_SLOT.store(slot, Ordering::Release);
    assert_eq!(
        ap_entry(EntryPhase::Idle).map(|cpu| cpu.index()),
        Some(slot)
    );
    assert!(ap_entry(EntryPhase::Running).is_none());
    let result = operation();
    assert_eq!(
        ap_entry(EntryPhase::Idle).map(|cpu| cpu.index()),
        Some(slot)
    );
    assert!(ap_entry(EntryPhase::Running).is_none());
    assert_eq!(AP_SLOT.swap(usize::MAX - 1, Ordering::AcqRel), slot);
    for (register, previous) in [KERNEL_GS_BASE, STAR, LSTAR, FMASK, EFER]
        .into_iter()
        .zip(saved)
    {
        write_msr(register, previous);
        assert_eq!(read_msr(register), previous);
    }
    AP_SLOT.store(usize::MAX, Ordering::Release);
    Ok(result)
}

#[cfg(feature = "vm-test")]
fn valid_ap_frame(raw: *mut Frame, scratch: *const EntryScratch) -> bool {
    let Some(slot) = ap_entry(EntryPhase::Running) else {
        return false;
    };
    core::ptr::eq(scratch, AP_ENTRY[slot.index()].0.get())
        && raw.is_aligned()
        && exact_ap_rsp0(raw.addr(), size_of::<Frame>())
}

#[cfg(feature = "vm-test")]
fn exact_ap_rsp0(address: usize, frame_bytes: usize) -> bool {
    let top = AP_TOP.load(Ordering::Relaxed);
    let bytes = AP_BYTES.load(Ordering::Relaxed);
    let address = address as u64;
    top.checked_sub(bytes).is_some_and(|low| address >= low)
        && address.checked_add(frame_bytes as u64) == Some(top)
}

/// Hardware exception entry already selected the private TSS RSP0. Resolve
/// the same scoped ordinary AP owner and exact complete normalized frame.
#[cfg(feature = "vm-test")]
pub(super) fn ap_exception_frame(address: usize, bytes: usize) -> bool {
    ap_entry(EntryPhase::Running).is_some()
        && address.is_multiple_of(size_of::<u64>())
        && exact_ap_rsp0(address, bytes)
}

#[unsafe(no_mangle)]
extern "C" fn bnix_syscall_dispatch(raw: *mut Frame, scratch: *const EntryScratch) -> u64 {
    assert!(super::paging::interrupts_disabled());
    if let Some((_, top)) = bsp_entry(EntryPhase::Running) {
        assert!(core::ptr::eq(scratch, BSP_ENTRY.0.get()));
        assert!(raw.is_aligned() && user::on_rsp0(raw.addr(), size_of::<Frame>()));
        // The entry assembly pushes exactly one normalized frame from RSP0.
        assert_eq!(
            raw.addr().checked_add(size_of::<Frame>()),
            Some(top as usize)
        );
    } else {
        #[cfg(feature = "vm-test")]
        assert!(valid_ap_frame(raw, scratch));
        #[cfg(not(feature = "vm-test"))]
        panic!("ordinary native syscall on an unauthorized CPU");
    }
    // SAFETY: Entry assembly owns the complete aligned frame on the guarded
    // RSP0 stack. The mutable borrow ends before assembly restores it.
    let frame = unsafe { &mut *raw };
    assert_eq!((frame.cs, frame.ss), (user::USER_CS, user::USER_SS));
    frame.flags = (frame.flags & USER_FLAGS) | 2;
    crate::process::dispatch(frame) as u64
}
