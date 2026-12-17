//! VM-only stress of one physically carved allocator shared by registered CPUs.

use super::{irq_lock::IrqLock, mp, paging, serial, timer::PreemptionTimer};
use crate::boot::mp::{Boot, MAX_CPUS};
use bnix_memory::{Extent, FRAME_BYTES, FrameAllocator, Plan, Region};
use core::arch::asm;
use core::hint::spin_loop;
use core::ptr::with_exposed_provenance_mut;
use core::slice::from_raw_parts_mut;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};

pub(crate) const ENABLED: bool =
    matches!(option_env!("BNIX_SMP_ALLOC_TEST"), Some(value) if matches!(value.as_bytes(), [b'1']));
const DATA: usize = 32;
const TOTAL: usize = DATA + 1;
const ROUNDS: u8 = 64;
const SPINS: usize = 30_000_000;
const BOOT_SPINS: usize = 250_000_000;

struct Pool {
    frames: FrameAllocator<'static>,
    addresses: [u64; TOTAL],
    owners: [Option<usize>; TOTAL],
    allocations: usize,
    frees: usize,
}

static POOL: IrqLock<Option<Pool>> = IrqLock::new(None);
static ARM: AtomicU8 = AtomicU8::new(0);
static ROOT: AtomicU64 = AtomicU64::new(0);
static HHDM: AtomicU64 = AtomicU64::new(0);
static ABORT: AtomicBool = AtomicBool::new(false);
static START: AtomicU8 = AtomicU8::new(0);
static RELEASE: AtomicU8 = AtomicU8::new(0);
static CONTENDED: [AtomicBool; MAX_CPUS] = [const { AtomicBool::new(false) }; MAX_CPUS];
static ALLOCATED: [AtomicU8; MAX_CPUS] = [const { AtomicU8::new(0) }; MAX_CPUS];
static FREED: [AtomicU8; MAX_CPUS] = [const { AtomicU8::new(0) }; MAX_CPUS];
static DONE: [AtomicBool; MAX_CPUS] = [const { AtomicBool::new(false) }; MAX_CPUS];
static RETIRED: [AtomicBool; MAX_CPUS] = [const { AtomicBool::new(false) }; MAX_CPUS];

fn wait(bound: usize, mut test: impl FnMut() -> bool) -> bool {
    for _ in 0..bound {
        if ABORT.load(Ordering::Acquire) {
            return false;
        }
        if test() {
            return true;
        }
        spin_loop();
    }
    false
}

fn quota(slot: usize, count: usize) -> usize {
    DATA / count + usize::from(slot < DATA % count)
}

pub(super) fn run_ap(slot: usize, id: u32, root: u64) {
    if slot >= MAX_CPUS {
        ABORT.store(true, Ordering::Release);
        return;
    }
    let result = ap_work(slot, id, root);
    if result {
        DONE[slot].store(true, Ordering::Release);
    } else {
        ABORT.store(true, Ordering::Release);
    }
    RETIRED[slot].store(true, Ordering::Release);
}

fn ap_work(slot: usize, id: u32, root: u64) -> bool {
    let ready = wait(BOOT_SPINS, || ARM.load(Ordering::Acquire) != 0);
    let count = usize::from(ARM.load(Ordering::Acquire));
    if !ready
        || !(2..=MAX_CPUS).contains(&count)
        || slot >= count
        || root != paging::root()
        || root != ROOT.load(Ordering::Relaxed)
        || !mp::registered_ap(slot, id)
        || !paging::interrupts_disabled()
        || POOL.try_lock().is_some()
    {
        return false;
    }
    CONTENDED[slot].store(true, Ordering::Release);
    work(slot, count, false).is_ok()
}

pub(crate) fn run_bsp(
    boot: &Boot,
    frames: &mut FrameAllocator<'_>,
    hhdm: u64,
) -> Result<(), &'static str> {
    let count = boot.cpus().len();
    let bsp = boot.bsp();
    if !(2..=MAX_CPUS).contains(&count)
        || mp::native_bsp_slot().map(mp::NativeCpuSlot::index) != Some(bsp)
        || !paging::interrupts_disabled()
    {
        return Err("SMP allocator needs registered BSP and AP owners");
    }

    let baseline = frames.available();
    let mut guard = POOL.try_lock().ok_or("SMP allocator bootstrap lock held")?;
    if guard.is_some() {
        return Err("SMP allocator already initialized");
    }
    *guard = Some(carve(frames, hhdm)?);
    ROOT.store(paging::root(), Ordering::Relaxed);
    HHDM.store(hhdm, Ordering::Relaxed);
    ARM.store(count as u8, Ordering::Release);
    let contended = wait(SPINS, || {
        (0..count).all(|slot| slot == bsp || CONTENDED[slot].load(Ordering::Acquire))
    });
    drop(guard);
    if !contended {
        return abort_and_release(
            frames,
            count,
            bsp,
            "SMP allocator did not prove AP contention",
        );
    }
    if let Err(error) = work(bsp, count, true) {
        return abort_and_release(frames, count, bsp, error);
    }
    if !wait(SPINS, || {
        (0..count).all(|slot| slot == bsp || RETIRED[slot].load(Ordering::Acquire))
    }) || (0..count).any(|slot| slot != bsp && !DONE[slot].load(Ordering::Acquire))
    {
        return abort_and_release(
            frames,
            count,
            bsp,
            "SMP allocator missed a successful acknowledgement",
        );
    }

    let expected = DATA * usize::from(ROUNDS);
    let addresses = {
        let mut guard = POOL.try_lock().ok_or("SMP allocator lock still owned")?;
        let pool = guard.as_ref().ok_or("SMP allocator lost child state")?;
        if pool.allocations != expected
            || pool.frees != expected
            || pool.frames.available() != DATA
            || pool.owners.iter().any(Option::is_some)
            || frames.available() + TOTAL != baseline
        {
            return Err("SMP allocator lost physical ownership");
        }
        guard.take().ok_or("SMP allocator disappeared")?.addresses
    };
    // The AP acknowledgements precede removal of the final metadata borrow.
    for address in addresses {
        frames
            .free(address)
            .map_err(|_| "SMP allocator parent release failed")?;
    }
    if frames.available() != baseline {
        return Err("SMP allocator parent frame count did not recover");
    }
    let contention = count - 1;
    serial::line(format_args!(
        "BNIX_SMP_ALLOC_OK cpus={count} workers={count} rounds={ROUNDS} frames={DATA} allocs={expected} frees={expected} exhausted={ROUNDS} contention={contention} irq=verified conserved=1"
    ));
    Ok(())
}

fn abort_and_release(
    frames: &mut FrameAllocator<'_>,
    count: usize,
    bsp: usize,
    error: &'static str,
) -> Result<(), &'static str> {
    ABORT.store(true, Ordering::Release);
    // An AP may still own raw frame access after a failed barrier. Retire the
    // child only if every AP confirms it has dropped all possible references.
    for _ in 0..SPINS {
        if (0..count).all(|slot| slot == bsp || RETIRED[slot].load(Ordering::Acquire)) {
            let addresses = POOL
                .try_lock()
                .ok_or("SMP allocator abort retained a live lease")?
                .take()
                .ok_or("SMP allocator abort lost child ownership")?
                .addresses;
            for address in addresses {
                frames
                    .free(address)
                    .map_err(|_| "SMP allocator aborted frame release failed")?;
            }
            return Err(error);
        }
        spin_loop();
    }
    Err("SMP allocator aborted with frames quarantined after retirement timeout")
}

fn carve(frames: &mut FrameAllocator<'_>, hhdm: u64) -> Result<Pool, &'static str> {
    let mut addresses = [0; TOTAL];
    for index in 0..TOTAL {
        let Some(address) = frames.allocate() else {
            for unused in &addresses[..index] {
                frames
                    .free(*unused)
                    .map_err(|_| "SMP allocator rollback failed")?;
            }
            return Err("SMP allocator could not reserve the child frames");
        };
        addresses[index] = address;
    }
    addresses.sort_unstable();
    // SAFETY: The BSP has removed the entire set from the parent allocator.
    // Their checked normal usable-memory direct mappings are stable. Each
    // address is a distinct physical frame and no other code can lease it.
    let result = unsafe { initialize_pool(addresses, hhdm) };
    if result.is_err() {
        for address in addresses {
            frames
                .free(address)
                .map_err(|_| "SMP allocator metadata rollback failed")?;
        }
    }
    result
}

/// # Safety
/// All frames must be held exclusively by this probe under stable RW/NX direct
/// mappings. The chosen metadata frame must outlive the resulting pool.
unsafe fn initialize_pool(addresses: [u64; TOTAL], hhdm: u64) -> Result<Pool, &'static str> {
    let plan = Plan::new(addresses.into_iter().map(|base| Region {
        base,
        length: FRAME_BYTES,
        usable: true,
    }))
    .map_err(|_| "SMP allocator child plan rejected reserved pages")?;
    let metadata = plan.metadata();
    if metadata.base != addresses[0] || metadata.bytes != FRAME_BYTES {
        return Err("SMP allocator metadata did not occupy its own frame");
    }
    let address = hhdm
        .checked_add(metadata.base)
        .ok_or("SMP allocator metadata address overflow")?;
    // SAFETY: Plan lays out disjoint, aligned extent and bitmap storage in
    // the reserved physical metadata frame. Zero is valid for all fields.
    let (extents, bitmap) = unsafe {
        let base = with_exposed_provenance_mut::<u8>(address as usize);
        base.write_bytes(0, FRAME_BYTES as usize);
        (
            from_raw_parts_mut(base.cast::<Extent>(), metadata.extent_slots),
            from_raw_parts_mut(
                base.add(metadata.bitmap_offset).cast::<u64>(),
                metadata.bitmap_words,
            ),
        )
    };
    let frames = plan
        .initialize(extents, bitmap)
        .map_err(|_| "SMP allocator child initialization failed")?;
    if frames.capacity() != DATA {
        return Err("SMP allocator child capacity mismatch");
    }
    Ok(Pool {
        frames,
        addresses,
        owners: [None; TOTAL],
        allocations: 0,
        frees: 0,
    })
}

fn work(slot: usize, count: usize, bsp: bool) -> Result<(), &'static str> {
    let count_owned = quota(slot, count);
    let mut held = [0; DATA];
    for round in 1..=ROUNDS {
        if bsp {
            START.store(round, Ordering::Release);
        }
        if !wait(SPINS, || START.load(Ordering::Acquire) == round) {
            return Err("SMP allocator start barrier timed out");
        }

        let stamp = (u64::from(round) << 32) | slot as u64;
        for address in &mut held[..count_owned] {
            *address = allocate(slot)?;
            // SAFETY: The child lock grants this physical frame exclusively
            // to this worker; no peer may use it until the owner frees it.
            unsafe { word(*address).write_volatile(stamp) };
        }
        ALLOCATED[slot].store(round, Ordering::Release);
        if bsp {
            if !wait(SPINS, || {
                ALLOCATED[..count]
                    .iter()
                    .all(|stage| stage.load(Ordering::Acquire) == round)
            }) {
                return Err("SMP allocator allocation barrier timed out");
            }
            {
                let mut guard = POOL
                    .try_lock()
                    .ok_or("SMP allocator exhaustion lock held")?;
                let pool = guard.as_mut().ok_or("SMP allocator missing child")?;
                if pool.frames.available() != 0
                    || pool.owners[1..].iter().any(Option::is_none)
                    || pool.frames.allocate().is_some()
                {
                    return Err("SMP allocator falsely reported exhaustion");
                }
            }
            if round == 1 && !prove_unlocked_irq() {
                return Err("SMP allocator did not receive an unlocked BSP IRQ");
            }
            RELEASE.store(round, Ordering::Release);
        }
        if !wait(SPINS, || RELEASE.load(Ordering::Acquire) == round) {
            return Err("SMP allocator release barrier timed out");
        }
        for &address in &held[..count_owned] {
            // SAFETY: This worker still owns the allocated frame and its
            // direct-map data word, with no live borrow across free.
            if unsafe { word(address).read_volatile() } != stamp {
                return Err("SMP allocator detected a shared physical write");
            }
            free(slot, address)?;
        }
        FREED[slot].store(round, Ordering::Release);
        if bsp {
            if !wait(SPINS, || {
                FREED[..count]
                    .iter()
                    .all(|stage| stage.load(Ordering::Acquire) == round)
            }) {
                return Err("SMP allocator conservation barrier timed out");
            }
            let guard = POOL
                .try_lock()
                .ok_or("SMP allocator conservation lock held")?;
            let pool = guard.as_ref().ok_or("SMP allocator missing child")?;
            if pool.frames.available() != DATA || pool.owners.iter().any(Option::is_some) {
                return Err("SMP allocator lost a child frame during a round");
            }
        }
        if !paging::interrupts_disabled() {
            return Err("SMP allocator changed worker interrupt state");
        }
    }
    Ok(())
}

fn allocate(slot: usize) -> Result<u64, &'static str> {
    let mut guard = POOL
        .lock_bounded(SPINS)
        .ok_or("SMP allocator allocation lock timed out")?;
    let pool = guard.as_mut().ok_or("SMP allocator missing child")?;
    let frame = pool
        .frames
        .allocate()
        .ok_or("SMP allocator prematurely exhausted")?;
    let index = pool
        .addresses
        .binary_search(&frame)
        .map_err(|_| "SMP allocator yielded an unowned physical frame")?;
    if index == 0 || pool.owners[index].replace(slot).is_some() {
        return Err("SMP allocator returned metadata or duplicate ownership");
    }
    pool.allocations += 1;
    Ok(frame)
}

fn free(slot: usize, frame: u64) -> Result<(), &'static str> {
    let mut guard = POOL
        .lock_bounded(SPINS)
        .ok_or("SMP allocator free lock timed out")?;
    let pool = guard.as_mut().ok_or("SMP allocator missing child")?;
    let index = pool
        .addresses
        .binary_search(&frame)
        .map_err(|_| "SMP allocator refused a foreign physical frame")?;
    if pool.owners[index] != Some(slot) {
        return Err("SMP allocator free attempted by a different CPU owner");
    }
    pool.frames
        .free(frame)
        .map_err(|_| "SMP allocator free rejected its owner's frame")?;
    pool.owners[index] = None;
    pool.frees += 1;
    Ok(())
}

fn word(frame: u64) -> *mut u64 {
    with_exposed_provenance_mut((HHDM.load(Ordering::Relaxed) + frame) as usize)
}

fn prove_unlocked_irq() -> bool {
    let timer = PreemptionTimer::unmask();
    let before = timer.ticks();
    let advanced = wait(SPINS, || {
        // SAFETY: The BSP's normal PIT gate is installed and only IRQ0 is
        // unmasked. No shared lock is held; APs still hold their frame quotas.
        unsafe { asm!("sti", "nop", "nop", "cli", options(nomem, nostack)) };
        timer.ticks() != before
    });
    advanced && paging::interrupts_disabled()
}
