//! Ordinary classic xAPIC mapping and firmware observation, with no IRQ access.

use bnix_acpi::{Madt, routing::Candidate};
use core::arch::{asm, x86_64::__cpuid};
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use super::{mp, paging};
use crate::boot::mp::{Boot, MAX_CPUS};

mod policy;

pub(crate) const VIRTUAL_PAGE: u64 = 0xffff_fd80_0000_0000;
static MAPPED_BASE: AtomicU64 = AtomicU64::new(0);
static MAPPED_ROOT: AtomicU64 = AtomicU64::new(0);
static AGREEMENT: AtomicUsize = AtomicUsize::new(0);
static OBSERVED_BASE: AtomicU64 = AtomicU64::new(0);
static OBSERVED_CPUS: AtomicUsize = AtomicUsize::new(0);

pub(crate) struct Hardware {
    physical: u64,
    id: u32,
    bsp: bool,
}

impl Hardware {
    pub(crate) const fn physical(&self) -> u64 {
        self.physical
    }

    #[cfg(not(feature = "vm-test"))]
    pub(super) const fn id(&self) -> u32 {
        self.id
    }
}

pub(crate) fn detect(bsp: bool) -> Result<Hardware, &'static str> {
    const FEATURES: u32 = (1 << 5) | (1 << 9) | (1 << 16); // MSR, APIC, PAT.
    // SAFETY: Long mode has CPUID. The optional extended width leaf is read
    // only after confirming it is advertised.
    let (leaf, width) = unsafe {
        if __cpuid(0).eax < 1 || __cpuid(0x8000_0000).eax < 0x8000_0008 {
            return Err("xAPIC CPUID leaves unavailable");
        }
        (__cpuid(1), __cpuid(0x8000_0008).eax as u8)
    };
    if leaf.edx & FEATURES != FEATURES {
        return Err("xAPIC, MSR or PAT unavailable");
    }
    let low: u32;
    let high: u32;
    // SAFETY: CPUID confirmed the local APIC and MSR feature at CPL0. This
    // read never changes the controller mode or any interrupt routing.
    unsafe {
        asm!("rdmsr", in("ecx") 0x1b_u32, out("eax") low, out("edx") high,
        options(nomem, nostack, preserves_flags));
    }
    let physical = policy::decode_base(u64::from(high) << 32 | u64::from(low), width, bsp)?;
    if !paging::strong_uc_pat_slot() {
        return Err("PAT slot 3 is not uncacheable");
    }
    Ok(Hardware {
        physical,
        id: leaf.ebx >> 24,
        bsp,
    })
}

/// # Safety
/// The single BSP has installed and read back the exact hardware-selected
/// supervisor RW/NX strong-UC page in this permanent root, with no alias.
/// Call once before releasing any AP or creating any process root.
pub(crate) unsafe fn publish_mapping(hardware: Hardware, root: u64) {
    assert!(hardware.bsp && paging::interrupts_disabled() && root != 0);
    assert_eq!(MAPPED_BASE.load(Ordering::Acquire), 0);
    MAPPED_ROOT.store(root, Ordering::Relaxed);
    MAPPED_BASE.store(hardware.physical, Ordering::Release);
}

pub(crate) fn mapped_physical() -> u64 {
    MAPPED_BASE.load(Ordering::Acquire)
}

/// Record a local observation only after the registered CPU enters the final
/// kernel root with its interrupts masked. An unsupported AP does not become
/// an interrupt owner and does not prevent the existing parked boot policy.
pub(super) fn observe_cpu(slot: usize, id: u32, bsp: bool) -> bool {
    let base = mapped_physical();
    if slot >= MAX_CPUS
        || base == 0
        || paging::root() != MAPPED_ROOT.load(Ordering::Relaxed)
        || !paging::interrupts_disabled()
    {
        return false;
    }
    let local_owner = if bsp {
        mp::native_bsp_slot().map(mp::NativeCpuSlot::index) == Some(slot)
    } else {
        mp::registered_ap(slot, id)
    };
    if !local_owner
        || !detect(bsp).is_ok_and(|hardware| hardware.physical == base && hardware.id == id)
    {
        return false;
    }
    let bit = 1_usize << slot;
    AGREEMENT.fetch_or(bit, Ordering::Release) & bit == 0
}

pub(crate) struct Observation {
    pub(crate) physical: u64,
    pub(crate) cpus: usize,
}

/// Publish only an observational firmware agreement. The caller must have
/// checked the live snapshot's CPU set and exact mapping leaf under the
/// final kernel root. This supplies no authority to write controller MMIO.
/// # Safety
/// The validated live page-table leaf is the permanent mapping recorded by
/// `publish_mapping` and has no other alias; the MADT CPU set equals Limine.
pub(crate) unsafe fn publish_observation(
    madt: Madt<'_>,
    boot: &Boot,
) -> Result<Observation, &'static str> {
    let _candidate = Candidate::validate(madt).map_err(|_| "MADT routing candidate invalid")?;
    let cpus = boot.cpus().len();
    if !observe_cpu(boot.bsp(), boot.cpus()[boot.bsp()], true) {
        return Err("BSP xAPIC hardware observation unavailable");
    }
    let base = mapped_physical();
    if !policy::complete_agreement(
        base,
        madt.local_apic_address(),
        AGREEMENT.load(Ordering::Acquire),
        cpus,
    ) {
        return Err("MADT, mapping or CPU xAPIC hardware disagreement");
    }
    OBSERVED_CPUS.store(cpus, Ordering::Relaxed);
    OBSERVED_BASE
        .compare_exchange(0, base, Ordering::Release, Ordering::Relaxed)
        .map_err(|_| "xAPIC observation already published")?;
    observation().ok_or("xAPIC observation unavailable after publication")
}

pub(crate) fn observation() -> Option<Observation> {
    let physical = OBSERVED_BASE.load(Ordering::Acquire);
    if physical == 0 || paging::root() != MAPPED_ROOT.load(Ordering::Relaxed) {
        return None;
    }
    Some(Observation {
        physical,
        cpus: OBSERVED_CPUS.load(Ordering::Relaxed),
    })
}
