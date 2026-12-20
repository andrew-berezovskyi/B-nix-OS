//! One AP runs a real initramfs ELF through its private terminal entry.

use super::{
    EFER, EntryScratch, FS, Frame, GS, KGS, REQUEST_WAIT, WAIT, bnix_ap_sys_enter,
    bnix_ap_syscall_entry, rdmsr, wait, wrmsr,
};
use crate::{
    arch::{ap_wake, apic, mp, paging, serial, user},
    boot::mp::Boot,
    memory::paging::{Error, Tables},
    process::elf::{STACK_GUARD, STACK_TOP, load_ap_probe},
};
use bnix_memory::FrameAllocator;
use core::cell::UnsafeCell;
use core::mem::size_of;
use core::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};

pub(crate) const ENABLED: bool = match option_env!("BNIX_AP_ELF_TEST") {
    Some(value) => matches!(value.as_bytes(), [b'1']),
    None => false,
};

pub(crate) const FAULT_ENABLED: bool = cfg!(bnix_ap_elf_fault);
pub(crate) const TIMER_ENABLED: bool = cfg!(bnix_ap_elf_timer);
const CONCURRENT_ENABLED: bool = matches!(option_env!("BNIX_AP_ELF_CONCURRENT_TEST"), Some(value) if matches!(value.as_bytes(), [b'1']));
const INTERLEAVE_ENABLED: bool = matches!(option_env!("BNIX_AP_ELF_INTERLEAVE_TEST"), Some(value) if matches!(value.as_bytes(), [b'1']));
const DETACH_ENABLED: bool = INTERLEAVE_ENABLED
    || matches!(option_env!("BNIX_AP_ELF_DETACH_TEST"), Some(value) if matches!(value.as_bytes(), [b'1']));
pub(crate) const WAKE_ENABLED: bool = FAULT_ENABLED
    || TIMER_ENABLED
    || match option_env!("BNIX_AP_ELF_WAKE_TEST") {
        Some(value) => matches!(value.as_bytes(), [b'1']),
        None => false,
    };

const PATH: &str = "/bin/shell";
const EXIT_STATUS: u32 = 23;
const USER_UD: u32 = 6;
const FAULT_TERMINAL: u32 = 3;
const USER_IF: u64 = 1 << 9;
const TIMER_DELIVERIES: u64 = 2;
pub(crate) const TIMER_PROBE_TEXT_WINDOW: u64 = 128;
const DETACHED_TERMINAL: u32 = 4;
const PEER_GENERATION: u8 = 2;
const PEER_STATUS: u32 = 29;
const WAKE_ROUNDS: u8 = if INTERLEAVE_ENABLED || CONCURRENT_ENABLED {
    1
} else {
    ap_wake::ROUNDS
};
const EMPTY: u8 = 0;
const PUBLISHED: u8 = 1;
const RUNNING: u8 = 2;
const COMPLETE: u8 = 3;
const FAILED: u8 = 4;
const STAR: u32 = 0xc000_0081;
const LSTAR: u32 = 0xc000_0082;
const FMASK: u32 = 0xc000_0084;

struct Request {
    phase: AtomicU8,
    generation: AtomicU8,
    acknowledged_generation: AtomicU8,
    owner: AtomicUsize,
    lapic: AtomicU32,
    kernel_root: AtomicU64,
    root: AtomicU64,
    entry: AtomicU64,
    stack: AtomicU64,
    rsp0: AtomicU64,
    exit: AtomicU32,
    exception: AtomicU32,
    acknowledged_root: AtomicU64,
    rejected: AtomicUsize,
    scratch: UnsafeCell<EntryScratch>,
}

// SAFETY: Before publication the BSP writes atomic request fields. The
// designated hardware CPU alone can claim the request or touch its scratch.
// A terminal release follows restoration of the AP's kernel root and MSRs.
unsafe impl Sync for Request {}

static REQUEST: Request = Request::new();
static PEER: Request = Request::new();

impl Request {
    const fn new() -> Self {
        Self {
            phase: AtomicU8::new(EMPTY),
            generation: AtomicU8::new(0),
            acknowledged_generation: AtomicU8::new(0),
            owner: AtomicUsize::new(usize::MAX),
            lapic: AtomicU32::new(u32::MAX),
            kernel_root: AtomicU64::new(0),
            root: AtomicU64::new(0),
            entry: AtomicU64::new(0),
            stack: AtomicU64::new(0),
            rsp0: AtomicU64::new(0),
            exit: AtomicU32::new(u32::MAX),
            exception: AtomicU32::new(0),
            acknowledged_root: AtomicU64::new(0),
            rejected: AtomicUsize::new(0),
            scratch: UnsafeCell::new(EntryScratch::new(0, 0)),
        }
    }
}

struct DetachedFrame {
    frame: Frame,
    root: u64,
    slot: usize,
    generation: u8,
    delivery: u64,
}

#[repr(C, align(16))]
struct DetachedFx {
    _image: UnsafeCell<[u8; 512]>,
}

// SAFETY: Only the verified IRQ owner selects the detached FX save and only
// the AP's masked supervisor dispatcher reads it back for this generation.
unsafe impl Sync for DetachedFx {}

#[unsafe(no_mangle)]
static BNIX_AP_DETACHED_FX: DetachedFx = DetachedFx {
    _image: UnsafeCell::new([0; 512]),
};

struct DetachedSlot(UnsafeCell<Option<DetachedFrame>>);

// SAFETY: One AP owns the generation and runs both its masked IRQ writer and
// masked supervisor reader. The BSP never accesses the continuation itself.
unsafe impl Sync for DetachedSlot {}

static DETACHED: DetachedSlot = DetachedSlot(UnsafeCell::new(None));
static AP_FIRST_PROGRESS: AtomicU64 = AtomicU64::new(0);
static BSP_IRQ: AtomicU8 = AtomicU8::new(0);
static AP_WAIT_TICKS: AtomicU8 = AtomicU8::new(0);
static TIMER_TICKS: AtomicU64 = AtomicU64::new(0);
static DISPATCHER_RESUMES: AtomicU64 = AtomicU64::new(0);
static WAKE_TARGET: AtomicUsize = AtomicUsize::new(usize::MAX);

impl Request {
    fn completed(&self, generation: u8, root: u64) -> bool {
        self.phase.load(Ordering::Acquire) == COMPLETE
            && self.acknowledged_generation.load(Ordering::Relaxed) == generation
            && self.acknowledged_root.load(Ordering::Relaxed) == root
    }

    fn publish(&self, generation: u8, root: u64, entry: u64, stack: u64) {
        self.generation.store(generation, Ordering::Relaxed);
        self.root.store(root, Ordering::Relaxed);
        self.entry.store(entry, Ordering::Relaxed);
        self.stack.store(stack, Ordering::Relaxed);
        self.exit.store(u32::MAX, Ordering::Relaxed);
        self.exception.store(0, Ordering::Relaxed);
        self.phase.store(PUBLISHED, Ordering::Release);
    }

    fn names(&self, slot: usize, lapic: u32) -> bool {
        self.owner.load(Ordering::Relaxed) == slot && self.lapic.load(Ordering::Relaxed) == lapic
    }

    fn claim(&self, slot: usize, lapic: u32) -> bool {
        self.names(slot, lapic)
            && self
                .phase
                .compare_exchange(PUBLISHED, RUNNING, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
    }
}

pub(crate) fn run_bsp(
    tables: &Tables,
    frames: &mut FrameAllocator<'_>,
    boot: &Boot,
    archive: &bnix_initramfs::Archive<'_>,
) -> Result<(), Error> {
    if !paging::interrupts_disabled()
        || mp::native_bsp_slot().map(mp::NativeCpuSlot::index) != Some(boot.bsp())
        || REQUEST.phase.load(Ordering::Acquire) != EMPTY
        || REQUEST.acknowledged_root.load(Ordering::Relaxed) != 0
    {
        return Err(Error::Control(
            "AP ELF request needs the BSP and a fresh slot",
        ));
    }

    let kernel_root = paging::root();
    let (owner, &lapic) = boot
        .cpus()
        .iter()
        .enumerate()
        .find(|&(slot, _)| slot != boot.bsp())
        .ok_or(Error::Control("AP ELF requires an application processor"))?;
    let file = archive
        .file(PATH)
        .ok_or(Error::Control("AP ELF missing /bin/shell"))?;
    let baseline = frames.available();
    let (space, entry, stack) =
        load_ap_probe(tables, frames, file, &[PATH.as_bytes(), b"-c", b"exit 23"])
            .map_err(|_| Error::Control("AP ELF loader rejected /bin/shell"))?;
    let root = space.root();
    let retained = frames.available();
    if root == kernel_root || retained >= baseline || !space.valid_return(entry, stack) {
        space.destroy(frames);
        return Err(Error::Control("AP ELF root or entry is invalid"));
    }
    REQUEST.owner.store(owner, Ordering::Relaxed);
    REQUEST.lapic.store(lapic, Ordering::Relaxed);
    REQUEST.kernel_root.store(kernel_root, Ordering::Relaxed);
    REQUEST.publish(1, root, entry, stack);

    let cpus = boot.cpus().len();
    let others = cpus - 2;
    let finished = wait(WAIT, || match REQUEST.phase.load(Ordering::Acquire) {
        FAILED => true,
        COMPLETE => REQUEST.rejected.load(Ordering::Acquire) == others,
        _ => false,
    });
    if !finished
        || !REQUEST.completed(1, root)
        || REQUEST.exit.load(Ordering::Relaxed) != EXIT_STATUS
        || REQUEST.rejected.load(Ordering::Acquire) != others
        || paging::root() != kernel_root
        || !paging::interrupts_disabled()
        || frames.available() != retained
    {
        // AddressSpace releases frames only through destroy. Keep the
        // address space pinned when exact AP completion cannot be verified.
        return Err(Error::Control(
            "AP ELF acknowledgement is absent or invalid",
        ));
    }

    space.destroy(frames);
    if frames.available() != baseline {
        return Err(Error::Control("AP ELF frames were not all returned"));
    }
    serial::line(format_args!(
        "BNIX_AP_ELF_OK cpus={cpus} ap_slot={owner} elf={PATH} exit={EXIT_STATUS} if=masked root=restored frames=restored"
    ));
    Ok(())
}

pub(in crate::arch) fn run_ap(slot: usize, lapic: u32, root: u64, rsp0: u64) {
    if !wait(REQUEST_WAIT, || {
        REQUEST.phase.load(Ordering::Acquire) != EMPTY
    }) {
        return;
    }

    if !mp::registered_ap(slot, lapic) || !paging::interrupts_disabled() {
        return;
    }
    if !REQUEST.claim(slot, lapic) {
        if !REQUEST.names(slot, lapic) {
            REQUEST.rejected.fetch_add(1, Ordering::Release);
        }
        return;
    }

    if !run_claimed(slot, lapic, root, rsp0, 1) {
        REQUEST.phase.store(FAILED, Ordering::Release);
    }
}

fn run_claimed(slot: usize, lapic: u32, root: u64, rsp0: u64, generation: u8) -> bool {
    let user_root = REQUEST.root.load(Ordering::Relaxed);
    if root != paging::root()
        || root != REQUEST.kernel_root.load(Ordering::Relaxed)
        || root == user_root
        || REQUEST.generation.load(Ordering::Relaxed) != generation
        || rsp0 == 0
        || super::super::cpu::detect().is_err()
    {
        return false;
    }
    user::init_extended_state(false);
    REQUEST.rsp0.store(rsp0, Ordering::Relaxed);
    let scratch = REQUEST.scratch.get();
    let timer = if TIMER_ENABLED && generation == 1 {
        let Ok(lapic) = apic::local_ap(lapic) else {
            return false;
        };
        Some(lapic)
    } else {
        None
    };
    // SAFETY: The verified AP exclusively owns this guarded entry stack,
    // scratch and CPU-local MSRs. The BSP keeps the private ELF root live
    // through terminal acknowledgement. FSGSBASE is disabled while in CPL3
    // and the scratch address is present only in the alternate GS MSR.
    let terminal = unsafe {
        let saved = [
            rdmsr(EFER),
            rdmsr(FS),
            rdmsr(GS),
            rdmsr(KGS),
            rdmsr(STAR),
            rdmsr(LSTAR),
            rdmsr(FMASK),
        ];
        scratch.write(EntryScratch::new(rsp0, scratch.addr() as u64));
        wrmsr(FS, 0);
        wrmsr(GS, 0);
        wrmsr(KGS, scratch.addr() as u64);
        wrmsr(STAR, 0x08_u64 << 32);
        wrmsr(LSTAR, bnix_ap_syscall_entry as usize as u64);
        wrmsr(FMASK, 0x0005_7700);
        wrmsr(EFER, saved[0] | 1);
        if let Some(timer) = &timer {
            timer.arm_elf_timer();
        }
        let mut result = bnix_ap_sys_enter(
            REQUEST.entry.load(Ordering::Relaxed),
            REQUEST.stack.load(Ordering::Relaxed),
            user_root,
            scratch,
            if timer.is_some() { 2 | USER_IF } else { 2 },
        );
        if let Some(timer) = &timer {
            if DETACH_ENABLED {
                for delivery in 1..=TIMER_DELIVERIES {
                    if result != DETACHED_TERMINAL
                        || !paging::interrupts_disabled()
                        || paging::root() != root
                        || !mp::registered_ap(slot, lapic)
                        || REQUEST.phase.load(Ordering::Acquire) != RUNNING
                        || rdmsr(KGS) != scratch.addr() as u64
                        || rdmsr(FS) != 0
                        || rdmsr(GS) != 0
                    {
                        break;
                    }
                    let Some(saved) = (*DETACHED.0.get()).take() else {
                        break;
                    };
                    if saved.root != user_root
                        || saved.slot != slot
                        || saved.generation != generation
                        || saved.delivery != delivery
                        || TIMER_TICKS.load(Ordering::Acquire) != delivery
                    {
                        break;
                    }
                    if INTERLEAVE_ENABLED
                        && delivery == 1
                        && !run_peer(slot, lapic, root, rsp0, scratch)
                    {
                        break;
                    }
                    if delivery < TIMER_DELIVERIES {
                        timer.arm_elf_timer();
                    }
                    DISPATCHER_RESUMES.store(delivery, Ordering::Release);
                    result = bnix_ap_sys_resume(&saved.frame, user_root, scratch);
                }
            }
            timer.mask_elf_timer();
        }
        for (register, value) in [EFER, FS, GS, KGS, STAR, LSTAR, FMASK]
            .into_iter()
            .zip(saved)
        {
            wrmsr(register, value);
        }
        result
    };
    if matches!(terminal, 1 | FAULT_TERMINAL)
        && paging::root() == root
        && paging::interrupts_disabled()
        && mp::registered_ap(slot, lapic)
    {
        REQUEST
            .acknowledged_root
            .store(user_root, Ordering::Relaxed);
        REQUEST
            .acknowledged_generation
            .store(generation, Ordering::Relaxed);
        REQUEST.phase.store(COMPLETE, Ordering::Release);
        true
    } else {
        false
    }
}

fn run_peer(
    slot: usize,
    lapic: u32,
    kernel_root: u64,
    rsp0: u64,
    origin_scratch: *mut EntryScratch,
) -> bool {
    let root = PEER.root.load(Ordering::Relaxed);
    let scratch = PEER.scratch.get();
    if scratch == origin_scratch
        || root == kernel_root
        || root == REQUEST.root.load(Ordering::Relaxed)
        || kernel_root != PEER.kernel_root.load(Ordering::Relaxed)
        || kernel_root != paging::root()
        || !paging::interrupts_disabled()
        || !mp::registered_ap(slot, lapic)
        || REQUEST.phase.load(Ordering::Acquire) != RUNNING
        || REQUEST.generation.load(Ordering::Relaxed) != 1
        || TIMER_TICKS.load(Ordering::Relaxed) != 1
        || DISPATCHER_RESUMES.load(Ordering::Relaxed) != 0
        || PEER.generation.load(Ordering::Relaxed) != PEER_GENERATION
        || !PEER.claim(slot, lapic)
    {
        return false;
    }

    PEER.rsp0.store(rsp0, Ordering::Relaxed);
    // SAFETY: The same verified AP holds both requests, the only live user
    // continuation is detached in CPU-owned storage, and IF stays clear.
    // The peer gets a distinct scratch and fresh FP state on hardware entry.
    // Both roots remain pinned by the BSP until terminal acknowledgement.
    let (terminal, owned_scratch) = unsafe {
        scratch.write(EntryScratch::new(rsp0, scratch.addr() as u64));
        wrmsr(KGS, scratch.addr() as u64);
        let terminal = bnix_ap_sys_enter(
            PEER.entry.load(Ordering::Relaxed),
            PEER.stack.load(Ordering::Relaxed),
            root,
            scratch,
            2,
        );
        let owned_scratch = rdmsr(KGS) == scratch.addr() as u64;
        wrmsr(KGS, origin_scratch.addr() as u64);
        (terminal, owned_scratch)
    };
    if terminal != 1
        || !owned_scratch
        || paging::root() != kernel_root
        || !paging::interrupts_disabled()
        || !mp::registered_ap(slot, lapic)
        || REQUEST.phase.load(Ordering::Acquire) != RUNNING
        || REQUEST.exit.load(Ordering::Relaxed) != u32::MAX
        || PEER.exit.load(Ordering::Relaxed) != PEER_STATUS
    {
        return false;
    }

    PEER.acknowledged_root.store(root, Ordering::Relaxed);
    PEER.acknowledged_generation
        .store(PEER_GENERATION, Ordering::Relaxed);
    PEER.phase.store(COMPLETE, Ordering::Release);
    true
}

pub(super) fn check_exit(
    frame: *const Frame,
    scratch: *const EntryScratch,
    fs: u64,
    gs: u64,
    xmm: u32,
) -> u32 {
    let peer_entry = INTERLEAVE_ENABLED && core::ptr::eq(PEER.scratch.get(), scratch);
    let request = if peer_entry { &PEER } else { &REQUEST };
    if !core::ptr::eq(request.scratch.get(), scratch)
        || (INTERLEAVE_ENABLED && (PEER.phase.load(Ordering::Acquire) == RUNNING) != peer_entry)
        || request.phase.load(Ordering::Acquire) != RUNNING
        || !mp::registered_ap(
            request.owner.load(Ordering::Relaxed),
            request.lapic.load(Ordering::Relaxed),
        )
        || paging::root() != request.root.load(Ordering::Relaxed)
        || request
            .rsp0
            .load(Ordering::Relaxed)
            .checked_sub(size_of::<Frame>() as u64)
            != Some(frame.addr() as u64)
        || fs != 0
        || gs != 0
    {
        return 2;
    }

    if peer_entry {
        let x87_status: u16;
        // SAFETY: This reads the local status word. It neither changes AP
        // x87 state nor accesses the suspended origin's saved FX image.
        unsafe {
            core::arch::asm!("fnstsw ax", out("ax") x87_status, options(nomem, nostack, preserves_flags));
        }
        if xmm != 0
            || x87_status & 0x3800 != 0
            || request.generation.load(Ordering::Relaxed) != PEER_GENERATION
        {
            return 2;
        }
    }

    // SAFETY: The assembly frame has the exact registered AP's RSP0 address.
    // It holds only integer values. No user pointer is dereferenced.
    let frame = unsafe { &*frame };
    let status = frame.registers[9]; // RDI
    let timer_job = TIMER_ENABLED && request.generation.load(Ordering::Relaxed) == 1;
    if frame.cs != user::USER_CS
        || frame.ss != user::USER_SS
        || (frame.flags & USER_IF != 0) != timer_job
        || (timer_job && TIMER_TICKS.load(Ordering::Relaxed) != TIMER_DELIVERIES)
        || !(STACK_GUARD + bnix_memory::FRAME_BYTES..STACK_TOP).contains(&frame.sp)
        || frame.registers[14] != bnix_abi::syscall::EXIT
        || status > u64::from(u32::MAX)
    {
        return 2;
    }
    request.exit.store(status as u32, Ordering::Relaxed);
    1
}

pub(in crate::arch) fn run_wake_ap(
    slot: usize,
    lapic: u32,
    root: u64,
    rsp0: u64,
    top: u64,
    bytes: u64,
) {
    if !wait(REQUEST_WAIT, || {
        WAKE_TARGET.load(Ordering::Acquire) != usize::MAX
    }) || WAKE_TARGET.load(Ordering::Acquire) != slot
        || !mp::registered_ap(slot, lapic)
        || !paging::interrupts_disabled()
    {
        return;
    }
    ap_wake::run_jobs(lapic, top, bytes, WAKE_ROUNDS, |generation| {
        if REQUEST.generation.load(Ordering::Relaxed) != generation
            || !REQUEST.claim(slot, lapic)
            || !run_claimed(slot, lapic, root, rsp0, generation)
        {
            return Err("AP ELF wake refused the published generation");
        }
        Ok(())
    });
}

pub(crate) fn run_wake_bsp(
    tables: &Tables,
    frames: &mut FrameAllocator<'_>,
    boot: &Boot,
    archive: &bnix_initramfs::Archive<'_>,
) -> Result<(), Error> {
    if !paging::interrupts_disabled()
        || mp::native_bsp_slot().map(mp::NativeCpuSlot::index) != Some(boot.bsp())
        || REQUEST.phase.load(Ordering::Acquire) != EMPTY
    {
        return Err(Error::Control(
            "AP ELF wake requires the BSP and an empty mailbox",
        ));
    }
    let (owner, &lapic) = boot
        .cpus()
        .iter()
        .enumerate()
        .find(|&(slot, _)| slot != boot.bsp())
        .ok_or(Error::Control(
            "AP ELF wake requires an application processor",
        ))?;
    let cpus = boot.cpus().len();
    let file = archive
        .file(PATH)
        .ok_or(Error::Control("AP ELF wake missing /bin/shell"))?;
    let kernel_root = paging::root();
    let baseline = frames.available();
    let load = |frames: &mut FrameAllocator<'_>, command| {
        load_ap_probe(tables, frames, file, &[PATH.as_bytes(), b"-c", command])
            .map_err(|_| Error::Control("AP ELF wake loader rejected /bin/shell"))
    };
    #[cfg(bnix_ap_elf_fault)]
    let (first, first_ip, first_sp) = load_ap_probe(
        tables,
        frames,
        include_bytes!(concat!(env!("OUT_DIR"), "/ap-fault-probe.elf")),
        &[b"ap-fault-probe"],
    )
    .map_err(|_| Error::Control("AP fault probe ELF rejected"))?;
    #[cfg(all(not(bnix_ap_elf_fault), bnix_ap_elf_timer))]
    let (first, first_ip, first_sp) = load_ap_probe(
        tables,
        frames,
        include_bytes!(concat!(env!("OUT_DIR"), "/ap-timer-probe.elf")),
        &[b"ap-timer-probe"],
    )
    .map_err(|_| Error::Control("AP timer probe ELF rejected"))?;
    #[cfg(not(any(bnix_ap_elf_fault, bnix_ap_elf_timer)))]
    let (first, first_ip, first_sp) = load(frames, b"exit 23")?;
    let mut second = || {
        #[cfg(bnix_ap_elf_timer)]
        if CONCURRENT_ENABLED {
            return load_ap_probe(
                tables,
                frames,
                include_bytes!(concat!(env!("OUT_DIR"), "/ap-timer-probe.elf")),
                &[b"bsp-timer-probe"],
            )
            .map_err(|_| Error::Control("BSP timer probe ELF rejected"));
        }
        load(frames, b"exit 29")
    };
    let (second, second_ip, second_sp) = match second() {
        Ok(second) => second,
        Err(error) => {
            first.destroy(frames);
            return Err(error);
        }
    };
    let first_root = first.root();
    let second_root = second.root();
    let retained = frames.available();
    if first_root == second_root
        || first_root == kernel_root
        || second_root == kernel_root
        || !first.valid_return(first_ip, first_sp)
        || !second.valid_return(second_ip, second_sp)
        || retained >= baseline
    {
        first.destroy(frames);
        second.destroy(frames);
        return Err(Error::Control("AP ELF wake lost independent entry roots"));
    }

    REQUEST.owner.store(owner, Ordering::Relaxed);
    REQUEST.lapic.store(lapic, Ordering::Relaxed);
    REQUEST.kernel_root.store(kernel_root, Ordering::Relaxed);
    if INTERLEAVE_ENABLED {
        PEER.owner.store(owner, Ordering::Relaxed);
        PEER.lapic.store(lapic, Ordering::Relaxed);
        PEER.kernel_root.store(kernel_root, Ordering::Relaxed);
        PEER.publish(PEER_GENERATION, second_root, second_ip, second_sp);
    }
    WAKE_TARGET.store(owner, Ordering::Release);
    // A timeout can leave an AP in the ELF root. Keep both allocations
    // until the two exact terminal and wake acknowledgements have arrived.
    apic::with_bsp_lapic(boot, |device| {
        for (generation, root, ip, sp, exit) in [
            (
                1,
                first_root,
                first_ip,
                first_sp,
                if FAULT_ENABLED {
                    u32::MAX
                } else if TIMER_ENABLED {
                    31
                } else {
                    23
                },
            ),
            (2, second_root, second_ip, second_sp, PEER_STATUS),
        ]
        .into_iter()
        .take(usize::from(WAKE_ROUNDS))
        {
            if generation == 2 && REQUEST.completed(generation, first_root) {
                return Err("AP ELF wake accepted the first acknowledgement twice");
            }
            REQUEST.publish(generation, root, ip, sp);
            ap_wake::send_generation_during(device, lapic, generation, || {
                if CONCURRENT_ENABLED {
                    crate::process::scheduled_test::run_concurrent(&second, second_ip, second_sp)?;
                }
                Ok(())
            })?;
            if !REQUEST.completed(generation, root)
                || REQUEST.exit.load(Ordering::Relaxed) != exit
                || REQUEST.exception.load(Ordering::Relaxed)
                    != if FAULT_ENABLED && generation == 1 {
                        USER_UD
                    } else {
                        0
                    }
                || paging::root() != kernel_root
                || !paging::interrupts_disabled()
                || frames.available() != retained
            {
                return Err("AP ELF wake received an invalid terminal acknowledgement");
            }
        }
        Ok(())
    })
    .map_err(Error::Control)?;
    if INTERLEAVE_ENABLED
        && (!PEER.completed(PEER_GENERATION, second_root)
            || PEER.exit.load(Ordering::Relaxed) != PEER_STATUS
            || DISPATCHER_RESUMES.load(Ordering::Acquire) != TIMER_DELIVERIES)
    {
        return Err(Error::Control(
            "AP peer did not complete before original ELF",
        ));
    }
    first.destroy(frames);
    second.destroy(frames);
    if frames.available() != baseline {
        return Err(Error::Control("AP ELF wake frames were not all returned"));
    }
    if TIMER_ENABLED {
        let ticks = TIMER_TICKS.load(Ordering::Acquire);
        if ticks != TIMER_DELIVERIES {
            return Err(Error::Control("AP ELF timer witness count disagrees"));
        }
        if CONCURRENT_ENABLED {
            if !concurrent_ap_progress() {
                return Err(Error::Control(
                    "BSP and AP hardware progress did not overlap",
                ));
            }
            serial::line(format_args!(
                "BNIX_AP_ELF_CONCURRENT_OK cpus={cpus} ap_slot={owner} tasks=2 bsp_exit=31 ap_exit=31 bsp_preempt=verified ap_progress=verified roots=distinct frames=restored"
            ));
            return Ok(());
        }
        if DETACH_ENABLED {
            let resumed = DISPATCHER_RESUMES.load(Ordering::Acquire);
            if resumed != ticks {
                return Err(Error::Control(
                    "AP dispatcher missed a detached continuation",
                ));
            }
            if INTERLEAVE_ENABLED {
                serial::line(format_args!(
                    "BNIX_AP_ELF_INTERLEAVE_OK cpus={cpus} ap_slot={owner} jobs=2 wakes=1 ticks={ticks} detached={ticks} peer_between=1 resumes={resumed} peer_exit=29 origin_exit=31 eoi={ticks} roots=restored frames=restored"
                ));
                return Ok(());
            }
            serial::line(format_args!(
                "BNIX_AP_ELF_DETACH_OK cpus={cpus} ap_slot={owner} jobs=2 wakes=2 ticks={ticks} detached={ticks} resumes={resumed} exits=31,29 eoi={ticks} roots=restored frames=restored"
            ));
            return Ok(());
        }
        serial::line(format_args!(
            "BNIX_AP_ELF_TIMER_OK cpus={cpus} ap_slot={owner} jobs=2 wakes=2 ticks={ticks} resumes={ticks} exits=31,29 eoi={ticks} roots=restored frames=restored"
        ));
        return Ok(());
    }
    if FAULT_ENABLED {
        serial::line(format_args!(
            "BNIX_AP_ELF_FAULT_OK cpus={cpus} ap_slot={owner} jobs=2 wakes=2 fault=ud exit=29 if=masked roots=restored frames=restored"
        ));
        return Ok(());
    }
    serial::line(format_args!(
        "BNIX_AP_ELF_WAKE_OK cpus={cpus} ap_slot={owner} jobs=2 wakes=2 stale=1 exits=23,29 if=masked roots=restored frames=restored"
    ));
    Ok(())
}

// The CPU pushes these five words when #UD transitions from CPL3 to RSP0.
#[repr(C)]
struct FaultFrame {
    ip: u64,
    cs: u64,
    flags: u64,
    sp: u64,
    ss: u64,
}

unsafe extern "C" {
    pub(in crate::arch) fn bnix_ap_elf_ud_gate();
}

#[unsafe(no_mangle)]
extern "C" fn bnix_ap_elf_fault(frame: *const FaultFrame, scratch: *const EntryScratch) -> u32 {
    if !FAULT_ENABLED
        || !paging::interrupts_disabled()
        || REQUEST.phase.load(Ordering::Acquire) != RUNNING
        || REQUEST.generation.load(Ordering::Relaxed) != 1
        || !core::ptr::eq(REQUEST.scratch.get(), scratch)
        || !mp::registered_ap(
            REQUEST.owner.load(Ordering::Relaxed),
            REQUEST.lapic.load(Ordering::Relaxed),
        )
        || paging::root() != REQUEST.root.load(Ordering::Relaxed)
        || REQUEST
            .rsp0
            .load(Ordering::Relaxed)
            .checked_sub(size_of::<FaultFrame>() as u64)
            != Some(frame.addr() as u64)
    {
        return 0;
    }

    // SAFETY: The complete hardware frame is at the verified AP's private
    // RSP0 under the exact active root. The saved user addresses stay integers.
    let frame = unsafe { &*frame };
    if frame.cs != user::USER_CS
        || frame.ss != user::USER_SS
        || frame.flags & (1 << 9) != 0
        || frame.ip != REQUEST.entry.load(Ordering::Relaxed)
        || frame.sp != REQUEST.stack.load(Ordering::Relaxed)
    {
        return 0;
    }
    REQUEST.exception.store(USER_UD, Ordering::Relaxed);
    FAULT_TERMINAL
}

unsafe extern "C" {
    pub(in crate::arch) fn bnix_ap_elf_timer_gate();
    fn bnix_ap_sys_resume(frame: *const Frame, root: u64, scratch: *mut EntryScratch) -> u32;
}

#[unsafe(no_mangle)]
extern "C" fn bnix_ap_elf_timer_tick(frame: *mut Frame, scratch: *const EntryScratch) -> u32 {
    let lapic = REQUEST.lapic.load(Ordering::Relaxed);
    if !TIMER_ENABLED
        || !paging::interrupts_disabled()
        || REQUEST.phase.load(Ordering::Acquire) != RUNNING
        || REQUEST.generation.load(Ordering::Relaxed) != 1
        || !core::ptr::eq(REQUEST.scratch.get(), scratch)
        || !mp::registered_ap(REQUEST.owner.load(Ordering::Relaxed), lapic)
        || paging::root() != REQUEST.root.load(Ordering::Relaxed)
        || REQUEST
            .rsp0
            .load(Ordering::Relaxed)
            .checked_sub(size_of::<Frame>() as u64)
            != Some(frame.addr() as u64)
    {
        return 0;
    }

    // SAFETY: The exact supervisor-only frame contains all the saved GPRs
    // and the CPU's five-word Ring 3 return frame on this AP's RSP0.
    let frame = unsafe { &mut *frame };
    let delivered = TIMER_TICKS.load(Ordering::Relaxed);
    let entry = REQUEST.entry.load(Ordering::Relaxed);
    if frame.cs != user::USER_CS
        || frame.ss != user::USER_SS
        || frame.flags & USER_IF == 0
        || frame.sp != REQUEST.stack.load(Ordering::Relaxed)
        || !(entry..entry + TIMER_PROBE_TEXT_WINDOW).contains(&frame.ip)
        || frame.registers[3] != 0x1357_9bdf // R12 sentinel
        || frame.registers[14] != delivered // RAX continuation counter
        || delivered >= TIMER_DELIVERIES
    {
        return 0;
    }
    let Ok(lapic) = apic::local_ap(lapic) else {
        return 0;
    };
    lapic.mask_elf_timer();
    if !lapic.acknowledge_elf_timer() {
        return 0;
    }
    if CONCURRENT_ENABLED {
        let progress = frame.registers[1]; // R14, advanced by the CPL3 loop.
        if delivered == 0 {
            if progress == 0 {
                return 0;
            }
            AP_FIRST_PROGRESS.store(progress, Ordering::Release);
        } else if BSP_IRQ.load(Ordering::Acquire) == 0 {
            if AP_WAIT_TICKS.fetch_add(1, Ordering::Relaxed) >= 64 {
                return 0;
            }
            lapic.arm_elf_timer();
            return 1;
        } else if progress <= AP_FIRST_PROGRESS.load(Ordering::Relaxed) {
            return 0;
        }
    }
    let delivered = delivered + 1;
    frame.registers[14] = delivered;
    TIMER_TICKS.store(delivered, Ordering::Release);
    if DETACH_ENABLED {
        // SAFETY: This is the only registered owner while IF is masked.
        // Its previous saved generation is consumed before timer rearming.
        let saved = unsafe { &mut *DETACHED.0.get() };
        if saved.is_some() {
            return 0;
        }
        *saved = Some(DetachedFrame {
            frame: *frame,
            root: REQUEST.root.load(Ordering::Relaxed),
            slot: REQUEST.owner.load(Ordering::Relaxed),
            generation: 1,
            delivery: delivered,
        });
        return 2;
    }
    if delivered < TIMER_DELIVERIES {
        lapic.arm_elf_timer();
    }
    1
}

pub(crate) fn wait_for_ap_user() -> bool {
    wait(WAIT, || AP_FIRST_PROGRESS.load(Ordering::Acquire) != 0)
}

pub(crate) fn bsp_irq_observed() {
    BSP_IRQ.store(1, Ordering::Release);
}

pub(crate) fn concurrent_ap_progress() -> bool {
    TIMER_TICKS.load(Ordering::Acquire) == TIMER_DELIVERIES
        && BSP_IRQ.load(Ordering::Acquire) == 1
        && AP_FIRST_PROGRESS.load(Ordering::Acquire) != 0
}
