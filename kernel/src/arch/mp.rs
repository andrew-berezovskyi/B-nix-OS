//! Bounded boot-time AP rendezvous. The BSP retains all device and task ownership.

use core::arch::{asm, global_asm, x86_64::__cpuid};
use core::cell::UnsafeCell;
use core::mem::{offset_of, size_of};
use core::ptr::{addr_of, addr_of_mut};
use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use crate::boot::mp::{Boot, MAX_CPUS};

use super::exceptions::Gate;
use super::paging;

#[cfg(not(feature = "vm-test"))]
use super::local_apic_timer::{self, Pulse};

#[cfg(not(feature = "vm-test"))]
mod boot_tlb;
mod control;
mod entry_layout;
mod registry;
use entry_layout::{TSS_BYTES, TSS_SELECTOR};
use registry::{Registry, Route};

#[cfg(not(feature = "vm-test"))]
pub(crate) use registry::KernelRoutes;

pub(crate) const BSP_QUEUE: usize = Route::Bootstrap.queue();

global_asm!(include_str!("mp.S"));

const AP_COUNT: usize = MAX_CPUS - 1;
#[cfg(feature = "vm-test")]
const AP_RING3: bool = super::ap_native_test::ENABLED
    || super::ap_ring3::ENABLED
    || super::ap_syscall::ENABLED
    || super::ap_syscall::elf::ENABLED
    || super::ap_syscall::elf::WAKE_ENABLED
    || super::ap_syscall::ipc::ENABLED;
#[cfg(not(feature = "vm-test"))]
const AP_RING3: bool = false;
const STACKS_PER_AP: usize = 5;
const PAGE_BYTES: usize = bnix_memory::FRAME_BYTES as usize;
const STACK_BYTES: usize = 4 * PAGE_BYTES;
const WORK_STEPS: u32 = 32;
const WAIT_SPINS: usize = 20_000_000;
const TSS_RSP0_OFFSET: usize = 4;
const READY: u32 = 1;
const FAILED: u32 = 2;
static IDENTITIES: Registry<MAX_CPUS> = Registry::new();
static NATIVE_BSP: AtomicUsize = AtomicUsize::new(usize::MAX);
static CONTROL: [control::Queue; MAX_CPUS] = [const { control::Queue::new() }; MAX_CPUS];
const REGISTER_ENTRY: u64 = 1;
const RETIRE_BOOT: u64 = 2;
#[cfg(not(feature = "vm-test"))]
pub(super) const TIMER_CONTROL: u64 = 3;
#[cfg(not(feature = "vm-test"))]
pub(super) const PARKED_HANDOFF: u64 = TIMER_CONTROL + 1;
#[cfg(not(feature = "vm-test"))]
pub(super) const DIRECTED_WAKE: u64 = PARKED_HANDOFF + 1;
#[cfg(not(feature = "vm-test"))]
pub(super) const IDLE_WAKE: u64 = DIRECTED_WAKE + 1;
#[cfg(not(feature = "vm-test"))]
pub(super) const FIRST_ALIAS: u64 = IDLE_WAKE + 1;
#[cfg(not(feature = "vm-test"))]
pub(super) const SECOND_ALIAS: u64 = FIRST_ALIAS + 1;
#[cfg(not(feature = "vm-test"))]
static ALIASES: control::AliasBatch = control::AliasBatch::new();
#[cfg(not(feature = "vm-test"))]
const TIMER_WAIT: usize = 250_000_000;
#[cfg(not(feature = "vm-test"))]
const RESOLVE_AVAILABLE: u32 = 1;
#[cfg(not(feature = "vm-test"))]
const RESOLVE_UNAVAILABLE: u32 = 2;
#[cfg(not(feature = "vm-test"))]
const TIMER_DELIVERED: u32 = 1;
#[cfg(not(feature = "vm-test"))]
const TIMER_SKIPPED: u32 = 2;
#[cfg(not(feature = "vm-test"))]
const TIMER_UNAVAILABLE: u32 = 3;
#[cfg(not(feature = "vm-test"))]
const TIMER_TIMEOUT: u32 = 4;
#[cfg(not(feature = "vm-test"))]
static TIMER_RESOLUTION: AtomicU32 = AtomicU32::new(0);
#[cfg(not(feature = "vm-test"))]
static TIMER_OUTCOME: [AtomicU32; MAX_CPUS] = [const { AtomicU32::new(0) }; MAX_CPUS];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct NativeCpuSlot(usize);

impl NativeCpuSlot {
    pub(crate) const fn index(self) -> usize {
        self.0
    }
}

/// Native kernel context is enabled only on the verified BSP GDT.
/// AP registration does not grant access to the native scheduler.
pub(crate) fn native_bsp_slot() -> Option<NativeCpuSlot> {
    let slot = NATIVE_BSP.load(Ordering::Acquire);
    (IDENTITIES.route(slot, slot, current_gdtr().base)? == Route::Bootstrap)
        .then_some(NativeCpuSlot(slot))
}

/// The BSP descriptor owner and its Ring 0 stack must still agree at each
/// native boundary. The AP counterpart checks its own dense descriptor record.
pub(super) fn registered_bsp_rsp0() -> Option<(NativeCpuSlot, u64)> {
    unsafe extern "C" {
        static bnix_tss: [u8; TSS_BYTES];
    }
    let slot = native_bsp_slot()?;
    let (guard, top) = super::exceptions::guarded_stacks()[1];
    // SAFETY: The BSP's matched GDT owns the static TSS set by bnix_load_gdt.
    // Its immutable RSP0 is an unaligned 64-bit field at byte four.
    let rsp0 = unsafe {
        addr_of!(bnix_tss)
            .cast::<u8>()
            .add(TSS_RSP0_OFFSET)
            .cast::<u64>()
            .read_unaligned()
    };
    (current_task_selector() == TSS_SELECTOR
        && rsp0 == top
        && top.checked_sub(guard) == Some((PAGE_BYTES + STACK_BYTES) as u64))
    .then_some((slot, top))
}

fn secondary_route(slot: usize, lapic: u32) -> Option<Route> {
    let bsp = NATIVE_BSP.load(Ordering::Acquire);
    if slot == bsp || local_xapic_id(false) != Some(lapic) {
        return None;
    }
    IDENTITIES.route(bsp, slot, current_gdtr().base)
}

/// Check the descriptor and hardware identity of the currently executing AP.
pub(super) fn registered_ap(slot: usize, lapic_id: u32) -> bool {
    secondary_route(slot, lapic_id).is_some()
}

#[cfg(feature = "vm-test")]
pub(super) fn native_ap_slot(slot: usize, lapic_id: u32) -> Option<NativeCpuSlot> {
    secondary_route(slot, lapic_id).map(|_| NativeCpuSlot(slot))
}

/// Classify a registered AP by the immutable descriptor identity even if
/// its ordinary entry scope is absent. Fatal AP exceptions stay local.
#[cfg(feature = "vm-test")]
pub(super) fn current_registered_ap() -> bool {
    let bsp = NATIVE_BSP.load(Ordering::Acquire);
    let gdt = current_gdtr().base;
    (0..MAX_CPUS).any(|slot| slot != bsp && IDENTITIES.active(slot, gdt))
}

/// Check the same topology row used at native publication, never the
/// descriptor ordinal. The bootstrap identity is immutable after AP launch.
pub(super) fn secondary_context_vacant(slot: usize) -> bool {
    crate::process::secondary_context_vacant(slot, NATIVE_BSP.load(Ordering::Acquire))
}

/// Recover the already registered hardware TSS RSP0 and guard bounds; callers
/// cannot install an ordinary native entry stack from a supplied address alone.
pub(super) fn registered_ap_rsp0(slot: usize, lapic_id: u32) -> Option<(u64, u64)> {
    if !paging::interrupts_disabled() {
        return None;
    }
    let ap_index = secondary_route(slot, lapic_id)?.secondary_index()?;
    let (guard, top) = guarded_stacks()[ap_index * STACKS_PER_AP + STACKS_PER_AP - 1];
    let cpu = CPUS.0.get().cast::<Cpu>().wrapping_add(ap_index);
    // SAFETY: Registration acquired this AP's immutable provisioned descriptor
    // identity. These fields belong to the uniquely matched dense AP record;
    // the BSP never mutates them after AP publication.
    let (record_slot, record_id, rsp0, tss_rsp0, gdt) = unsafe {
        (
            (*cpu).topology_slot,
            (*cpu).lapic_id,
            (*cpu).rsp0,
            addr_of!((*cpu).tss)
                .cast::<u8>()
                .add(TSS_RSP0_OFFSET)
                .cast::<u64>()
                .read_unaligned(),
            addr_of!((*cpu).gdt).addr() as u64,
        )
    };
    let gdtr = current_gdtr();
    if record_slot != slot || record_id != lapic_id || gdtr.base != gdt {
        return None;
    }
    let cs: u16;
    let ss: u16;
    // SAFETY: Only masked, supervisor-owned AP checkpoints call this function,
    // outside any interrupt transition. The selectors are read, never loaded.
    unsafe {
        asm!("mov {0:x}, cs", "mov {1:x}, ss", out(reg) cs, out(reg) ss,
            options(nomem, nostack, preserves_flags));
    }
    // SAFETY: Read the registered array, never a pointer recovered from SGDT.
    // Provisioning set the accessed bits and LTR completed before registration.
    // No descriptor is being rewritten during this masked local observation.
    let (table, tss) = unsafe {
        (
            addr_of!((*cpu).gdt).read_volatile(),
            addr_of!((*cpu).tss).addr() as u64,
        )
    };
    (entry_layout::parked(
        table,
        tss,
        AP_RING3,
        gdtr.limit,
        [cs, ss, current_task_selector()],
    ) && rsp0 == top
        && tss_rsp0 == top
        && top.checked_sub(guard) == Some((PAGE_BYTES + STACK_BYTES) as u64))
    .then_some((top, STACK_BYTES as u64))
}

fn current_task_selector() -> u16 {
    let tr: u16;
    // SAFETY: STR reads the local task register without changing CPU state.
    unsafe { asm!("str {0:x}", out(reg) tr, options(nomem, nostack, preserves_flags)) };
    tr
}

fn current_gdtr() -> DescriptorPointer {
    let mut descriptor = DescriptorPointer::EMPTY;
    // SAFETY: SGDT runs at CPL0 and writes only this initialized descriptor.
    unsafe { asm!("sgdt [{}]", in(reg) &mut descriptor, options(nostack, preserves_flags)) };
    descriptor
}

#[repr(C, align(4096))]
struct GuardedStack {
    guard: [u8; PAGE_BYTES],
    stack: [u8; STACK_BYTES],
}

impl GuardedStack {
    const EMPTY: Self = Self {
        guard: [0; PAGE_BYTES],
        stack: [0; STACK_BYTES],
    };
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct DescriptorPointer {
    limit: u16,
    base: u64,
}

impl DescriptorPointer {
    const EMPTY: Self = Self { limit: 0, base: 0 };
}

#[cfg(not(feature = "vm-test"))]
#[derive(Clone, Copy)]
struct BootPolicy {
    fsgsbase: bool,
    protections: paging::Policy,
}

#[repr(C)]
struct Cpu {
    stack_top: u64,
    root: u64,
    gdtr: DescriptorPointer,
    idtr: DescriptorPointer,
    lapic_id: u32,
    phase: AtomicU32,
    work: AtomicU32,
    gdt: entry_layout::Table,
    tss: [u8; TSS_BYTES],
    rsp0: u64,
    topology_slot: usize,
    #[cfg(not(feature = "vm-test"))]
    boot_policy: BootPolicy,
}

impl Cpu {
    const fn empty() -> Self {
        Self {
            stack_top: 0,
            root: 0,
            gdtr: DescriptorPointer::EMPTY,
            idtr: DescriptorPointer::EMPTY,
            lapic_id: 0,
            phase: AtomicU32::new(0),
            work: AtomicU32::new(0),
            gdt: [0; 7],
            tss: [0; TSS_BYTES],
            rsp0: 0,
            topology_slot: usize::MAX,
            #[cfg(not(feature = "vm-test"))]
            boot_policy: BootPolicy {
                fsgsbase: false,
                protections: paging::Policy::from_leaf7(0),
            },
        }
    }
}

const _: () = {
    assert!(offset_of!(Cpu, stack_top) == 0);
    assert!(offset_of!(Cpu, gdtr) == 16);
    assert!(offset_of!(Cpu, idtr) == 26);
    assert!(size_of::<GuardedStack>() == PAGE_BYTES + STACK_BYTES);
};

struct Storage<T>(UnsafeCell<T>);

// SAFETY: The BSP initializes each AP's disjoint storage before releasing it.
// APs never mutate another CPU's storage. After release the BSP observes only
// initialization results through atomics. Hardware owns busy TSS descriptor
// updates, and no CPU writes the shared parked IDT after the first release.
unsafe impl<T> Sync for Storage<T> {}

static STACKS: Storage<[[GuardedStack; STACKS_PER_AP]; AP_COUNT]> = Storage(UnsafeCell::new(
    [const { [const { GuardedStack::EMPTY }; STACKS_PER_AP] }; AP_COUNT],
));
static CPUS: Storage<[Cpu; AP_COUNT]> =
    Storage(UnsafeCell::new([const { Cpu::empty() }; AP_COUNT]));
static IDT: Storage<[Gate; 32]> = Storage(UnsafeCell::new([Gate::MISSING; 32]));
#[cfg(feature = "vm-test")]
static PROBE_IDT: Storage<[Gate; 256]> = Storage(UnsafeCell::new([Gate::MISSING; 256]));
#[cfg(not(feature = "vm-test"))]
static TIMER_IDT: Storage<[Gate; 256]> = Storage(UnsafeCell::new([Gate::MISSING; 256]));

unsafe extern "C" {
    static bnix_gdt: u8;
    fn bnix_mp_enter();
    fn bnix_mp_stop();
}

pub(crate) fn guarded_stacks() -> [(u64, u64); AP_COUNT * STACKS_PER_AP] {
    core::array::from_fn(|index| {
        let stacks = STACKS.0.get().cast::<GuardedStack>();
        let guard = stacks.wrapping_add(index).addr() as u64;
        (guard, guard + size_of::<GuardedStack>() as u64)
    })
}

/// # Safety
/// Run once on the BSP under the Limine root, before any AP release. The new
/// root must already map the complete image (except stack guards), and all
/// shared code, descriptor and stack mappings must remain stable after launch.
pub(crate) unsafe fn rendezvous(boot: &Boot, root: u64) -> Result<(), &'static str> {
    if local_xapic_id(true) != Some(boot.cpus()[boot.bsp()]) {
        return Err("BSP xAPIC identity disagrees with Limine");
    }
    let gdt = current_gdtr();
    let bsp_gdt = addr_of!(bnix_gdt).addr() as u64;
    if gdt.base != bsp_gdt || !bsp_gdt.is_multiple_of(8) || gdt.limit != entry_layout::LIMIT {
        return Err("BSP final GDT is not installed");
    }
    let bsp_slot = boot.bsp();
    IDENTITIES
        .reserve(bsp_slot, bsp_gdt)
        .map_err(|_| "BSP descriptor reservation failed")?;
    IDENTITIES
        .confirm(bsp_slot, bsp_gdt)
        .map_err(|_| "BSP descriptor confirmation failed")?;
    NATIVE_BSP
        .compare_exchange(usize::MAX, bsp_slot, Ordering::Release, Ordering::Relaxed)
        .map_err(|_| "native BSP identity already published")?;
    let idt = IDT.0.get();
    // SAFETY: No AP can observe the 32 entries until the BSP releases it. Any
    // AP exception stops only that CPU, using its own IST when required.
    unsafe {
        *idt = core::array::from_fn(parked_gate);
    }
    let idtr = DescriptorPointer {
        limit: (size_of::<[Gate; 32]>() - 1) as u16,
        base: idt.addr() as u64,
    };
    #[cfg(not(feature = "vm-test"))]
    let idtr = if super::local_apic::mapped_physical() != 0 {
        let timer = TIMER_IDT.0.get();
        // SAFETY: This BSP completes the immutable private supervisor IDT
        // before the first AP release. The timer is not yet programmed.
        unsafe {
            *timer = core::array::from_fn(parked_gate);
            (*timer)[super::local_apic_timer::VECTOR as usize] =
                Gate::interrupt(super::local_apic_timer::bnix_ap_boot_timer_gate, 0, 0);
            // The same bounded CPL0 frame handler requires the exact armed
            // vector alone in ISR. No gate can change after AP release.
            (*timer)[local_apic_timer::WAKE_VECTOR as usize] =
                Gate::interrupt(local_apic_timer::bnix_ap_boot_wake_gate, 0, 0);
            (*timer)[local_apic_timer::REPEAT_VECTOR as usize] =
                Gate::interrupt(local_apic_timer::bnix_ap_boot_repeat_gate, 0, 0);
            (*timer)[local_apic_timer::ALIAS_FIRST_VECTOR as usize] =
                Gate::interrupt(local_apic_timer::bnix_ap_boot_alias_first_gate, 0, 0);
            (*timer)[local_apic_timer::ALIAS_SECOND_VECTOR as usize] =
                Gate::interrupt(local_apic_timer::bnix_ap_boot_alias_second_gate, 0, 0);
            (*timer)[local_apic_timer::WATCHDOG_VECTOR as usize] =
                Gate::interrupt(local_apic_timer::bnix_ap_boot_watchdog_gate, 0, 0);
            (*timer)[super::local_apic_timer::SPURIOUS as usize] =
                Gate::interrupt(super::local_apic_timer::bnix_ap_boot_timer_spurious, 0, 0);
        }
        DescriptorPointer {
            limit: (size_of::<[Gate; 256]>() - 1) as u16,
            base: timer.addr() as u64,
        }
    } else {
        idtr
    };
    #[cfg(feature = "vm-test")]
    let idtr = if super::apic::ENABLED || AP_RING3 {
        let probe = PROBE_IDT.0.get();
        // SAFETY: The BSP finishes all gates before releasing any AP.
        unsafe {
            *probe = core::array::from_fn(parked_gate);
            if super::ap_native_test::FAULT_ENABLED {
                for vector in 0..32 {
                    (*probe)[vector] = super::exceptions::ap_process_gate(vector);
                }
            }
            if super::ap_ring3::ENABLED {
                (*probe)[super::ap_ring3::VECTOR] =
                    Gate::interrupt(super::ap_ring3::bnix_ap_ring3_gate, 0, 3);
            }
            if super::apic::ENABLED {
                let gate = if super::ap_native_test::ENABLED
                    || super::ap_wake::ENABLED
                    || super::ap_syscall::elf::WAKE_ENABLED
                    || super::smp_ipc_test::ENABLED
                    || super::ap_syscall::ipc::ENABLED
                {
                    super::ap_wake::bnix_ap_wake_gate
                } else {
                    super::apic::bnix_apic_probe_gate
                };
                (*probe)[super::apic::VECTOR as usize] = Gate::interrupt(gate, 0, 0);
                if super::ap_syscall::elf::TIMER_ENABLED {
                    (*probe)[super::apic::ELF_TIMER_VECTOR as usize] =
                        Gate::interrupt(super::ap_syscall::elf::bnix_ap_elf_timer_gate, 0, 0);
                }
                if super::ap_syscall::elf::FAULT_ENABLED {
                    (*probe)[6] =
                        Gate::interrupt(super::ap_syscall::elf::bnix_ap_elf_ud_gate, 0, 0);
                }
                (*probe)[super::apic::SPURIOUS_VECTOR as usize] =
                    Gate::interrupt(super::apic::bnix_apic_spurious_gate, 0, 0);
            }
        }
        DescriptorPointer {
            limit: (size_of::<[Gate; 256]>() - 1) as u16,
            base: probe.addr() as u64,
        }
    } else {
        idtr
    };
    // Freeze the BSP's user-visible feature floor before any secondary
    // CPU receives its private launch descriptor.
    #[cfg(not(feature = "vm-test"))]
    let policy = BootPolicy {
        fsgsbase: super::cpu::detect()?.fsgsbase,
        // The loader root is still active on the BSP. Only observe CPUID.
        protections: paging::user_capabilities(),
    };
    let stacks = guarded_stacks();
    for (ap_index, (slot, &lapic_id)) in boot
        .cpus()
        .iter()
        .enumerate()
        .filter(|&(slot, _)| slot != boot.bsp())
        .enumerate()
    {
        // SAFETY: The checked topology has at most AP_COUNT APs. This slot
        // has no other owner until the release. Its GDT and TSS never move.
        let slot_state = unsafe { CPUS.0.get().cast::<Cpu>().add(ap_index) };
        let stack_tops = core::array::from_fn(|index| stacks[ap_index * STACKS_PER_AP + index].1);
        // SAFETY: Only this BSP writes this slot before publication, with IRQs off.
        let gdt = unsafe { provision(slot_state, idtr, stack_tops, root, lapic_id, slot) };
        #[cfg(not(feature = "vm-test"))]
        // SAFETY: The BSP still exclusively owns this unpublished descriptor.
        // Its immutable policy accompanies the existing CPU release.
        unsafe {
            addr_of_mut!((*slot_state).boot_policy).write(policy);
        }
        IDENTITIES
            .reserve(slot, gdt)
            .map_err(|_| "AP descriptor reservation failed")?;
        #[cfg(feature = "vm-test")]
        if super::ap_ring3::ENABLED && ap_index == 0 {
            super::ap_ring3::designate(lapic_id);
        }
        if !CONTROL[slot].publish(slot, REGISTER_ENTRY) {
            return Err("AP registration control queue already owned");
        }
        // SAFETY: The loader root still maps the launch record, assembly entry,
        // private stack and boot payload. Each slot is released once.
        unsafe { boot.launch(slot, bnix_mp_enter, slot_state.addr() as u64)? };
        // SAFETY: The AP publishes atomics in this static slot; no mutable
        // reference to its data is retained across publication.
        let (phase, work) = unsafe {
            (
                &*addr_of!((*slot_state).phase),
                &*addr_of!((*slot_state).work),
            )
        };
        wait_control_retired(slot, REGISTER_ENTRY, phase)?;
        if !CONTROL[slot].publish(slot, RETIRE_BOOT) {
            return Err("AP retirement control queue publication failed");
        }
        wait_control_retired(slot, RETIRE_BOOT, phase)?;
        let mut arrived = false;
        for _ in 0..WAIT_SPINS {
            match phase.load(Ordering::Acquire) {
                READY if work.load(Ordering::Relaxed) == WORK_STEPS => {
                    arrived = true;
                    break;
                }
                0 => core::hint::spin_loop(),
                _ => return Err("AP hardware rendezvous failed"),
            }
        }
        if !arrived {
            return Err("AP hardware rendezvous timed out");
        }
    }
    let count = boot.cpus().len();
    let aps = count - 1;
    let registered = IDENTITIES.active_count();
    let entry_registered = super::syscall::parked_ap_entries();
    if registered != count
        || entry_registered != aps
        || native_bsp_slot() != Some(NativeCpuSlot(bsp_slot))
    {
        return Err("final CPU registration disagrees with boot topology");
    }
    super::serial::line(format_args!(
        "BNIX_CPU_REGISTRY_OK cpus={count} bsp_slot={bsp_slot} registered={registered} ap_rsp0={aps} native_owners=1"
    ));
    super::serial::line(format_args!(
        "BNIX_SMP_ONLINE cpus={count} aps={aps} work={aps} guards={count}"
    ));
    let jobs = aps * 2;
    let generations = if aps == 0 { 0 } else { RETIRE_BOOT };
    let report = |policy: core::fmt::Arguments<'_>| {
        super::serial::line(format_args!(
            "BNIX_AP_ENTRY_REGISTRY_OK cpus={count} aps={aps} registered={entry_registered} jobs={jobs} generations={generations} retired={jobs} native_owners=1 irq=masked{policy}"
        ));
    };
    if cfg!(feature = "vm-test") || aps == 0 {
        report(format_args!(""));
    } else {
        // Each retired control pair includes the AP's local policy readback.
        report(format_args!(
            " fxsave={entry_registered} tls=clear policy=matched protection_readbacks={entry_registered} dormant_msrs={entry_registered}"
        ));
    }
    Ok(())
}

fn wait_control_retired(
    slot: usize,
    generation: u64,
    phase: &AtomicU32,
) -> Result<(), &'static str> {
    for _ in 0..WAIT_SPINS {
        if CONTROL[slot].retired(slot, generation) {
            return Ok(());
        }
        if phase.load(Ordering::Acquire) == FAILED {
            return Err("AP control job failed");
        }
        core::hint::spin_loop();
    }
    Err("AP control job retirement timed out")
}

#[cfg(not(feature = "vm-test"))]
fn boot_policy(slot: usize, lapic: u32) -> Option<BootPolicy> {
    let index = secondary_route(slot, lapic)?.secondary_index()?;
    let cpu = CPUS.0.get().cast::<Cpu>().wrapping_add(index);
    // SAFETY: The confirmed secondary's dense descriptor was published
    // before launch and this field has no writer after the release.
    Some(unsafe { (*cpu).boot_policy })
}

fn run_boot_control(slot: usize, lapic: u32, root: u64, rsp0: u64) -> bool {
    let queue = &CONTROL[slot];
    let foreign = (slot + 1) % MAX_CPUS;
    let Some(route) = secondary_route(slot, lapic) else {
        return false;
    };
    if paging::root() != root
        || !paging::interrupts_disabled()
        || queue.claim(foreign, REGISTER_ENTRY)
        || !queue.claim(slot, REGISTER_ENTRY)
        || queue.claim(slot, REGISTER_ENTRY)
        || !queue.running(slot, REGISTER_ENTRY)
    {
        return false;
    }
    let Ok(features) = super::cpu::detect() else {
        return false;
    };
    #[cfg(not(feature = "vm-test"))]
    let Some(policy) = boot_policy(slot, lapic) else {
        return false;
    };
    #[cfg(not(feature = "vm-test"))]
    if !super::user::init_parked_state(policy.fsgsbase, features.fsgsbase)
        || !paging::apply_user_policy(policy.protections)
    {
        return false;
    }
    #[cfg(feature = "vm-test")]
    let _ = features; // VM jobs retain their scoped, profile-specific FP setup.
    if !super::syscall::register_parked_ap(slot, lapic, rsp0, STACK_BYTES as u64)
        || !queue.retire(slot, REGISTER_ENTRY)
        || queue.retire(slot, REGISTER_ENTRY)
    {
        return false;
    }
    // The first release authorizes the BSP to publish the exact successor.
    // Only this AP can claim it; the bounded spin is boot-only with IF clear.
    if !(0..WAIT_SPINS).any(|_| {
        let claimed = queue.claim(slot, RETIRE_BOOT);
        if !claimed {
            core::hint::spin_loop();
        }
        claimed
    }) || queue.claim(slot, REGISTER_ENTRY)
        || queue.claim(foreign, RETIRE_BOOT)
        || queue.claim(slot, RETIRE_BOOT)
        || queue.retire(slot, REGISTER_ENTRY)
        || paging::root() != root
        || route
            .parked_index(
                paging::interrupts_disabled(),
                || super::syscall::parked_ap_entry_valid(slot, lapic, rsp0, STACK_BYTES as u64),
                || queue.running(slot, RETIRE_BOOT),
            )
            .is_none()
    {
        return false;
    }
    #[cfg(not(feature = "vm-test"))]
    if !super::user::idle_extended_state(policy.fsgsbase)
        || !paging::user_policy_confirmed(policy.protections)
    {
        return false;
    }
    // This read-only local hardware observation grants no interrupt owner.
    // Unsupported APIC modes or PAT leave observational authority unavailable.
    super::local_apic::observe_cpu(slot, lapic, false);
    queue.retire(slot, RETIRE_BOOT)
}

/// Recover the local supervisor root only while the AP retains its published
/// parking IDT. Without a LAPIC mapping the 32-vector parked IDT is expected.
/// Neither descriptor is a native process-entry IDT.
#[cfg(not(feature = "vm-test"))]
pub(super) fn parked_control_root(slot: usize, lapic: u32) -> Option<u64> {
    let index = secondary_route(slot, lapic)?.secondary_index()?;
    let cpu = CPUS.0.get().cast::<Cpu>().wrapping_add(index);
    // SAFETY: The confirmed dense descriptor contains the immutable root and
    // supervisor IDT published once by the BSP before launch.
    let (root, expected) = unsafe { ((*cpu).root, (*cpu).idtr) };
    let mut actual = DescriptorPointer::EMPTY;
    // SAFETY: SIDT writes only the local descriptor buffer at CPL0.
    unsafe { asm!("sidt [{}]", in(reg) &mut actual, options(nostack, preserves_flags)) };
    (paging::interrupts_disabled()
        && paging::root() == root
        && paging::protections_enabled()
        && actual.base == expected.base
        && actual.limit == expected.limit)
        .then_some(root)
}

/// Check the parked AP's actual native resources even in its supervisor
/// interrupt handler. All observations are local registers, immutable AP
/// descriptors or acquire loads. This path cannot lock, wait or publish a task.
#[cfg(not(feature = "vm-test"))]
pub(super) fn idle_timer_entry(slot: usize, lapic: u32, root: u64) -> bool {
    if !paging::interrupts_disabled() || paging::root() != root {
        return false;
    }
    let Some((rsp0, bytes)) = registered_ap_rsp0(slot, lapic) else {
        return false;
    };
    let Some(policy) = boot_policy(slot, lapic) else {
        return false;
    };
    // The scratch check independently verifies the registered supervisor
    // CR3 and IDTR, local syscall controls and absence of a native context.
    super::syscall::parked_ap_entry_valid(slot, lapic, rsp0, bytes)
        && super::user::idle_extended_state(policy.fsgsbase)
        && paging::user_policy_confirmed(policy.protections)
}

/// Validate the registered same-CPL AP main stack and the immutable local
/// timer IDT. The separate TSS RSP0 remains validated by the entry owner.
#[cfg(not(feature = "vm-test"))]
pub(super) fn normal_timer_stack_valid(slot: usize, lapic: u32, top: u64, bytes: u64) -> bool {
    let Some(ap_index) = secondary_route(slot, lapic).and_then(Route::secondary_index) else {
        return false;
    };
    if bytes != STACK_BYTES as u64 || !paging::interrupts_disabled() {
        return false;
    }
    let (guard, expected_top) = guarded_stacks()[ap_index * STACKS_PER_AP];
    let mut idtr = DescriptorPointer::EMPTY;
    // SAFETY: SIDT reads the actual local descriptor in CPL0.
    unsafe { asm!("sidt [{}]", in(reg) &mut idtr, options(nostack, preserves_flags)) };
    expected_top == top
        && top.checked_sub(guard) == Some((PAGE_BYTES + STACK_BYTES) as u64)
        && (guard + PAGE_BYTES as u64..top).contains(&paging::stack_pointer())
        && idtr.base == TIMER_IDT.0.get().addr() as u64
        && idtr.limit == (size_of::<[Gate; 256]>() - 1) as u16
}

#[cfg(not(feature = "vm-test"))]
pub(super) fn timer_control_owned(slot: usize, lapic: u32, generation: u64) -> bool {
    registered_ap(slot, lapic)
        && match generation {
            TIMER_CONTROL => CONTROL[slot].pair_running(slot, generation),
            PARKED_HANDOFF => CONTROL[slot].parked_running(slot, generation),
            DIRECTED_WAKE => {
                directed_destination(NATIVE_BSP.load(Ordering::Acquire), slot)
                    && CONTROL[slot].wake_owner(slot, generation)
            }
            IDLE_WAKE | FIRST_ALIAS | SECOND_ALIAS => {
                directed_destination(NATIVE_BSP.load(Ordering::Acquire), slot)
                    && CONTROL[slot].owns_idle(slot, generation)
            }
            round if round > SECOND_ALIAS && u32::try_from(round).is_ok() => {
                // A reusable vector is never a fresh authority. Registration,
                // sealed boot root and both immutable payloads must still agree.
                directed_destination(NATIVE_BSP.load(Ordering::Acquire), slot)
                    && CONTROL[slot].owns_idle(slot, generation)
                    && PROBE_FLUSH.sealed_peer(slot, paging::root()) == Some(lapic)
                    && ALIASES.applied_count(slot, lapic, paging::root()) == Some(2)
            }
            _ => false,
        }
}

/// Select by firmware slot order, not a presumed LAPIC number. Both peers
/// have already checked that the secondary belongs to the full dense set.
#[cfg(not(feature = "vm-test"))]
pub(super) fn directed_destination(bsp: usize, slot: usize) -> bool {
    bsp < MAX_CPUS && slot == usize::from(bsp == 0)
}

#[cfg(not(feature = "vm-test"))]
fn bounded_wait(ready: impl Fn() -> bool) -> bool {
    (0..TIMER_WAIT).any(|_| {
        let success = ready();
        if !success {
            core::hint::spin_loop();
        }
        success
    })
}

#[cfg(not(feature = "vm-test"))]
pub(super) fn claim_directed_send(slot: usize, pulse: Pulse) -> bool {
    let Some(owner) = native_bsp_slot() else {
        return false;
    };
    paging::interrupts_disabled()
        && directed_destination(owner.index(), slot)
        && match pulse {
            Pulse::Wake => CONTROL[slot].begin_send(slot, DIRECTED_WAKE),
            Pulse::Repeat | Pulse::AliasFirst | Pulse::AliasSecond => {
                CONTROL[slot].begin_idle_send(slot, pulse.generation())
            }
            _ => false,
        }
}

#[cfg(not(feature = "vm-test"))]
pub(super) fn directed_send_observed(slot: usize) -> bool {
    CONTROL[slot].sent(slot, DIRECTED_WAKE)
}

/// Release the exact armed listener. From this point the AP does not poll
/// the BSP's command state: either the physical IPI or the local deadline
/// will resume the supervisor at its registered CLI.
#[cfg(not(feature = "vm-test"))]
pub(super) fn arm_idle_receiver(slot: usize, lapic: u32, pulse: Pulse) -> bool {
    let generation = pulse.generation();
    paging::interrupts_disabled()
        && timer_control_owned(slot, lapic, generation)
        && match pulse {
            Pulse::Repeat => true,
            Pulse::AliasFirst | Pulse::AliasSecond => {
                ALIASES.pending(slot, lapic, paging::root(), generation)
            }
            Pulse::Recall(_) => generation > SECOND_ALIAS,
            _ => false,
        }
        && CONTROL[slot].arm_idle(slot, generation)
}

#[cfg(not(feature = "vm-test"))]
pub(super) fn idle_send_authorized(slot: usize, pulse: Pulse) -> bool {
    CONTROL[slot].idle_command_live(slot, pulse.generation())
}

/// Only the verified target reaches this point, after masking every local
/// source and clearing stale requests. It stays IF=0 through ICR completion.
#[cfg(not(feature = "vm-test"))]
pub(super) fn wait_for_directed_send(slot: usize, lapic: u32) -> bool {
    let queue = &CONTROL[slot];
    if !paging::interrupts_disabled()
        || !timer_control_owned(slot, lapic, DIRECTED_WAKE)
        || !queue.listen(slot, DIRECTED_WAKE)
    {
        return false;
    }
    if bounded_wait(|| directed_send_observed(slot)) {
        return true;
    }
    // Do not open IF or restart polling if the last observation lost the
    // race. A send already authorized cannot be reported as undelivered.
    queue.expire_listener(slot, DIRECTED_WAKE);
    false
}

#[cfg(not(feature = "vm-test"))]
fn wake_after_handoff(
    boot: &Boot,
    slot: usize,
    tables: &crate::memory::paging::Tables,
) -> Result<(), &'static str> {
    let queue = &CONTROL[slot];
    if !control::Queue::offer_after_handoff(
        &CONTROL[..boot.cpus().len()],
        boot.bsp(),
        slot,
        DIRECTED_WAKE,
    ) || !bounded_wait(|| {
        queue.listening(slot, DIRECTED_WAKE) || queue.expired(slot, DIRECTED_WAKE)
    }) || !queue.listening(slot, DIRECTED_WAKE)
    {
        return Err("directed wake target not armed after parked handoff");
    }
    local_apic_timer::send(boot, slot, Pulse::Wake)?;
    if !queue.issued(slot, DIRECTED_WAKE)
        || !bounded_wait(|| {
            queue.observed_wake_done(slot, DIRECTED_WAKE) || queue.expired(slot, DIRECTED_WAKE)
        })
        || !queue.observed_wake_done(slot, DIRECTED_WAKE)
        || !paging::interrupts_disabled()
    {
        return Err("directed wake did not retire on its registered CPU");
    }
    let (deliveries, eois) = local_apic_timer::counts(slot, Pulse::Wake);
    if (deliveries, eois) != (1, 1) {
        return Err("directed wake lacks the exact frame and EOI");
    }
    // UART output must not consume the receiver's local deadline. Even a
    // failed successor leaves the exact earlier generation independently true.
    let successor = repeat_after_wake(boot, slot);
    // Advance only from a fully joined generation six. Both subsequent
    // masked receive windows are bounded, so postpone all serial output.
    let aliases = successor
        .as_ref()
        .ok()
        .map(|_| deliver_aliases(boot, slot, tables));
    // Sample before UART latency, but preserve the proven generation 5 prefix.
    // A negative sample cannot exclude a later IRQ on the receiver.
    let watchdog = successor
        .is_err()
        .then(|| usize::from(local_apic_timer::watchdog_acknowledged(slot)));
    let cpus = boot.cpus().len();
    let aps = cpus - 1;
    let id = boot.cpus()[slot];
    super::serial::line(format_args!(
        "BNIX_AP_DIRECTED_WAKE_OK cpus={cpus} aps={aps} generation=5 target_slot={slot} target_lapic={id} deliveries={deliveries} eois={eois} frames=guarded lvt=masked if=masked routes=unchanged user_owners=1"
    ));
    if let Some(observed) = watchdog {
        super::serial::line(format_args!(
            "BNIX_AP_REPEAT_WAKE_FAILURE generation=6 target_slot={slot} watchdog_eoi_observed={observed}"
        ));
    }
    let (deliveries, eois) = successor?;
    super::serial::line(format_args!(
        "BNIX_AP_REPEAT_WAKE_OK cpus={cpus} aps={aps} generation=6 target_slot={slot} target_lapic={id} deliveries={deliveries} eois={eois} frames=guarded idle=sti-hlt-cli watchdog=masked if=masked joined=1 routes=unchanged user_owners=1"
    ));
    let proof = aliases.ok_or("missing successor authorization")??;
    super::serial::line(format_args!(
        "BNIX_AP_ALIAS_WITHDRAW_OK cpus={cpus} aps={aps} target_slot={slot} target_lapic={id} generations=7,8 commands=2 irq_frames={} eois={} invlpg={} acknowledged={} root=kernel aliases=heap-direct idle=sti-hlt-cli lvt=masked irq=masked user_owners=1",
        proof.frames, proof.eois, proof.applied, proof.applied
    ));
    Ok(())
}

#[cfg(not(feature = "vm-test"))]
struct AliasProof {
    frames: usize,
    eois: usize,
    applied: usize,
}

#[cfg(not(feature = "vm-test"))]
fn deliver_aliases(
    boot: &Boot,
    slot: usize,
    tables: &crate::memory::paging::Tables,
) -> Result<AliasProof, &'static str> {
    let lapic = boot.cpus()[slot];
    let queue = &CONTROL[slot];
    let root = paging::root();
    let pages = tables
        .retired_heap_aliases()
        .map_err(|_| "heap direct aliases are not revoked")?;
    if !queue.idle_joined(slot, IDLE_WAKE)
        || !local_apic_timer::retired(slot, Pulse::Repeat)
        || !ALIASES.publish(slot, lapic, root, pages)
    {
        return Err("heap alias publication lacks its exact idle predecessor");
    }
    let mut evidence = AliasProof {
        frames: 0,
        eois: 0,
        applied: 0,
    };
    for (pulse, prior) in [
        (Pulse::AliasFirst, Pulse::Repeat),
        (Pulse::AliasSecond, Pulse::AliasFirst),
    ] {
        let generation = pulse.generation();
        if !paging::interrupts_disabled()
            || !paging::local_root_flush_enabled()
            || paging::root() != root
            || !local_apic_timer::retired(slot, prior)
            || !ALIASES.pending(slot, lapic, root, generation)
            || !queue.offer_alias(slot, generation)
        {
            return Err("heap alias offer lacks its exact local predecessor");
        }
        if !bounded_wait(|| {
            queue.idle_ready(slot, generation) || queue.idle_failed(slot, generation)
        }) || !queue.idle_ready(slot, generation)
        {
            queue.expire_joined_offer(slot, generation);
            queue.expire_idle(slot, generation);
            return Err("heap alias receiver not ready");
        }
        if let Err(error) = local_apic_timer::send(boot, slot, pulse) {
            queue.expire_idle(slot, generation);
            return Err(error);
        }
        if !queue.idle_sent(slot, generation)
            || !bounded_wait(|| {
                queue.idle_joined(slot, generation) || queue.idle_failed(slot, generation)
            })
            || !queue.idle_joined(slot, generation)
            || !paging::interrupts_disabled()
            || paging::root() != root
            || !paging::local_root_flush_enabled()
            || !local_apic_timer::retired(slot, pulse)
            || ALIASES.applied_count(slot, lapic, root) != Some(evidence.applied + 1)
        {
            queue.expire_idle(slot, generation);
            return Err("heap alias invalidation unconfirmed; no restart");
        }
        let (frames, eois) = local_apic_timer::counts(slot, pulse);
        if (frames, eois) != (1, 1) {
            return Err("heap alias IRQ receipt missing");
        }
        evidence.frames += frames;
        evidence.eois += eois;
        evidence.applied += 1;
    }
    Ok(evidence)
}

#[cfg(not(feature = "vm-test"))]
fn repeat_after_wake(boot: &Boot, slot: usize) -> Result<(usize, usize), &'static str> {
    let queue = &CONTROL[slot];
    if !queue.offer_idle(slot, IDLE_WAKE)
        || !bounded_wait(|| queue.idle_ready(slot, IDLE_WAKE) || queue.idle_failed(slot, IDLE_WAKE))
        || !queue.idle_ready(slot, IDLE_WAKE)
    {
        return Err(queue
            .idle_failure(slot, IDLE_WAKE)
            .unwrap_or("post-wake sender could not establish READY within its bound"));
    }
    local_apic_timer::send(boot, slot, Pulse::Repeat)?;
    if !queue.idle_sent(slot, IDLE_WAKE)
        || !bounded_wait(|| {
            queue.idle_joined(slot, IDLE_WAKE) || queue.idle_failed(slot, IDLE_WAKE)
        })
        || !queue.idle_joined(slot, IDLE_WAKE)
        || !paging::interrupts_disabled()
    {
        return Err(queue
            .idle_failure(slot, IDLE_WAKE)
            .unwrap_or("post-wake sender and receiver did not join"));
    }
    let evidence = local_apic_timer::counts(slot, Pulse::Repeat);
    if evidence != (1, 1) {
        return Err("post-wake directed receipt incomplete");
    }
    Ok(evidence)
}

#[cfg(not(feature = "vm-test"))]
fn wait_timer_outcome(slot: usize) -> Result<u32, &'static str> {
    for _ in 0..TIMER_WAIT {
        let status = TIMER_OUTCOME[slot].load(Ordering::Acquire);
        if status != 0 {
            return Ok(status);
        }
        core::hint::spin_loop();
    }
    Err("AP timer control acknowledgement timed out")
}

/// Transfer an immutable snapshot of the completed firmware population to
/// the ordinary scheduler. Descriptor identities are immutable after the
/// confirmed boot rendezvous. No second registration table is maintained.
#[cfg(not(feature = "vm-test"))]
pub(crate) fn scheduler_routes() -> Option<KernelRoutes<MAX_CPUS>> {
    let bsp = native_bsp_slot()?.index();
    let root = paging::root();
    let population = PROBE_FLUSH.sealed_population(bsp, local_xapic_id(true)?, root)?;
    let available = TIMER_RESOLUTION.load(Ordering::Acquire) == RESOLVE_AVAILABLE;
    IDENTITIES.kernel_routes(bsp, population, |slot| {
        available
            && TIMER_OUTCOME[slot].load(Ordering::Acquire) == TIMER_DELIVERED
            && local_apic_timer::counts(slot, Pulse::Rearm) == (1, 1)
            && if directed_destination(bsp, slot) {
                // Each alias offer consumed its predecessor's exact join.
                // The terminal receipt must include both local operations.
                PROBE_FLUSH.sealed_peer(slot, root).is_some_and(|lapic| {
                    ALIASES.joined_for(&CONTROL[slot], slot, lapic, root)
                })
                    && local_apic_timer::counts(slot, Pulse::Wake) == (1, 1)
                    && local_apic_timer::counts(slot, Pulse::Repeat) == (1, 1)
                    && local_apic_timer::counts(slot, Pulse::AliasFirst) == (1, 1)
                    && local_apic_timer::counts(slot, Pulse::AliasSecond) == (1, 1)
                    && local_apic_timer::retired(slot, Pulse::AliasSecond)
            } else {
                CONTROL[slot].acknowledged(slot, PARKED_HANDOFF)
                    && local_apic_timer::retired(slot, Pulse::Rearm)
                    && local_apic_timer::counts(slot, Pulse::Wake) == (0, 0)
                    && local_apic_timer::counts(slot, Pulse::Repeat) == (0, 0)
                    && local_apic_timer::counts(slot, Pulse::AliasFirst) == (0, 0)
                    && local_apic_timer::counts(slot, Pulse::AliasSecond) == (0, 0)
            }
            // Observe the task row only after acquiring the peer's terminal
            // queue receipt. This snapshot never grants a future execution.
            && crate::process::secondary_context_vacant(slot, bsp)
    })
}

#[cfg(not(feature = "vm-test"))]
static PROBE_FLUSH: boot_tlb::Barrier<MAX_CPUS> = boot_tlb::Barrier::new();

/// Before timers or IF-enabled parking, every boot AP can poll exactly once.
/// This command does not require a directed IPI or grant later wake authority.
#[cfg(not(feature = "vm-test"))]
fn serve_probe_flush(slot: usize, lapic: u32, root: u64) -> bool {
    let valid = || {
        parked_control_root(slot, lapic) == Some(root)
            && paging::local_root_flush_enabled()
            && CONTROL[slot].retired(slot, RETIRE_BOOT)
    };
    valid()
        && bounded_wait(|| PROBE_FLUSH.posted())
        && PROBE_FLUSH.serve(slot, lapic, root, |window, direct| {
            if !valid() {
                return false;
            }
            // Both are dead leaves of the same probe frame. INVLPG uses
            // their addresses only. Neither alias is ever accessed by an AP.
            paging::invalidate(window);
            paging::invalidate(direct);
            valid()
        })
}

/// The BSP has detached the window and its old direct alias, retaining
/// every frame. A timeout may leave a claimed target; it forbids all reuse.
#[cfg(not(feature = "vm-test"))]
pub(crate) fn flush_boot_probe(
    boot: &Boot,
    root: u64,
    window: u64,
    direct: u64,
) -> Result<usize, &'static str> {
    let ids = boot.cpus();
    let bsp = boot.bsp();
    let Some(&lapic) = ids.get(bsp) else {
        return Err("boot TLB topology excludes BSP");
    };
    let valid = || {
        paging::interrupts_disabled()
            && paging::root() == root
            && paging::local_root_flush_enabled()
            && native_bsp_slot() == Some(NativeCpuSlot(bsp))
            && local_xapic_id(true) == Some(lapic)
            && IDENTITIES.active_count() == ids.len()
    };
    if !valid() || !PROBE_FLUSH.publish(ids, bsp, root, window, direct) {
        return Err("boot TLB target publication refused");
    }
    let confirmed = bounded_wait(|| PROBE_FLUSH.wait_done(ids.len() - 1)) && valid();
    if confirmed && let Some(count) = PROBE_FLUSH.seal(ids, bsp) {
        return Ok(count);
    }
    PROBE_FLUSH.fail();
    Err("boot TLB invalidation unconfirmed; probe frames retained")
}

/// Resolve all dormant AP bootstrap waits after live firmware topology has
/// either qualified the xAPIC mapping or explicitly failed closed.
#[cfg(not(feature = "vm-test"))]
pub(crate) fn complete_timer_boot(
    boot: &Boot,
    tables: &crate::memory::paging::Tables,
) -> Result<(), &'static str> {
    if native_bsp_slot().map(NativeCpuSlot::index) != Some(boot.bsp())
        || !paging::interrupts_disabled()
        || TIMER_RESOLUTION.load(Ordering::Acquire) != 0
    {
        return Err("AP timer control requires the unique masked BSP");
    }
    let cpus = boot.cpus().len();
    let aps = cpus - 1;
    if aps == 0 {
        TIMER_RESOLUTION.store(RESOLVE_UNAVAILABLE, Ordering::Release);
        super::serial::line(format_args!(
            "BNIX_AP_TIMER_OWNER_SKIP cpus={cpus} aps=0 reason=no-ap"
        ));
        return Ok(());
    }
    let owners = || (0..cpus).filter(|&slot| slot != boot.bsp());
    // Every owner retired both registration jobs under its published policy.
    // Compare the actual BSP readback to that same immutable launch snapshot
    // before resolving either local timers or authority-unavailable parking.
    if aps > AP_COUNT {
        return Err("AP policies exceed the descriptor capacity");
    }
    for index in 0..aps {
        let cpu = CPUS.0.get().cast::<Cpu>().wrapping_add(index);
        // SAFETY: The BSP published exactly one immutable policy per dense
        // secondary descriptor. Handoff is complete and no AP writes it.
        if !paging::user_policy_confirmed(unsafe { (*cpu).boot_policy.protections }) {
            return Err("BSP/AP supervisor protection policy disagreement");
        }
    }
    if super::local_apic::observation().is_none() {
        TIMER_RESOLUTION.store(RESOLVE_UNAVAILABLE, Ordering::Release);
        let mut skipped = 0;
        for slot in owners() {
            match wait_timer_outcome(slot)? {
                TIMER_SKIPPED => skipped += 1,
                TIMER_TIMEOUT => {} // This AP already parked before resolution.
                _ => return Err("AP did not acknowledge authority-unavailable parking"),
            }
        }
        if skipped == aps {
            super::serial::line(format_args!(
                "BNIX_AP_TIMER_OWNER_SKIP cpus={cpus} aps={aps} reason=authority-unavailable"
            ));
        } else {
            super::serial::line(format_args!(
                "BNIX_AP_TIMER_OWNER_UNAVAILABLE cpus={cpus} aps={aps} deliveries=0 reason=early-park"
            ));
        }
        return Ok(());
    }
    // Publish both grants before the common timer release. Each AP can
    // rearm immediately after parking the first shot. It never waits for
    // the BSP to finish its serial inspection of an earlier slot.
    for slot in owners() {
        if !CONTROL[slot].offer_pair(slot, TIMER_CONTROL) {
            // No AP can claim before the global release. Cancel every grant
            // already queued by this failed publication before parking APs.
            for prior in owners().take_while(|&prior| prior != slot) {
                assert!(CONTROL[prior].cancel_unclaimed(prior, TIMER_CONTROL));
            }
            TIMER_RESOLUTION.store(RESOLVE_UNAVAILABLE, Ordering::Release);
            return Err("AP timer control publication failed");
        }
    }
    TIMER_RESOLUTION.store(RESOLVE_AVAILABLE, Ordering::Release);
    let mut deliveries = 0;
    let mut eois = 0;
    for slot in owners() {
        match wait_timer_outcome(slot)? {
            // A successful AP publishes after claim. An AP can advance
            // RUNNING -> ACK -> expired while the BSP inspects other owners.
            // Read in that order so every parked peer keeps its timer proof.
            TIMER_DELIVERED
                if CONTROL[slot].parked_running(slot, PARKED_HANDOFF)
                    || CONTROL[slot].handoff_observed(slot, PARKED_HANDOFF) =>
            {
                let evidence = local_apic_timer::counts(slot, Pulse::Boot);
                if evidence != (1, 1) {
                    return Err("AP initial timer receipt incomplete");
                }
                deliveries += evidence.0;
                eois += evidence.1;
            }
            TIMER_UNAVAILABLE if CONTROL[slot].refused(slot, TIMER_CONTROL) => {}
            TIMER_TIMEOUT if CONTROL[slot].cancel_unclaimed(slot, TIMER_CONTROL) => {}
            _ => return Err("AP timer control retired with inconsistent ownership"),
        }
    }
    if deliveries == aps {
        super::serial::line(format_args!(
            "BNIX_AP_TIMER_OWNER_OK cpus={cpus} aps={aps} generation=3 deliveries={deliveries} eois={eois} frames=guarded lvt=masked if=masked routes=unchanged"
        ));
    } else {
        super::serial::line(format_args!(
            "BNIX_AP_TIMER_OWNER_UNAVAILABLE cpus={cpus} aps={aps} deliveries={deliveries} reason=local-check-failed"
        ));
    }

    // Wait even for a partial generation 3 population. The kernel cannot
    // leave a successful peer running while the BSP transfers scheduler state.
    let mut rearmed = 0;
    let mut second_eois = 0;
    for slot in owners() {
        if TIMER_OUTCOME[slot].load(Ordering::Acquire) != TIMER_DELIVERED {
            continue;
        }
        if !bounded_wait(|| CONTROL[slot].handoff_observed(slot, PARKED_HANDOFF)) {
            return Err("AP timer rearm and handoff timed out");
        }
        let evidence = local_apic_timer::counts(slot, Pulse::Rearm);
        if evidence != (1, 1) {
            return Err("AP rearm timer receipt incomplete");
        }
        rearmed += evidence.0;
        second_eois += evidence.1;
    }
    let target = owners().next().ok_or("directed wake has no secondary")?;
    if rearmed == aps {
        super::serial::line(format_args!(
            "BNIX_AP_TIMER_REARM_OK cpus={cpus} aps={aps} generation=4 deliveries={rearmed} eois={second_eois} frames=guarded lvt=masked if=masked routes=unchanged"
        ));
        super::serial::line(format_args!(
            "BNIX_AP_PARKED_HANDOFF_OK cpus={cpus} aps={aps} generation=4 acknowledged={rearmed} irq=masked user_owners=1"
        ));
        wake_after_handoff(boot, target, tables)?;
    } else if TIMER_OUTCOME[target].load(Ordering::Acquire) == TIMER_DELIVERED
        && !CONTROL[target].skip_wake(target, DIRECTED_WAKE)
        && !CONTROL[target].expired(target, DIRECTED_WAKE)
    {
        return Err("incomplete AP cohort could not seal its skipped wake");
    }
    Ok(())
}

#[cfg(not(feature = "vm-test"))]
fn run_timer_control(slot: usize, lapic: u32, root: u64, rsp0: u64, top: u64) {
    let resolution = (0..TIMER_WAIT).find_map(|_| {
        let resolution = TIMER_RESOLUTION.load(Ordering::Acquire);
        if resolution != 0 {
            Some(resolution)
        } else {
            core::hint::spin_loop();
            None
        }
    });
    let Some(resolution) = resolution else {
        TIMER_OUTCOME[slot].store(TIMER_TIMEOUT, Ordering::Release);
        return;
    };
    if resolution == RESOLVE_UNAVAILABLE {
        assert!(paging::interrupts_disabled());
        TIMER_OUTCOME[slot].store(TIMER_SKIPPED, Ordering::Release);
        return;
    }
    let queue = &CONTROL[slot];
    let foreign = (slot + 1) % MAX_CPUS;
    if resolution != RESOLVE_AVAILABLE
        || queue.claim_pair(foreign, TIMER_CONTROL)
        || !queue.claim_pair(slot, TIMER_CONTROL)
        || queue.claim_pair(slot, TIMER_CONTROL)
        || queue.claim(slot, RETIRE_BOOT)
        || queue.cancel_unclaimed(slot, TIMER_CONTROL)
        || !timer_control_owned(slot, lapic, TIMER_CONTROL)
    {
        super::halt();
    }
    let Some(policy) = boot_policy(slot, lapic) else {
        super::halt();
    };
    let bytes = STACK_BYTES as u64;
    let parked = || {
        paging::root() == root
            && normal_timer_stack_valid(slot, lapic, top, bytes)
            && super::user::idle_extended_state(policy.fsgsbase)
            && paging::user_policy_confirmed(policy.protections)
            && super::syscall::parked_ap_entry_valid(slot, lapic, rsp0, bytes)
    };
    let delivered = parked() && local_apic_timer::run(slot, lapic, root, top, bytes, Pulse::Boot);
    if paging::root() != root
        || !paging::interrupts_disabled()
        || !queue.resolve_pair(slot, TIMER_CONTROL, delivered)
    {
        super::halt();
    }
    if !delivered {
        TIMER_OUTCOME[slot].store(TIMER_UNAVAILABLE, Ordering::Release);
        return;
    }
    if !queue.claim_parked(slot, PARKED_HANDOFF) || !parked() {
        super::halt();
    }
    // Publish the first independent receipt only after its controller was
    // restored. A failed successor cannot erase it or publish a parked ACK.
    TIMER_OUTCOME[slot].store(TIMER_DELIVERED, Ordering::Release);
    if !local_apic_timer::run(slot, lapic, root, top, bytes, Pulse::Rearm)
        || !parked()
        || !queue.acknowledge_parked(slot, PARKED_HANDOFF)
    {
        super::halt();
    }
    // Only the selected peer keeps a bounded IF-clear polling window across
    // the parked ACK. All other APs return directly to permanent masked halt.
    if !directed_destination(NATIVE_BSP.load(Ordering::Acquire), slot) {
        return;
    }
    let granted = bounded_wait(|| {
        queue.claim_wake(slot, DIRECTED_WAKE) || queue.skipped_wake(slot, DIRECTED_WAKE)
    });
    if !granted {
        // Bound the old ACK lifetime. A BSP that has just offered can no
        // longer acquire a live receiver by observing a stale grant.
        queue.expire_offer(slot, DIRECTED_WAKE);
        return;
    }
    if queue.skipped_wake(slot, DIRECTED_WAKE) {
        return;
    }
    if !parked()
        || !local_apic_timer::run(slot, lapic, root, top, bytes, Pulse::Wake)
        || !parked()
        || !queue.finish_wake(slot, DIRECTED_WAKE)
    {
        super::halt();
    }
    // Remain masked with the timer stopped until the sender has checked
    // generation five. There is still no poll between READY and STI/HLT.
    if !bounded_wait(|| queue.claim_idle(slot, IDLE_WAKE)) {
        queue.expire_idle_offer(slot, IDLE_WAKE);
        return;
    }
    let arrived = parked() && local_apic_timer::run(slot, lapic, root, top, bytes, Pulse::Repeat);
    if !parked() {
        super::halt();
    }
    if !arrived {
        // After the send claim this is an unconfirmed command, not a promise
        // of non-delivery. Neither failure phase may produce an owner route.
        queue.expire_idle(slot, IDLE_WAKE);
        return;
    }
    if !queue.idle_reparked(slot, IDLE_WAKE) {
        super::halt();
    }
    // Only this peer can accept the two immutable, supervisor-owned
    // translations. The sender joins both halves before offering a successor.
    for pulse in [Pulse::AliasFirst, Pulse::AliasSecond] {
        let generation = pulse.generation();
        if !bounded_wait(|| queue.claim_idle(slot, generation)) {
            queue.expire_joined_offer(slot, generation);
            return;
        }
        let exact = || {
            parked() && paging::local_root_flush_enabled() && idle_timer_entry(slot, lapic, root)
        };
        let arrived = exact()
            && ALIASES.pending(slot, lapic, root, generation)
            && local_apic_timer::run(slot, lapic, root, top, bytes, pulse);
        if !parked() {
            super::halt();
        }
        // No payload runs inside an IRQ. An ICR readback, timer expiry,
        // EOI without masked restoration or stale gate can never apply it.
        if !arrived
            || !local_apic_timer::retired(slot, pulse)
            || !queue.idle_command_live(slot, generation)
            || !exact()
            || !ALIASES.apply(slot, lapic, root, generation, |direct| {
                paging::invalidate(direct);
                exact() && queue.idle_command_live(slot, generation)
            })
        {
            queue.expire_idle(slot, generation);
            return;
        }
        if !queue.alias_reparked(slot, generation) {
            super::halt();
        }
    }
}

fn parked_gate(vector: usize) -> Gate {
    let ist = match vector {
        8 => 1,
        2 => 2,
        18 => 3,
        _ => 0,
    };
    Gate::interrupt(bnix_mp_stop, ist, 0)
}

/// Populate independent per-CPU descriptors while the BSP owns the slot.
unsafe fn provision(
    cpu: *mut Cpu,
    idtr: DescriptorPointer,
    stack_tops: [u64; STACKS_PER_AP],
    root: u64,
    lapic_id: u32,
    topology_slot: usize,
) -> u64 {
    let [boot, df, nmi, mc, rsp0] = stack_tops;
    // SAFETY: The caller owns this aligned, writable, unlaunched slot.
    unsafe {
        let tss = addr_of_mut!((*cpu).tss).cast::<u8>();
        for (offset, top) in [(TSS_RSP0_OFFSET, rsp0), (36, df), (44, nmi), (52, mc)] {
            tss.add(offset).cast::<u64>().write_unaligned(top);
        }
        tss.add(102).cast::<u16>().write_unaligned(TSS_BYTES as u16);
        let gdt = addr_of_mut!((*cpu).gdt);
        gdt.write(entry_layout::provision(tss.addr() as u64, AP_RING3));
        addr_of_mut!((*cpu).stack_top).write(boot);
        addr_of_mut!((*cpu).rsp0).write(rsp0);
        addr_of_mut!((*cpu).topology_slot).write(topology_slot);
        addr_of_mut!((*cpu).root).write(root);
        addr_of_mut!((*cpu).gdtr).write(DescriptorPointer {
            limit: entry_layout::LIMIT,
            base: gdt.addr() as u64,
        });
        addr_of_mut!((*cpu).idtr).write(idtr);
        addr_of_mut!((*cpu).lapic_id).write(lapic_id);
        gdt.addr() as u64
    }
}

fn local_xapic_id(bsp: bool) -> Option<u32> {
    const APIC_BASE: u32 = 0x1b;
    // SAFETY: The x86-64 CPU exposes CPUID leaf 1.
    let leaf = unsafe { __cpuid(1) };
    if leaf.edx & (1 << 9) == 0 {
        return None;
    }
    let low: u32;
    // SAFETY: CPUID reports APIC support, so IA32_APIC_BASE exists at CPL0.
    unsafe {
        asm!("rdmsr", in("ecx") APIC_BASE, out("eax") low, out("edx") _, options(nomem, nostack, preserves_flags));
    }
    let expected = (1 << 11) | if bsp { 1 << 8 } else { 0 };
    (low & ((1 << 11) | (1 << 10) | (1 << 8)) == expected).then_some(leaf.ebx >> 24)
}

#[unsafe(no_mangle)]
extern "C" fn bnix_mp_main(cpu: *const Cpu) -> ! {
    // SAFETY: The assembly entry acquired its BSP-initialized slot via
    // Limine. This AP sees its own live, now hardware-loaded descriptors.
    // The packed TSS contains a possibly unaligned RSP0 at its fixed offset.
    let (stack_top, root, lapic_id, gdtr, idtr, phase, work, rsp0, tss_rsp0, topology_slot) = unsafe {
        (
            (*cpu).stack_top,
            (*cpu).root,
            (*cpu).lapic_id,
            (*cpu).gdtr,
            (*cpu).idtr,
            &*addr_of!((*cpu).phase),
            &*addr_of!((*cpu).work),
            (*cpu).rsp0,
            addr_of!((*cpu).tss)
                .cast::<u8>()
                .add(TSS_RSP0_OFFSET)
                .cast::<u64>()
                .read_unaligned(),
            (*cpu).topology_slot,
        )
    };
    let stack_live = (stack_top - STACK_BYTES as u64..stack_top).contains(&paging::stack_pointer());
    let mut actual_gdtr = DescriptorPointer::EMPTY;
    let mut actual_idtr = DescriptorPointer::EMPTY;
    let tr: u16;
    // SAFETY: These reads are available at CPL0 and write only the declared
    // local descriptor buffers. They leave interrupt state unchanged.
    unsafe {
        asm!("sgdt [{}]", in(reg) &mut actual_gdtr, options(nostack, preserves_flags));
        asm!("sidt [{}]", in(reg) &mut actual_idtr, options(nostack, preserves_flags));
        asm!("str {0:x}", out(reg) tr, options(nomem, nostack, preserves_flags));
    }
    let handoff_valid = stack_live
        && rsp0.abs_diff(stack_top) >= STACK_BYTES as u64 + PAGE_BYTES as u64
        && tss_rsp0 == rsp0
        && paging::interrupts_disabled()
        && local_xapic_id(false) == Some(lapic_id)
        && actual_gdtr.base == gdtr.base
        && actual_gdtr.limit == gdtr.limit
        && actual_idtr.base == idtr.base
        && actual_idtr.limit == idtr.limit
        && tr == TSS_SELECTOR;
    // SAFETY: The verified private stack and descriptor mappings stay valid
    // in both roots. The BSP built the new root before publishing this slot.
    if handoff_valid
        && unsafe { paging::activate(root) }.is_ok()
        && paging::root() == root
        && paging::protections_enabled()
        && paging::interrupts_disabled()
        && IDENTITIES.confirm(topology_slot, actual_gdtr.base).is_ok()
        && run_boot_control(topology_slot, lapic_id, root, rsp0)
    {
        for _ in 0..WORK_STEPS {
            work.fetch_add(1, Ordering::Relaxed);
        }
        phase.store(READY, Ordering::Release);
        #[cfg(not(feature = "vm-test"))]
        if serve_probe_flush(topology_slot, lapic_id, root) {
            run_timer_control(topology_slot, lapic_id, root, rsp0, stack_top);
        }
        #[cfg(feature = "vm-test")]
        if super::ap_native_test::ENABLED {
            super::ap_native_test::run_ap(
                topology_slot,
                lapic_id,
                root,
                rsp0,
                stack_top,
                STACK_BYTES as u64,
            );
            super::halt();
        } else if super::ap_syscall::ipc::ENABLED {
            super::ap_syscall::ipc::run_ap(
                topology_slot,
                lapic_id,
                root,
                rsp0,
                stack_top,
                STACK_BYTES as u64,
            );
            super::halt();
        } else if super::ap_syscall::elf::WAKE_ENABLED {
            super::ap_syscall::elf::run_wake_ap(
                topology_slot,
                lapic_id,
                root,
                rsp0,
                stack_top,
                STACK_BYTES as u64,
            );
            super::halt();
        } else if super::ap_syscall::elf::ENABLED {
            super::ap_syscall::elf::run_ap(topology_slot, lapic_id, root, rsp0);
        } else if super::ap_syscall::ENABLED {
            super::ap_syscall::run_ap(lapic_id, root, rsp0);
        } else if AP_RING3 {
            super::ap_ring3::run_ap(lapic_id, root, rsp0);
        }
        #[cfg(feature = "vm-test")]
        if super::smp_ipc_test::ENABLED {
            super::smp_ipc_test::run_ap(
                topology_slot,
                lapic_id,
                root,
                stack_top,
                STACK_BYTES as u64,
            );
            super::halt();
        } else if super::ap_wake::ENABLED {
            super::ap_wake::run_ap(lapic_id, stack_top, STACK_BYTES as u64);
        } else if super::apic::ENABLED && !super::ap_ring3::QUEUE_TEST {
            super::apic::run_ap(lapic_id);
        }
        #[cfg(feature = "vm-test")]
        if super::smp_alloc_test::ENABLED {
            super::smp_alloc_test::run_ap(topology_slot, lapic_id, root);
            super::halt();
        }
        #[cfg(feature = "vm-test")]
        if super::smp_lock_test::ENABLED {
            super::smp_lock_test::run_ap(lapic_id);
        }
    } else {
        phase.store(FAILED, Ordering::Release);
    }
    super::halt()
}
