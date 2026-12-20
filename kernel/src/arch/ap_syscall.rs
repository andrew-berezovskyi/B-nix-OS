//! AP-only hardware SYSCALL proof with independent page-aligned scratch.

use super::{
    paging, serial,
    syscall_entry::{self, EntryScratch},
    user,
};
use crate::{
    boot::mp::Boot,
    memory::paging::{Error, Permissions, Tables, space::AddressSpace},
};
use bnix_memory::{FRAME_BYTES, FrameAllocator};
use core::arch::{asm, global_asm};
use core::cell::UnsafeCell;
use core::mem::size_of;
use core::sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering};

pub(crate) mod elf;
pub(crate) mod ipc;

pub(crate) const ENABLED: bool = match option_env!("BNIX_AP_SYSCALL_TEST") {
    Some(value) => matches!(value.as_bytes(), [b'1']),
    None => false,
};
const COUNT: usize = 2;
const ENTRY: u64 = 0x40_0000;
const STACK: u64 = 0x80_0000;
const SP: u64 = STACK + FRAME_BYTES - 16;
const FIRST: u32 = 0xa512;
const LAST: u32 = 0xa513;
const REPLY: u32 = 0x144;
const EFER: u32 = 0xc000_0080;
const FS: u32 = 0xc000_0100;
const GS: u32 = 0xc000_0101;
const KGS: u32 = 0xc000_0102;
const USER_DF_AC: u64 = 0x40400;
const COMPLETE: u8 = 1;
const FAILED: u8 = 2;
const REQUEST_WAIT: usize = 250_000_000;
const WAIT: usize = 20_000_000;

struct Slot {
    scratch: UnsafeCell<EntryScratch>,
    id: AtomicU32,
    root: AtomicU64,
    top: AtomicU64,
    calls: AtomicU8,
    status: AtomicU8,
}

// SAFETY: The BSP publishes only atomic metadata. A unique designated AP owns
// the scratch and syscall entry/exit for a slot. Slots never move or alias.
unsafe impl Sync for Slot {}

impl Slot {
    const fn new() -> Self {
        Self {
            scratch: UnsafeCell::new(EntryScratch::new(0, 0)),
            id: AtomicU32::new(u32::MAX),
            root: AtomicU64::new(0),
            top: AtomicU64::new(0),
            calls: AtomicU8::new(0),
            status: AtomicU8::new(0),
        }
    }
}

static SLOTS: [Slot; COUNT] = [const { Slot::new() }; COUNT];
static PARTICIPANTS: AtomicU8 = AtomicU8::new(0);
static FIRST_ARRIVED: AtomicU8 = AtomicU8::new(0);

global_asm!(
    include_str!("syscall_frame.S"),
    include_str!("ap_syscall.S"),
    ipc_enabled = const ipc::ENABLED as u8,
    call_one = const FIRST,
    call_two = const LAST,
    reply = const REPLY,
    user_sp = const syscall_entry::USER_SP,
    rsp0 = const syscall_entry::RSP0,
    supervisor_sp = const syscall_entry::SUPERVISOR_SP,
    supervisor_root = const syscall_entry::SUPERVISOR_ROOT,
    self_pointer = const syscall_entry::SELF_POINTER,
    user_cs = const user::USER_CS,
    user_ss = const user::USER_SS,
);

unsafe extern "C" {
    fn bnix_ap_sys_enter(
        entry: u64,
        stack: u64,
        root: u64,
        scratch: *mut EntryScratch,
        flags: u64,
    ) -> u32;
    fn bnix_ap_syscall_entry();
    static bnix_ap_sys_code: u8;
    static bnix_ap_sys_return: u8;
    static bnix_ap_sys_end_call: u8;
    static bnix_ap_sys_code_end: u8;
}

fn fs(index: usize) -> u64 {
    STACK + 0x40 + index as u64 * 0x80
}
fn gs(index: usize) -> u64 {
    fs(index) + 0x20
}
fn fs_value(index: usize) -> u32 {
    0x20 + index as u32
}
fn gs_value(index: usize) -> u32 {
    0x40 + 2 * index as u32
}
fn token(index: usize) -> u32 {
    0x500 + fs_value(index) + gs_value(index)
}

fn wait(bound: usize, mut condition: impl FnMut() -> bool) -> bool {
    for _ in 0..bound {
        if condition() {
            return true;
        }
        core::hint::spin_loop();
    }
    false
}

pub(crate) fn run_bsp(
    tables: &Tables,
    frames: &mut FrameAllocator<'_>,
    boot: &Boot,
) -> Result<(), Error> {
    if super::mp::native_bsp_slot().map(super::mp::NativeCpuSlot::index) != Some(boot.bsp()) {
        return Err(Error::Control(
            "native BSP descriptor identity disagrees with topology",
        ));
    }
    let kernel_root = paging::root();
    let baseline = frames.available();
    let targets = boot
        .cpus()
        .iter()
        .enumerate()
        .filter_map(|(slot, &id)| (slot != boot.bsp()).then_some(id))
        .take(COUNT);
    let mut spaces: [Option<AddressSpace<'_>>; COUNT] = [None, None];
    let mut count = 0;
    for (index, id) in targets.enumerate() {
        let space = match prepare(tables, frames, index) {
            Ok(space) => space,
            Err(error) => {
                for space in spaces.into_iter().flatten() {
                    space.destroy(frames);
                }
                return Err(error);
            }
        };
        SLOTS[index].id.store(id, Ordering::Relaxed);
        SLOTS[index].root.store(space.root(), Ordering::Relaxed);
        spaces[index] = Some(space);
        count += 1;
    }
    if count == 0 {
        return Err(Error::Control("native AP syscall requires an AP"));
    }
    if count == COUNT {
        assert_ne!(
            SLOTS[0].root.load(Ordering::Relaxed),
            SLOTS[1].root.load(Ordering::Relaxed)
        );
        assert_ne!(
            SLOTS[0].scratch.get().addr() / 4096,
            SLOTS[1].scratch.get().addr() / 4096
        );
    }
    PARTICIPANTS.store(count as u8, Ordering::Release);
    let retained = frames.available();
    for slot in &SLOTS[..count] {
        let arrived = wait(WAIT, || slot.status.load(Ordering::Acquire) != 0);
        if !arrived
            || slot.status.load(Ordering::Acquire) != COMPLETE
            || slot.calls.load(Ordering::Relaxed) != 2
        {
            return Err(Error::Control("native AP syscall did not complete"));
        }
    }
    if count == COUNT {
        let first_top = SLOTS[0].top.load(Ordering::Relaxed);
        let second_top = SLOTS[1].top.load(Ordering::Relaxed);
        if first_top == 0 || second_top == 0 || first_top.abs_diff(second_top) < 4 * FRAME_BYTES {
            return Err(Error::Control("AP syscall RSP0 stacks overlap"));
        }
    }
    if FIRST_ARRIVED.load(Ordering::Acquire) as usize != count
        || paging::root() != kernel_root
        || frames.available() != retained
        || retained >= baseline
    {
        return Err(Error::Control(
            "native AP syscall ownership or root changed",
        ));
    }
    let mut all_witnesses = true;
    for (index, space) in spaces.into_iter().flatten().enumerate() {
        let mut bytes = [0; 8];
        all_witnesses &= space.copy_from_user(SP - 8, &mut bytes).is_ok()
            && u64::from_le_bytes(bytes) == u64::from(token(index));
        space.destroy(frames);
    }
    if !all_witnesses || frames.available() != baseline {
        return Err(Error::Control(
            "native AP syscall witness or frame recovery failed",
        ));
    }
    let cpus = boot.cpus().len();
    let calls = count * 2;
    let overlap = usize::from(count == 2);
    serial::line(format_args!(
        "BNIX_AP_SYSCALL_OK cpus={cpus} aps={count} calls={calls} returns={count} overlap={overlap} fs=preserved gs=preserved xmm=preserved roots=restored frames=restored"
    ));
    Ok(())
}

fn prepare<'a>(
    tables: &'a Tables,
    frames: &mut FrameAllocator<'_>,
    index: usize,
) -> Result<AddressSpace<'a>, Error> {
    let mut space = AddressSpace::new(tables, frames)?;
    let result = (|| {
        let rw = Permissions {
            writable: true,
            executable: false,
        };
        space.map(ENTRY, rw, frames)?;
        space.map(STACK, rw, frames)?;
        let start = core::ptr::addr_of!(bnix_ap_sys_code).addr();
        let end = core::ptr::addr_of!(bnix_ap_sys_code_end).addr();
        // SAFETY: The assembly labels delimit a linked immutable .rodata payload.
        let code = unsafe {
            core::slice::from_raw_parts(core::ptr::with_exposed_provenance(start), end - start)
        };
        space.copy_to_user(ENTRY, code)?;
        space.protect(
            ENTRY,
            Permissions {
                writable: false,
                executable: true,
            },
        )?;
        space.copy_to_user(fs(index), &fs_value(index).to_le_bytes())?;
        space.copy_to_user(gs(index), &gs_value(index).to_le_bytes())?;
        if !space.valid_return(ENTRY, SP) || space.validate_user_write(STACK - 1, 1).is_ok() {
            return Err(Error::InvalidHierarchy);
        }
        Ok(())
    })();
    if let Err(error) = result {
        space.destroy(frames);
        return Err(error);
    }
    Ok(space)
}

pub(super) fn run_ap(id: u32, root: u64, rsp0: u64) {
    if !wait(REQUEST_WAIT, || PARTICIPANTS.load(Ordering::Acquire) != 0) {
        return;
    }
    let Some((index, slot)) = SLOTS
        .iter()
        .enumerate()
        .find(|(_, slot)| slot.id.load(Ordering::Relaxed) == id)
    else {
        return;
    };
    if super::mp::native_bsp_slot().is_some()
        || crate::process::record_fault(6, 0, 0)
        || super::cpu::detect().is_err()
        || !paging::interrupts_disabled()
        || rsp0 == 0
    {
        slot.status.store(FAILED, Ordering::Release);
        return;
    }
    super::user::init_extended_state(false);
    let scratch = slot.scratch.get();
    slot.top.store(rsp0, Ordering::Relaxed);
    // SAFETY: This CPU exclusively owns its slot, descriptors and local MSRs.
    // CPL3 sees only user TLS bases, and FSGSBASE is disabled. The kernel
    // scratch pointer exists only in the privileged alternate-GS MSR.
    let exit = unsafe {
        scratch.write(EntryScratch::new(rsp0, scratch.addr() as u64));
        wrmsr(FS, fs(index));
        wrmsr(GS, gs(index));
        wrmsr(KGS, scratch.addr() as u64);
        wrmsr(0xc000_0081, 0x08_u64 << 32);
        wrmsr(0xc000_0082, bnix_ap_syscall_entry as usize as u64);
        wrmsr(0xc000_0084, 0x0005_7700);
        let efer = rdmsr(EFER);
        wrmsr(EFER, efer | 1);
        let result = bnix_ap_sys_enter(ENTRY, SP, slot.root.load(Ordering::Relaxed), scratch, 2);
        wrmsr(EFER, efer & !1);
        wrmsr(FS, 0);
        wrmsr(GS, 0);
        wrmsr(KGS, 0);
        result
    };
    let completed = exit == 1 && paging::root() == root && paging::interrupts_disabled();
    slot.status
        .store(if completed { COMPLETE } else { FAILED }, Ordering::Release);
}

unsafe fn wrmsr(register: u32, value: u64) {
    // SAFETY: The calling AP owns the supported MSR and executes at CPL0.
    unsafe {
        asm!("wrmsr", in("ecx") register, in("eax") value as u32, in("edx") (value >> 32) as u32, options(nostack, preserves_flags))
    };
}

unsafe fn rdmsr(register: u32) -> u64 {
    let low: u32;
    let high: u32;
    // SAFETY: The calling AP owns the supported MSR and executes at CPL0.
    unsafe {
        asm!("rdmsr", in("ecx") register, out("eax") low, out("edx") high, options(nomem, nostack, preserves_flags))
    };
    u64::from(high) << 32 | u64::from(low)
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Frame {
    registers: [u64; 15],
    ip: u64,
    cs: u64,
    flags: u64,
    sp: u64,
    ss: u64,
}

const _: () = assert!(size_of::<Frame>() == 20 * size_of::<u64>());

#[unsafe(no_mangle)]
extern "C" fn bnix_ap_sys_check(
    frame: *mut Frame,
    scratch: *const EntryScratch,
    saved_fs: u64,
    saved_gs: u64,
    xmm: u32,
) -> u32 {
    let live_flags: u64;
    // SAFETY: PUSHFQ/POP reads the current AP flags on its guarded RSP0.
    unsafe { asm!("pushfq", "pop {}", out(reg) live_flags, options(preserves_flags)) };
    if live_flags & (USER_DF_AC | (1 << 9)) != 0 {
        return 2;
    }
    if ipc::ENABLED {
        return ipc::dispatch(frame, scratch, saved_fs, saved_gs);
    }
    if elf::ENABLED || elf::WAKE_ENABLED {
        return elf::check_exit(frame, scratch, saved_fs, saved_gs, xmm);
    }
    let Some((index, slot)) = SLOTS
        .iter()
        .enumerate()
        .find(|(_, slot)| core::ptr::eq(slot.scratch.get(), scratch))
    else {
        return 2;
    };
    if slot
        .top
        .load(Ordering::Relaxed)
        .checked_sub(size_of::<Frame>() as u64)
        != Some(frame.addr() as u64)
        || paging::root() != slot.root.load(Ordering::Relaxed)
        || !paging::interrupts_disabled()
        || saved_fs != fs(index)
        || saved_gs != gs(index)
        || xmm != token(index)
    {
        return 2;
    }
    // SAFETY: The exact frame is on this CPU's owned guarded RSP0.
    let frame = unsafe { &mut *frame };
    if frame.cs != 0x23 || frame.ss != 0x1b || frame.sp != SP {
        return 2;
    }
    let entry = core::ptr::addr_of!(bnix_ap_sys_code).addr();
    match (slot.calls.load(Ordering::Relaxed), frame.registers[14]) {
        (0, value)
            if value == u64::from(FIRST)
                && frame.flags & USER_DF_AC == USER_DF_AC
                && frame.ip
                    == ENTRY + (core::ptr::addr_of!(bnix_ap_sys_return).addr() - entry) as u64 =>
        {
            slot.calls.store(1, Ordering::Relaxed);
            let expected = PARTICIPANTS.load(Ordering::Acquire);
            FIRST_ARRIVED.fetch_add(1, Ordering::AcqRel);
            if !wait(WAIT, || FIRST_ARRIVED.load(Ordering::Acquire) == expected) {
                return 2;
            }
            frame.registers[14] = u64::from(REPLY);
            frame.flags = 2;
            0
        }
        (1, value)
            if value == u64::from(LAST)
                && frame.ip
                    == ENTRY
                        + (core::ptr::addr_of!(bnix_ap_sys_end_call).addr() - entry) as u64 =>
        {
            slot.calls.store(2, Ordering::Relaxed);
            1
        }
        _ => 2,
    }
}
