//! Fixed user instruction streams on one AP without BSP scheduler state.

use super::{paging, serial};
use crate::{
    boot::mp::Boot,
    memory::paging::{Error, Permissions, Tables, space::AddressSpace},
};
use bnix_memory::{FRAME_BYTES, FrameAllocator};
use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering};

pub(crate) const STRESS_TEST: bool = match option_env!("BNIX_AP_STRESS_TEST") {
    Some(value) => matches!(value.as_bytes(), [b'1']),
    None => false,
};
pub(crate) const QUEUE_TEST: bool = super::ap_owner::ENABLED
    || STRESS_TEST
    || match option_env!("BNIX_AP_QUEUE_TEST") {
        Some(value) => matches!(value.as_bytes(), [b'1']),
        None => false,
    };
pub(crate) const ENABLED: bool = QUEUE_TEST
    || match option_env!("BNIX_AP_RING3_TEST") {
        Some(value) => matches!(value.as_bytes(), [b'1']),
        None => false,
    };
pub(crate) const VECTOR: usize = 0x81;
const TOKEN: u32 = 0x6b40_5003;
const QUEUE_INPUTS: [u32; 2] = [0x26, 0x79];
const ENTRY: u64 = 0x40_0000;
const STACK: u64 = 0x80_0000;
const INITIAL_SP: u64 = STACK + FRAME_BYTES - 16;
const USER_CS: u64 = 0x23;
const USER_SS: u64 = 0x1b;
const COMPLETE: u8 = 1;
const FAILED: u8 = 2;

static TARGET: AtomicU32 = AtomicU32::new(u32::MAX);
static TURN: AtomicU32 = AtomicU32::new(u32::MAX);
static EXPECTED_TLS: AtomicU64 = AtomicU64::new(0);
static ROOT: AtomicU64 = AtomicU64::new(0);
static ROOT_SECOND: AtomicU64 = AtomicU64::new(0);
static ACTIVE_ROOT: AtomicU64 = AtomicU64::new(0);
static EXPECTED_TOKEN: AtomicU32 = AtomicU32::new(0);
static RETURNED: AtomicU8 = AtomicU8::new(0);
static STACK_TOP: AtomicU64 = AtomicU64::new(0);
static STATUS: AtomicU8 = AtomicU8::new(0);

global_asm!(include_str!("ap_ring3.S"), token = const TOKEN, vector = const VECTOR,
    user_ss = const USER_SS, user_cs = const USER_CS, stress = const STRESS_TEST as u8);

unsafe extern "C" {
    static bnix_ap_ring3_code: u8;
    static bnix_ap_ring3_after_gate: u8;
    static bnix_ap_ring3_end: u8;
    static bnix_ap_queue_code: u8;
    static bnix_ap_queue_after_gate: u8;
    static bnix_ap_queue_end: u8;
    static bnix_ap_stress_code: u8;
    static bnix_ap_stress_after_gate: u8;
    static bnix_ap_stress_end: u8;
    fn bnix_ap_ring3_enter(entry: u64, sp: u64, root: u64, tls: u64) -> u32;
    pub(crate) fn bnix_ap_ring3_gate();
}

pub(crate) fn designate(id: u32) {
    TARGET.store(id, Ordering::Release);
}

fn wait_for<T>(bound: usize, mut read: impl FnMut() -> Option<T>) -> Option<T> {
    for _ in 0..bound {
        if let Some(value) = read() {
            return Some(value);
        }
        core::hint::spin_loop();
    }
    None
}

pub(crate) fn run_bsp(
    tables: &Tables,
    frames: &mut FrameAllocator<'_>,
    topology: &Boot,
) -> Result<(), Error> {
    let id = TARGET.load(Ordering::Acquire);
    if id == u32::MAX || !paging::interrupts_disabled() {
        return Err(Error::Control(
            "AP Ring 3 requires a parked target and masked BSP",
        ));
    }
    if STRESS_TEST {
        for (slot, &id) in topology.cpus().iter().enumerate() {
            if slot != topology.bsp() {
                run_jobs(tables, frames, topology, id)?;
            }
        }
        let cpus = topology.cpus().len();
        let aps = cpus - 1;
        let jobs = aps * 2;
        serial::line(format_args!(
            "BNIX_AP_STRESS_OK cpus={cpus} aps={aps} ipis={aps} jobs={jobs} tls=isolated fpu=isolated roots=restored frames=restored"
        ));
        return Ok(());
    }
    run_jobs(tables, frames, topology, id)
}

fn job_input(id: u32, index: usize) -> (u32, u64) {
    if STRESS_TEST {
        (
            QUEUE_INPUTS[index] + (id << 8),
            STACK + 0x40 * (index as u64 + 1),
        )
    } else {
        (QUEUE_INPUTS[index], INITIAL_SP)
    }
}

fn run_jobs(
    tables: &Tables,
    frames: &mut FrameAllocator<'_>,
    topology: &Boot,
    id: u32,
) -> Result<(), Error> {
    let kernel_root = paging::root();
    let available = frames.available();
    let first = prepare(tables, frames, QUEUE_TEST.then_some(job_input(id, 0)))?;
    let second = if QUEUE_TEST {
        match prepare(tables, frames, Some(job_input(id, 1))) {
            Ok(space) => Some(space),
            Err(error) => {
                first.destroy(frames);
                return Err(error);
            }
        }
    } else {
        None
    };
    if let Some(space) = &second {
        assert_ne!(space.root(), first.root());
        ROOT_SECOND.store(space.root(), Ordering::Relaxed);
    }
    // Transfer only immutable root addresses. Keep ownership of all pages
    // until the AP has acknowledged both jobs from its kernel root.
    if STRESS_TEST {
        // The previous AP scrubbed and acknowledged from its kernel root.
        STATUS.store(0, Ordering::Relaxed);
        RETURNED.store(0, Ordering::Relaxed);
    }
    let owned_frames = frames.available();
    let wrong_ap = if super::ap_owner::ENABLED {
        super::ap_owner::publish(topology, id).map_err(Error::Control)?
    } else {
        false
    };
    ROOT.store(first.root(), Ordering::Release);
    if STRESS_TEST {
        TURN.store(id, Ordering::Release);
    }
    if QUEUE_TEST {
        super::apic::wake_target(topology, id).map_err(Error::Control)?;
    }
    if super::ap_owner::ENABLED {
        if !super::ap_owner::await_retirement()
            || STATUS.load(Ordering::Acquire) != 0
            || owned_frames >= available
            || frames.available() != owned_frames
        {
            return Err(Error::Control(
                "AP grant did not retain both roots before acknowledgment",
            ));
        }
        super::ap_owner::permit_ack();
    }
    let completed = wait_for(20_000_000, || match STATUS.load(Ordering::Acquire) {
        0 => None,
        state => Some(state),
    });
    let expected_jobs = if QUEUE_TEST { 2 } else { 1 };
    if completed != Some(COMPLETE)
        || RETURNED.load(Ordering::Relaxed) != expected_jobs
        || paging::root() != kernel_root
        || !paging::interrupts_disabled()
    {
        return Err(Error::Control(
            "AP job completion or root restoration failed",
        ));
    }
    let first_token = if QUEUE_TEST {
        TOKEN + job_input(id, 0).0
    } else {
        TOKEN
    };
    let first_ok = witness(&first, first_token);
    let second_ok = second
        .as_ref()
        .is_none_or(|space| witness(space, TOKEN + job_input(id, 1).0));
    first.destroy(frames);
    if let Some(space) = second {
        space.destroy(frames);
    }
    if !first_ok || !second_ok || frames.available() != available {
        return Err(Error::Control(
            "AP Ring 3 stack witness or frame recovery failed",
        ));
    }
    let cpus = topology.cpus().len();
    if STRESS_TEST {
        return Ok(());
    }
    if super::ap_owner::ENABLED {
        let wrong_ap = u8::from(wrong_ap);
        serial::line(format_args!(
            "BNIX_AP_OWNER_OK cpus={cpus} ap={id} grants=2 claims=2 wrong=2 wrong_ap={wrong_ap} duplicate=2 runs=2 retained=1 frames=restored"
        ));
    } else if QUEUE_TEST {
        serial::line(format_args!(
            "BNIX_AP_QUEUE_OK cpus={cpus} ap={id} ipis=1 jobs=2 roots=2 returns=2 isolated=1 frames=restored"
        ));
    } else {
        serial::line(format_args!(
            "BNIX_AP_RING3_OK cpus={cpus} ap={id} cpl=3 gates=1 rsp0=guarded roots=restored frames=restored"
        ));
    }
    Ok(())
}

fn witness(space: &AddressSpace<'_>, expected: u32) -> bool {
    let mut witness = [0; 8];
    space.copy_from_user(INITIAL_SP - 8, &mut witness).is_ok()
        && u64::from_le_bytes(witness) == u64::from(expected)
}

fn prepare<'a>(
    tables: &'a Tables,
    frames: &mut FrameAllocator<'_>,
    input: Option<(u32, u64)>,
) -> Result<AddressSpace<'a>, Error> {
    let mut space = AddressSpace::new(tables, frames)?;
    if let Err(error) = prepare_space(&mut space, frames, input) {
        space.destroy(frames);
        return Err(error);
    }
    Ok(space)
}

fn prepare_space(
    space: &mut AddressSpace<'_>,
    frames: &mut FrameAllocator<'_>,
    input: Option<(u32, u64)>,
) -> Result<(), Error> {
    let staging = Permissions {
        writable: true,
        executable: false,
    };
    space.map(ENTRY, staging, frames)?;
    space.map(STACK, staging, frames)?;
    let (start, end) = if STRESS_TEST {
        let (seed, tls) = input.ok_or(Error::InvalidBootMapping)?;
        space.copy_to_user(tls, &seed.to_le_bytes())?;
        (
            core::ptr::addr_of!(bnix_ap_stress_code),
            core::ptr::addr_of!(bnix_ap_stress_end),
        )
    } else if let Some((value, address)) = input {
        space.copy_to_user(address, &value.to_le_bytes())?;
        (
            core::ptr::addr_of!(bnix_ap_queue_code),
            core::ptr::addr_of!(bnix_ap_queue_end),
        )
    } else {
        (
            core::ptr::addr_of!(bnix_ap_ring3_code),
            core::ptr::addr_of!(bnix_ap_ring3_end),
        )
    };
    let len = end.addr() - start.addr();
    // SAFETY: Each assembly payload has its own immutable contiguous .rodata labels.
    let payload = unsafe { core::slice::from_raw_parts(start, len) };
    space.copy_to_user(ENTRY, payload)?;
    space.protect(
        ENTRY,
        Permissions {
            writable: false,
            executable: true,
        },
    )?;
    if !space.valid_return(ENTRY, INITIAL_SP)
        || space.validate_user_write(STACK - 1, 1).is_ok()
        || space.validate_user_write(ENTRY, 1).is_ok()
    {
        return Err(Error::InvalidHierarchy);
    }
    Ok(())
}

struct Job {
    root: u64,
    token: u32,
    tls: u64,
}

pub(crate) fn run_ap(id: u32, kernel_root: u64, rsp0: u64) {
    if super::ap_owner::ENABLED && id != TARGET.load(Ordering::Acquire) {
        super::ap_owner::observe_wrong_actor(id);
        return;
    }
    if STRESS_TEST {
        if wait_for(250_000_000, || {
            (TURN.load(Ordering::Acquire) == id).then_some(())
        })
        .is_none()
        {
            return;
        }
    } else if id != TARGET.load(Ordering::Acquire) {
        return;
    }
    if QUEUE_TEST && !super::apic::run_ap(id) {
        STATUS.store(FAILED, Ordering::Release);
        return;
    }
    let Some(root) = wait_for(250_000_000, || match ROOT.load(Ordering::Acquire) {
        0 => None,
        root => Some(root),
    }) else {
        STATUS.store(FAILED, Ordering::Release);
        return;
    };
    let single = [Job {
        root,
        token: TOKEN,
        tls: 0,
    }];
    let queue = [
        Job {
            root,
            token: TOKEN + job_input(id, 0).0,
            tls: job_input(id, 0).1,
        },
        Job {
            root: ROOT_SECOND.load(Ordering::Relaxed),
            token: TOKEN + job_input(id, 1).0,
            tls: job_input(id, 1).1,
        },
    ];
    let jobs = if QUEUE_TEST { &queue[..] } else { &single[..] };
    STACK_TOP.store(rsp0, Ordering::Relaxed);
    if STRESS_TEST && super::cpu::detect().is_err() {
        STATUS.store(FAILED, Ordering::Release);
        return;
    }
    restrict_user_state();
    for (index, job) in jobs.iter().enumerate() {
        let grant = if super::ap_owner::ENABLED {
            match super::ap_owner::claim(id, index) {
                Ok(grant) => Some(grant),
                Err(_) => {
                    STATUS.store(FAILED, Ordering::Release);
                    return;
                }
            }
        } else {
            None
        };
        if job.root == 0 || job.root == kernel_root {
            STATUS.store(FAILED, Ordering::Release);
            return;
        }
        ACTIVE_ROOT.store(job.root, Ordering::Relaxed);
        EXPECTED_TOKEN.store(job.token, Ordering::Relaxed);
        EXPECTED_TLS.store(job.tls, Ordering::Relaxed);
        // SAFETY: The BSP owns this immutable root with checked RX code, its
        // own RW/NX stack and supervisor mappings. This AP has a dedicated
        // GDT/TSS, RSP0, bootstrap stack and completion gate. IF remains clear.
        let accepted = unsafe { bnix_ap_ring3_enter(ENTRY, INITIAL_SP, job.root, job.tls) } == 1;
        if !accepted || paging::root() != kernel_root || !paging::interrupts_disabled() {
            STATUS.store(FAILED, Ordering::Release);
            return;
        }
        if grant
            .as_ref()
            .is_some_and(|grant| super::ap_owner::retire(id, grant).is_err())
        {
            STATUS.store(FAILED, Ordering::Release);
            return;
        }
        RETURNED.fetch_add(1, Ordering::Relaxed);
    }
    if super::ap_owner::ENABLED && !super::ap_owner::await_ack_permission() {
        STATUS.store(FAILED, Ordering::Release);
        return;
    }
    STATUS.store(COMPLETE, Ordering::Release);
}

fn restrict_user_state() {
    let cr0: u64;
    let cr4: u64;
    // SAFETY: The parked CPL0 AP owns its CPU registers. Non-stress fixtures
    // deny FP use. Stress mode uses only the guarded assembly FP/TLS path
    // after confirming the local CPU features. No mode exposes SYSCALL.
    unsafe {
        asm!("mov {}, cr0", out(reg) cr0, options(nomem, nostack, preserves_flags));
        asm!("mov {}, cr4", out(reg) cr4, options(nomem, nostack, preserves_flags));
        let cr0 = if STRESS_TEST {
            (cr0 & !((1 << 2) | (1 << 3))) | (1 << 1) | (1 << 5)
        } else {
            cr0 | (1 << 3)
        };
        let cr4 =
            cr4 & !((1 << 16) | (1 << 18)) | if STRESS_TEST { (1 << 9) | (1 << 10) } else { 0 };
        asm!("mov cr0, {}", in(reg) cr0, options(nostack, preserves_flags));
        asm!("mov cr4, {}", in(reg) cr4, options(nostack, preserves_flags));
        asm!("mov fs, ax", "mov gs, ax", in("ax") 0_u16, options(nostack, preserves_flags));
        for register in [0xc000_0100_u32, 0xc000_0101, 0xc000_0102] {
            asm!("wrmsr", in("ecx") register, in("eax") 0_u32, in("edx") 0_u32, options(nostack, preserves_flags));
        }
        let low: u32;
        let high: u32;
        asm!("rdmsr", in("ecx") 0xc000_0080_u32, out("eax") low, out("edx") high,
            options(nomem, nostack, preserves_flags));
        asm!("wrmsr", in("ecx") 0xc000_0080_u32, in("eax") (low & !(1 | (1 << 14))), in("edx") high,
            options(nostack, preserves_flags));
    }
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
extern "C" fn bnix_ap_ring3_verify(
    frame: *const HardwareFrame,
    token: u64,
    xmm: u32,
    tls: u64,
    residue: u32,
) -> u32 {
    let stack = STACK_TOP.load(Ordering::Relaxed);
    if stack.checked_sub(size_of::<HardwareFrame>() as u64) != Some(frame.addr() as u64)
        || paging::root() != ACTIVE_ROOT.load(Ordering::Relaxed)
        || !paging::interrupts_disabled()
        || token != u64::from(EXPECTED_TOKEN.load(Ordering::Relaxed))
        || (STRESS_TEST
            && (u64::from(xmm) != token
                || tls != EXPECTED_TLS.load(Ordering::Relaxed)
                || residue != 0))
    {
        return 0;
    }
    // SAFETY: The dedicated cross-privilege gate received the CPU-built
    // five-word frame at the exact top of this AP's private RSP0 stack.
    let frame = unsafe { &*frame };
    let (start, after) = if STRESS_TEST {
        (
            core::ptr::addr_of!(bnix_ap_stress_code),
            core::ptr::addr_of!(bnix_ap_stress_after_gate),
        )
    } else if QUEUE_TEST {
        (
            core::ptr::addr_of!(bnix_ap_queue_code),
            core::ptr::addr_of!(bnix_ap_queue_after_gate),
        )
    } else {
        (
            core::ptr::addr_of!(bnix_ap_ring3_code),
            core::ptr::addr_of!(bnix_ap_ring3_after_gate),
        )
    };
    let offset = after.addr() - start.addr();
    u32::from(
        frame.ip == ENTRY + offset as u64
            && frame.cs == USER_CS
            && frame.ss == USER_SS
            && frame.sp == INITIAL_SP - 8
            && frame.flags == 2,
    )
}
