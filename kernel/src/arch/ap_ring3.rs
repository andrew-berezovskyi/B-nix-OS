//! Fixed user instruction streams on one AP without BSP scheduler state.

use super::{paging, serial};
use crate::{
    boot::mp::Boot,
    memory::paging::{Error, Permissions, Tables, space::AddressSpace},
};
use bnix_memory::{FRAME_BYTES, FrameAllocator};
use core::arch::{asm, global_asm};
use core::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering};

pub(crate) const QUEUE_TEST: bool = match option_env!("BNIX_AP_QUEUE_TEST") {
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
static ROOT: AtomicU64 = AtomicU64::new(0);
static ROOT_SECOND: AtomicU64 = AtomicU64::new(0);
static ACTIVE_ROOT: AtomicU64 = AtomicU64::new(0);
static EXPECTED_TOKEN: AtomicU32 = AtomicU32::new(0);
static RETURNED: AtomicU8 = AtomicU8::new(0);
static STACK_TOP: AtomicU64 = AtomicU64::new(0);
static STATUS: AtomicU8 = AtomicU8::new(0);

global_asm!(include_str!("ap_ring3.S"), token = const TOKEN, vector = const VECTOR,
    user_ss = const USER_SS, user_cs = const USER_CS);

unsafe extern "C" {
    static bnix_ap_ring3_code: u8;
    static bnix_ap_ring3_after_gate: u8;
    static bnix_ap_ring3_end: u8;
    static bnix_ap_queue_code: u8;
    static bnix_ap_queue_after_gate: u8;
    static bnix_ap_queue_end: u8;
    fn bnix_ap_ring3_enter(entry: u64, sp: u64, root: u64) -> u32;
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
    let kernel_root = paging::root();
    let available = frames.available();
    let first = prepare(tables, frames, QUEUE_TEST.then_some(QUEUE_INPUTS[0]))?;
    let second = if QUEUE_TEST {
        match prepare(tables, frames, Some(QUEUE_INPUTS[1])) {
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
    ROOT.store(first.root(), Ordering::Release);
    if QUEUE_TEST {
        super::apic::wake_target(topology, id).map_err(Error::Control)?;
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
        TOKEN + QUEUE_INPUTS[0]
    } else {
        TOKEN
    };
    let first_ok = witness(&first, first_token);
    let second_ok = second
        .as_ref()
        .is_none_or(|space| witness(space, TOKEN + QUEUE_INPUTS[1]));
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
    if QUEUE_TEST {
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
    input: Option<u32>,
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
    input: Option<u32>,
) -> Result<(), Error> {
    let staging = Permissions {
        writable: true,
        executable: false,
    };
    space.map(ENTRY, staging, frames)?;
    space.map(STACK, staging, frames)?;
    let (start, end) = if let Some(value) = input {
        space.copy_to_user(INITIAL_SP, &value.to_le_bytes())?;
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
}

pub(crate) fn run_ap(id: u32, kernel_root: u64, rsp0: u64) {
    if id != TARGET.load(Ordering::Acquire) {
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
    let single = [Job { root, token: TOKEN }];
    let queue = [
        Job {
            root,
            token: TOKEN + QUEUE_INPUTS[0],
        },
        Job {
            root: ROOT_SECOND.load(Ordering::Relaxed),
            token: TOKEN + QUEUE_INPUTS[1],
        },
    ];
    let jobs = if QUEUE_TEST { &queue[..] } else { &single[..] };
    STACK_TOP.store(rsp0, Ordering::Relaxed);
    restrict_user_state();
    for job in jobs {
        if job.root == 0 || job.root == kernel_root {
            STATUS.store(FAILED, Ordering::Release);
            return;
        }
        ACTIVE_ROOT.store(job.root, Ordering::Relaxed);
        EXPECTED_TOKEN.store(job.token, Ordering::Relaxed);
        // SAFETY: The BSP owns this immutable root with checked RX code, its
        // own RW/NX stack and supervisor mappings. This AP has a dedicated
        // GDT/TSS, RSP0, bootstrap stack and completion gate. IF remains clear.
        let accepted = unsafe { bnix_ap_ring3_enter(ENTRY, INITIAL_SP, job.root) } == 1;
        if !accepted || paging::root() != kernel_root || !paging::interrupts_disabled() {
            STATUS.store(FAILED, Ordering::Release);
            return;
        }
        RETURNED.fetch_add(1, Ordering::Relaxed);
    }
    STATUS.store(COMPLETE, Ordering::Release);
}

fn restrict_user_state() {
    let cr0: u64;
    let cr4: u64;
    // SAFETY: The parked CPL0 AP owns all of its CPU-local registers. CR0.TS
    // denies FP use, and the private profile offers no syscall or TLS ABI.
    unsafe {
        asm!("mov {}, cr0", out(reg) cr0, options(nomem, nostack, preserves_flags));
        asm!("mov {}, cr4", out(reg) cr4, options(nomem, nostack, preserves_flags));
        asm!("mov cr0, {}", in(reg) cr0 | (1 << 3), options(nostack, preserves_flags));
        asm!("mov cr4, {}", in(reg) cr4 & !((1 << 16) | (1 << 18)), options(nostack, preserves_flags));
        asm!("mov fs, ax", "mov gs, ax", in("ax") 0_u16, options(nostack, preserves_flags));
        for register in [0xc000_0100_u32, 0xc000_0101, 0xc000_0102] {
            asm!("wrmsr", in("ecx") register, in("eax") 0_u32, in("edx") 0_u32, options(nostack, preserves_flags));
        }
        let low: u32;
        let high: u32;
        asm!("rdmsr", in("ecx") 0xc000_0080_u32, out("eax") low, out("edx") high,
            options(nomem, nostack, preserves_flags));
        asm!("wrmsr", in("ecx") 0xc000_0080_u32, in("eax") (low & !1), in("edx") high,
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
extern "C" fn bnix_ap_ring3_verify(frame: *const HardwareFrame, token: u64) -> u32 {
    let stack = STACK_TOP.load(Ordering::Relaxed);
    if stack.checked_sub(size_of::<HardwareFrame>() as u64) != Some(frame.addr() as u64)
        || paging::root() != ACTIVE_ROOT.load(Ordering::Relaxed)
        || !paging::interrupts_disabled()
        || token != u64::from(EXPECTED_TOKEN.load(Ordering::Relaxed))
    {
        return 0;
    }
    // SAFETY: The dedicated cross-privilege gate received the CPU-built
    // five-word frame at the exact top of this AP's private RSP0 stack.
    let frame = unsafe { &*frame };
    let (start, after) = if QUEUE_TEST {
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
