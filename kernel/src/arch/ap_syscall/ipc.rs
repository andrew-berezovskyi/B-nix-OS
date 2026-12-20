//! Native AP receive with BSP-owned checked delivery while the user root is inactive.

use super::{
    EFER, EntryScratch, FS, Frame, GS, KGS, REQUEST_WAIT, bnix_ap_sys_enter, bnix_ap_syscall_entry,
    rdmsr, wait, wrmsr,
};
use crate::{
    arch::{ap_wake, apic, mp, paging, serial, user},
    boot::mp::Boot,
    memory::paging::{Error, Tables},
    process::{
        elf::{STACK_TOP, load_ap_probe},
        ipc_slot::{IPC_ACCESS, IpcMessage, IpcSlot},
    },
};
use bnix_lifecycle::{Credentials, INIT, ProcessTable};
use bnix_memory::{FRAME_BYTES, FrameAllocator};
use core::cell::UnsafeCell;
use core::mem::size_of;
use core::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};

pub(crate) const ENABLED: bool = cfg!(bnix_ap_elf_ipc);
const DESTINATION: u64 = STACK_TOP - FRAME_BYTES;
const PAYLOAD: &[u8; 24] = b"bnix-smp-ipc: payload 01";
const BAD_ADDRESS: i64 = -14;
const PARK: u32 = 5;
const EXIT: u32 = 37;
const PUBLISHED: u8 = 1;
const RUNNING: u8 = 2;
const PARKED: u8 = 3;
const DELIVERED: u8 = 4;
const RESUMING: u8 = 5;
const FINISHED: u8 = 6;
const STAR: u32 = 0xc000_0081;
const LSTAR: u32 = 0xc000_0082;
const FMASK: u32 = 0xc000_0084;

static PHASE: AtomicU8 = AtomicU8::new(0);
static OWNER: AtomicUsize = AtomicUsize::new(usize::MAX);
static ID: AtomicU32 = AtomicU32::new(u32::MAX);
static KERNEL_ROOT: AtomicU64 = AtomicU64::new(0);
static USER_ROOT: AtomicU64 = AtomicU64::new(0);
static ENTRY: AtomicU64 = AtomicU64::new(0);
static STACK: AtomicU64 = AtomicU64::new(0);
static RSP0: AtomicU64 = AtomicU64::new(0);
static REJECTED: AtomicU8 = AtomicU8::new(0);
static ACKNOWLEDGED_ROOT: AtomicU64 = AtomicU64::new(0);

struct Local {
    scratch: UnsafeCell<EntryScratch>,
    saved: UnsafeCell<Option<Frame>>,
}

// SAFETY: Only the registered receiving AP accesses scratch and the saved
// frame. Its syscall and supervisor paths are serialized with IF masked.
unsafe impl Sync for Local {}

static LOCAL: Local = Local {
    scratch: UnsafeCell::new(EntryScratch::new(0, 0)),
    saved: UnsafeCell::new(None),
};

unsafe extern "C" {
    fn bnix_ap_sys_resume(frame: *const Frame, root: u64, scratch: *mut EntryScratch) -> u32;
}

#[cfg(not(bnix_ap_elf_ipc))]
const ELF: &[u8] = &[];
#[cfg(bnix_ap_elf_ipc)]
const ELF: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/ap-ipc-probe.elf"));

pub(crate) fn run_bsp(
    tables: &Tables,
    frames: &mut FrameAllocator<'_>,
    boot: &Boot,
) -> Result<(), Error> {
    if !ENABLED
        || !paging::interrupts_disabled()
        || mp::native_bsp_slot().map(mp::NativeCpuSlot::index) != Some(boot.bsp())
    {
        return Err(Error::Control("AP native IPC not owned by the BSP"));
    }
    let (slot, &id) = boot
        .cpus()
        .iter()
        .enumerate()
        .find(|&(slot, _)| slot != boot.bsp())
        .ok_or(Error::Control("AP native IPC requires an AP"))?;
    let kernel_root = paging::root();
    let mut ids = ProcessTable::<2>::new(Credentials {
        uid: 1000,
        gid: 1000,
    })
    .map_err(|_| Error::Control("AP IPC sender identity"))?;
    let peer = ids
        .spawn(INIT)
        .map_err(|_| Error::Control("AP IPC receiver identity"))?;
    let mut endpoint = IpcSlot::new(INIT, peer);
    let payload = IpcMessage::from_slice(PAYLOAD).ok_or(Error::Control("AP IPC payload size"))?;

    let count = frames.available();
    let (mut space, entry, stack) = load_ap_probe(tables, frames, ELF, &[b"ap-ipc-probe"])
        .map_err(|_| Error::Control("AP IPC ELF rejected"))?;
    let root = space.root();
    let retained = frames.available();
    if root == kernel_root
        || retained >= count
        || !space.valid_return(entry, stack)
        || space
            .validate_user_write(DESTINATION, PAYLOAD.len())
            .is_err()
        || space.validate_user_write(0, PAYLOAD.len()).is_ok()
    {
        space.destroy(frames);
        return Err(Error::Control("AP IPC user root or buffer rejected"));
    }

    ID.store(id, Ordering::Relaxed);
    KERNEL_ROOT.store(kernel_root, Ordering::Relaxed);
    USER_ROOT.store(root, Ordering::Relaxed);
    ENTRY.store(entry, Ordering::Relaxed);
    STACK.store(stack, Ordering::Relaxed);
    PHASE.store(PUBLISHED, Ordering::Release);
    OWNER.store(slot, Ordering::Release);

    // Keep the root in the BSP allocator's custody on any uncertain
    // handoff. Only a matched terminal result permits frame reclamation.
    apic::with_bsp_lapic(boot, |device| {
        ap_wake::send_generation(device, id, 1)?;
        if PHASE.load(Ordering::Acquire) != PARKED
            || REJECTED.load(Ordering::Relaxed) != 1
            || paging::root() != kernel_root
            || !paging::interrupts_disabled()
        {
            return Err("AP IPC did not acknowledge a safely parked receiver");
        }
        if endpoint.send(INIT, peer.get(), payload) != Ok(PAYLOAD.len()) {
            return Err("AP IPC rejected its authorized sender");
        }
        let bytes = endpoint
            .payload_for(peer, INIT.get())
            .map_err(|_| "AP IPC receive authority")?
            .ok_or("AP IPC queued payload absent")?;
        space
            .copy_to_user(DESTINATION, bytes)
            .map_err(|_| "AP IPC checked destination copy failed")?;
        endpoint.consume();
        PHASE.store(DELIVERED, Ordering::Release);
        ap_wake::send_generation(device, id, 2)?;
        if PHASE.load(Ordering::Acquire) != FINISHED
            || ACKNOWLEDGED_ROOT.load(Ordering::Relaxed) != root
            || paging::root() != kernel_root
            || !paging::interrupts_disabled()
            || frames.available() != retained
        {
            return Err("AP IPC terminal acknowledgement invalid");
        }
        Ok(())
    })
    .map_err(Error::Control)?;
    space.destroy(frames);
    if frames.available() != count {
        return Err(Error::Control("AP IPC frame recovery failed"));
    }
    let cpus = boot.cpus().len();
    serial::line(format_args!(
        "BNIX_AP_ELF_IPC_OK cpus={cpus} ap_slot={slot} wakes=2 parked=1 delivered=24 bad_address=1 exit=37 roots=restored frames=restored"
    ));
    Ok(())
}

pub(in crate::arch) fn run_ap(slot: usize, id: u32, kernel: u64, rsp0: u64, top: u64, bytes: u64) {
    if !wait(REQUEST_WAIT, || OWNER.load(Ordering::Acquire) != usize::MAX)
        || OWNER.load(Ordering::Relaxed) != slot
        || !mp::registered_ap(slot, id)
        || super::super::cpu::detect().is_err()
        || !paging::interrupts_disabled()
        || paging::root() != kernel
        || KERNEL_ROOT.load(Ordering::Relaxed) != kernel
        || ID.load(Ordering::Relaxed) != id
        || rsp0 == 0
    {
        return;
    }

    let root = USER_ROOT.load(Ordering::Relaxed);
    let scratch = LOCAL.scratch.get();
    user::init_extended_state(false);
    RSP0.store(rsp0, Ordering::Relaxed);
    let msrs = [EFER, FS, GS, KGS, STAR, LSTAR, FMASK];
    // SAFETY: This registered AP owns the MSRs and scratch, stays IF-masked,
    // and uses the installed AP-native DPL0 entry under a retained root.
    let saved_msrs = unsafe {
        let saved = msrs.map(|msr| rdmsr(msr));
        scratch.write(EntryScratch::new(rsp0, scratch.addr() as u64));
        wrmsr(FS, 0);
        wrmsr(GS, 0);
        wrmsr(KGS, scratch.addr() as u64);
        wrmsr(STAR, 0x08_u64 << 32);
        wrmsr(LSTAR, bnix_ap_syscall_entry as usize as u64);
        wrmsr(FMASK, 0x0005_7700);
        wrmsr(EFER, saved[0] | 1);
        saved
    };

    ap_wake::run_jobs(id, top, bytes, 2, |generation| {
        if !paging::interrupts_disabled()
            || paging::root() != kernel
            || !mp::registered_ap(slot, id)
        {
            return Err("AP IPC supervisor owner changed");
        }
        if generation == 1 {
            if PHASE
                .compare_exchange(PUBLISHED, RUNNING, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
            {
                return Err("AP IPC first generation already claimed");
            }
            // SAFETY: The BSP retains the checked user root, initial stack
            // and entry, and the current AP exclusively owns its scratch.
            let result = unsafe {
                bnix_ap_sys_enter(
                    ENTRY.load(Ordering::Relaxed),
                    STACK.load(Ordering::Relaxed),
                    root,
                    scratch,
                    2,
                )
            };
            if result != PARK || paging::root() != kernel || !paging::interrupts_disabled() {
                return Err("AP IPC receive did not return to the supervisor dispatcher");
            }
            PHASE.store(PARKED, Ordering::Release);
            return Ok(());
        }

        if PHASE
            .compare_exchange(DELIVERED, RESUMING, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err("AP IPC second generation did not publish delivery");
        }
        // SAFETY: The matched AP is masked and the first syscall has
        // returned. The saved frame is never accessible to the BSP.
        let Some(mut frame) = (unsafe { (*LOCAL.saved.get()).take() }) else {
            return Err("AP IPC saved continuation missing");
        };
        if !valid_frame(&frame) {
            return Err("AP IPC saved continuation changed");
        }
        frame.registers[14] = PAYLOAD.len() as u64;
        // SAFETY: Exact same registered AP, pinned root and full user frame,
        // with the legacy FP image retained while the AP was parked.
        let result = unsafe { bnix_ap_sys_resume(&frame, root, scratch) };
        if result != 1 || paging::root() != kernel || !paging::interrupts_disabled() {
            return Err("AP IPC resumed task did not complete");
        }
        // SAFETY: The task's terminal return restored kernel CR3 and IF.
        // These are the same local MSRs saved before the first wake.
        unsafe {
            for (msr, value) in msrs.into_iter().zip(saved_msrs) {
                wrmsr(msr, value);
            }
        }
        ACKNOWLEDGED_ROOT.store(root, Ordering::Relaxed);
        PHASE.store(FINISHED, Ordering::Release);
        Ok(())
    });
}

fn valid_frame(frame: &Frame) -> bool {
    let entry = ENTRY.load(Ordering::Relaxed);
    frame.cs == user::USER_CS
        && frame.ss == user::USER_SS
        && frame.flags & (1 << 9) == 0
        && frame.sp == STACK.load(Ordering::Relaxed)
        && (entry..entry + 256).contains(&frame.ip)
}

pub(super) fn dispatch(frame: *mut Frame, scratch: *const EntryScratch, fs: u64, gs: u64) -> u32 {
    let phase = PHASE.load(Ordering::Acquire);
    if !matches!(phase, RUNNING | RESUMING)
        || !paging::interrupts_disabled()
        || !mp::registered_ap(OWNER.load(Ordering::Relaxed), ID.load(Ordering::Relaxed))
        || paging::root() != USER_ROOT.load(Ordering::Relaxed)
        || !core::ptr::eq(scratch, LOCAL.scratch.get())
        || RSP0
            .load(Ordering::Relaxed)
            .checked_sub(size_of::<Frame>() as u64)
            != Some(frame.addr() as u64)
        || fs != 0
        || gs != 0
    {
        return 2;
    }
    // SAFETY: The exact AP owner, root, scratch and RSP0 bounds were
    // verified. The supervisor frame contains integer user addresses only.
    let frame = unsafe { &mut *frame };
    if !valid_frame(frame) {
        return 2;
    }
    match (phase, frame.registers[14]) {
        (RESUMING, bnix_abi::syscall::EXIT) if frame.registers[9] == u64::from(EXIT) => 1,
        (RUNNING, bnix_abi::syscall::RECEIVE) => {
            if frame.registers[9] != INIT.get() {
                frame.registers[14] = IPC_ACCESS as u64;
                return 0;
            }
            if frame.registers[10] != DESTINATION || frame.registers[11] != PAYLOAD.len() as u64 {
                REJECTED.fetch_add(1, Ordering::Relaxed);
                frame.registers[14] = BAD_ADDRESS as u64;
                return 0;
            }
            // SAFETY: This AP owns the frame while IF is masked. No direct
            // user copy occurs until the BSP observes PARKED at kernel CR3.
            let saved = unsafe { &mut *LOCAL.saved.get() };
            if saved.is_some() {
                return 2;
            }
            *saved = Some(*frame);
            PARK
        }
        _ => 2,
    }
}
