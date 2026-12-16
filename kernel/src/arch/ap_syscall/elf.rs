//! One AP runs a real initramfs ELF through its private terminal entry.

use super::{
    EFER, EntryScratch, FS, Frame, GS, KGS, REQUEST_WAIT, WAIT, bnix_ap_sys_enter,
    bnix_ap_syscall_entry, rdmsr, wait, wrmsr,
};
use crate::{
    arch::{mp, paging, serial, user},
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

const PATH: &str = "/bin/shell";
const EXIT_STATUS: u32 = 23;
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
    owner: AtomicUsize,
    lapic: AtomicU32,
    kernel_root: AtomicU64,
    root: AtomicU64,
    entry: AtomicU64,
    stack: AtomicU64,
    rsp0: AtomicU64,
    exit: AtomicU32,
    acknowledged_root: AtomicU64,
    rejected: AtomicUsize,
    scratch: UnsafeCell<EntryScratch>,
}

// SAFETY: Before publication the BSP writes atomic request fields. The
// designated hardware CPU alone can claim the request or touch its scratch.
// A terminal release follows restoration of the AP's kernel root and MSRs.
unsafe impl Sync for Request {}

static REQUEST: Request = Request {
    phase: AtomicU8::new(EMPTY),
    owner: AtomicUsize::new(usize::MAX),
    lapic: AtomicU32::new(u32::MAX),
    kernel_root: AtomicU64::new(0),
    root: AtomicU64::new(0),
    entry: AtomicU64::new(0),
    stack: AtomicU64::new(0),
    rsp0: AtomicU64::new(0),
    exit: AtomicU32::new(u32::MAX),
    acknowledged_root: AtomicU64::new(0),
    rejected: AtomicUsize::new(0),
    scratch: UnsafeCell::new(EntryScratch::new(0, 0)),
};

impl Request {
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
    REQUEST.root.store(root, Ordering::Relaxed);
    REQUEST.entry.store(entry, Ordering::Relaxed);
    REQUEST.stack.store(stack, Ordering::Relaxed);
    REQUEST.phase.store(PUBLISHED, Ordering::Release);

    let cpus = boot.cpus().len();
    let others = cpus - 2;
    let finished = wait(WAIT, || match REQUEST.phase.load(Ordering::Acquire) {
        FAILED => true,
        COMPLETE => REQUEST.rejected.load(Ordering::Acquire) == others,
        _ => false,
    });
    if !finished
        || REQUEST.phase.load(Ordering::Acquire) != COMPLETE
        || REQUEST.acknowledged_root.load(Ordering::Relaxed) != root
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

    let user_root = REQUEST.root.load(Ordering::Relaxed);
    if root != paging::root()
        || root != REQUEST.kernel_root.load(Ordering::Relaxed)
        || root == user_root
        || rsp0 == 0
        || super::super::cpu::detect().is_err()
    {
        REQUEST.phase.store(FAILED, Ordering::Release);
        return;
    }
    user::init_extended_state(false);
    REQUEST.rsp0.store(rsp0, Ordering::Relaxed);
    let scratch = REQUEST.scratch.get();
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
        let result = bnix_ap_sys_enter(
            REQUEST.entry.load(Ordering::Relaxed),
            REQUEST.stack.load(Ordering::Relaxed),
            user_root,
            scratch,
        );
        for (register, value) in [EFER, FS, GS, KGS, STAR, LSTAR, FMASK]
            .into_iter()
            .zip(saved)
        {
            wrmsr(register, value);
        }
        result
    };
    if terminal == 1
        && paging::root() == root
        && paging::interrupts_disabled()
        && mp::registered_ap(slot, lapic)
    {
        REQUEST
            .acknowledged_root
            .store(user_root, Ordering::Relaxed);
        REQUEST.phase.store(COMPLETE, Ordering::Release);
    } else {
        REQUEST.phase.store(FAILED, Ordering::Release);
    }
}

pub(super) fn check_exit(
    frame: *const Frame,
    scratch: *const EntryScratch,
    fs: u64,
    gs: u64,
) -> u32 {
    if !core::ptr::eq(REQUEST.scratch.get(), scratch)
        || REQUEST.phase.load(Ordering::Acquire) != RUNNING
        || !mp::registered_ap(
            REQUEST.owner.load(Ordering::Relaxed),
            REQUEST.lapic.load(Ordering::Relaxed),
        )
        || paging::root() != REQUEST.root.load(Ordering::Relaxed)
        || REQUEST
            .rsp0
            .load(Ordering::Relaxed)
            .checked_sub(size_of::<Frame>() as u64)
            != Some(frame.addr() as u64)
        || fs != 0
        || gs != 0
    {
        return 2;
    }

    // SAFETY: The assembly frame has the exact registered AP's RSP0 address.
    // It holds only integer values. No user pointer is dereferenced.
    let frame = unsafe { &*frame };
    let status = frame.registers[9]; // RDI
    if frame.cs != user::USER_CS
        || frame.ss != user::USER_SS
        || frame.flags & (1 << 9) != 0
        || !(STACK_GUARD + bnix_memory::FRAME_BYTES..STACK_TOP).contains(&frame.sp)
        || frame.registers[14] != bnix_abi::syscall::EXIT
        || status > u64::from(u32::MAX)
    {
        return 2;
    }
    REQUEST.exit.store(status as u32, Ordering::Relaxed);
    1
}
