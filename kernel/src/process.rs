//! Native process activation on the single bootstrap processor.

#[cfg(feature = "vm-test")]
use core::arch::global_asm;
use core::cell::Cell;
use core::ptr::NonNull;
#[cfg(feature = "vm-test")]
use core::ptr::{addr_of, with_exposed_provenance};
#[cfg(feature = "vm-test")]
use core::slice;

use crate::memory::frame_access::FrameAccess;
#[cfg(feature = "vm-test")]
use bnix_memory::FRAME_BYTES;
#[cfg(any(feature = "vm-test", feature = "storage-service"))]
use bnix_memory::FrameAllocator;

use crate::arch::{self, paging, syscall::Frame, user};
#[cfg(feature = "vm-test")]
use crate::memory::paging::Permissions;
#[cfg(not(feature = "vm-test"))]
use crate::memory::paging::space::{ActiveRoot, RootIdentity};
use crate::memory::paging::{Error, Tables, space::AddressSpace};
use active_slots::{ActiveSlots, Published};
use ipc_slot::{IPC_LIMIT, IpcMessage};

mod active_slots;

#[cfg(feature = "vm-test")]
pub(crate) mod console_read_test;
pub(crate) mod elf;
#[cfg(feature = "vm-test")]
pub(crate) mod extended_test;
pub(crate) mod ipc_slot;
#[cfg(feature = "vm-test")]
pub(crate) mod ipc_test;
#[cfg(feature = "vm-test")]
pub(crate) mod lifecycle_test;
mod native_files;
#[cfg(all(feature = "storage-service", not(feature = "vm-test")))]
pub(crate) mod native_mount;
mod native_scheduler;
#[cfg(feature = "vm-test")]
pub(crate) mod nested_test;
#[cfg(feature = "vm-test")]
pub(crate) mod persistent_vfs_test;
#[cfg(feature = "vm-test")]
pub(crate) mod scheduled_test;
pub(crate) mod scheduler;
#[cfg(feature = "vm-test")]
pub(crate) mod shell_test;
#[cfg(feature = "vm-test")]
pub(crate) mod sleep_test;
#[cfg(feature = "vm-test")]
pub(crate) mod spawn_args_test;
mod spawn_input;
#[cfg(feature = "vm-test")]
pub(crate) mod spawn_test;
#[cfg(feature = "vm-test")]
pub(crate) mod test;
#[cfg(feature = "vm-test")]
pub(crate) mod vfs_test;
mod wait_queue;
#[cfg(feature = "vm-test")]
pub(crate) mod wait_test;

#[cfg(feature = "vm-test")]
const CODE: u64 = 0x0040_0000;
#[cfg(feature = "vm-test")]
const STACK: u64 = CODE + 2 * FRAME_BYTES;
#[cfg(feature = "vm-test")]
const STACK_TOP: u64 = STACK + FRAME_BYTES;
#[cfg(feature = "vm-test")]
const RW: Permissions = Permissions {
    writable: true,
    executable: false,
};
#[cfg(feature = "vm-test")]
const RX: Permissions = Permissions {
    writable: false,
    executable: true,
};

const EXIT: u64 = 0;
const WRITE: u64 = 1;
const CONSOLE: u64 = 1;
const WRITE_LIMIT: usize = 256;
const BAD_HANDLE: i64 = -9;
const BAD_ADDRESS: i64 = -14;
const BAD_ARGUMENT: i64 = -22;
const NOT_IMPLEMENTED: i64 = -38;
const IO_ERROR: i64 = -5;

#[cfg(feature = "vm-test")]
global_asm!(include_str!("process/boot.S"), exit = const EXIT);

#[cfg(feature = "vm-test")]
unsafe extern "C" {
    static bnix_native_boot_start: u8;
    static bnix_native_boot_end: u8;
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Exited(u32),
    Fault {
        vector: usize,
        code: u64,
        address: u64,
    },
    InvalidReturn,
}

struct Context<'space, 'kernel> {
    space: &'space AddressSpace<'kernel>,
    #[cfg(not(feature = "vm-test"))]
    activation: ActiveRoot,
    outcome: Cell<Option<Outcome>>,
    preemptible: bool,
    console_read: bool,
    external_files: bool,
    blocking: Cell<Option<Blocking>>,
}

type ErasedContext = Context<'static, 'static>;

static NATIVE_ACTIVE: ActiveSlots<ErasedContext, { crate::boot::mp::MAX_CPUS }> =
    ActiveSlots::new();

fn current_native_slot(phase: arch::syscall::EntryPhase) -> Option<arch::mp::NativeCpuSlot> {
    if !paging::interrupts_disabled() {
        return None;
    }
    let bsp = arch::syscall::bsp_entry(phase).map(|(slot, _)| slot);
    #[cfg(feature = "vm-test")]
    let bsp = bsp.or_else(|| arch::syscall::ap_entry(phase));
    bsp
}

/// A parked AP has no native publication, independently of its dormant
/// syscall scratch. Hardware attestation and queue readiness stay with arch.
/// Only observe the row; the context is never borrowed on this path.
pub(crate) fn secondary_context_vacant(slot: usize, bsp: usize) -> bool {
    NATIVE_ACTIVE.secondary_vacant(slot, bsp)
}

/// Fresh physical owner observation at ordinary scheduler boundaries.
/// This grants neither a queue nor a mapping. The only production hardware
/// resolver above still admits the BSP exclusively. Recheck after every run.
#[cfg(not(feature = "vm-test"))]
pub(crate) fn idle_native_owner() -> Option<arch::mp::NativeCpuSlot> {
    let slot = current_native_slot(arch::syscall::EntryPhase::Idle)?;
    // Reject before map admission or dequeue. Return and shutdown also
    // resample this owner before they can discharge local resources.
    (paging::local_root_flush_enabled() && NATIVE_ACTIVE.vacant(slot.index())).then_some(slot)
}

struct ContextPublication<'context> {
    claim: Option<Published<'context, ErasedContext>>,
    borrow: core::marker::PhantomData<&'context ()>,
}

impl<'context> ContextPublication<'context> {
    fn new(context: &'context Context<'_, '_>) -> Result<Self, Error> {
        let slot = current_native_slot(arch::syscall::EntryPhase::Idle).ok_or(Error::Control(
            "native process publication requires its authorized CPU with IRQs masked",
        ))?;
        #[cfg(not(feature = "vm-test"))]
        if context.space.active_on(slot) != Some(context.activation) {
            return Err(Error::Control(
                "native context publication requires its active root lifetime",
            ));
        }
        let pointer = NonNull::from(context).cast::<ErasedContext>();
        let claim = NATIVE_ACTIVE
            .publish(slot.index(), pointer)
            .ok_or(Error::Control(
                "a native process already owns this CPU slot",
            ))?;
        Ok(Self {
            claim: Some(claim),
            borrow: core::marker::PhantomData,
        })
    }
}

impl Drop for ContextPublication<'_> {
    fn drop(&mut self) {
        let observed = current_native_slot(arch::syscall::EntryPhase::Idle)
            .map(arch::mp::NativeCpuSlot::index);
        let claim = self
            .claim
            .take()
            .expect("published context requires one withdrawal");
        assert!(
            NATIVE_ACTIVE.withdraw(observed, claim),
            "native CPU owner or published context changed during the active borrow"
        );
    }
}

fn with_context<T>(operation: impl FnOnce(&Context<'_, '_>) -> T) -> Option<T> {
    let slot = current_native_slot(arch::syscall::EntryPhase::Running)?;
    let pointer = NATIVE_ACTIVE.current(slot.index())?;
    // SAFETY: The hardware-authorized CPU published this pointer while
    // holding a live, non-Send borrow. Lookups occur only on that CPU with
    // IF clear and never return the pointer or an erased reference.
    let context = unsafe { pointer.as_ref() };
    assert_eq!(paging::root(), context.space.root());
    #[cfg(not(feature = "vm-test"))]
    assert_eq!(context.space.active_on(slot), Some(context.activation));
    Some(operation(context))
}

#[cfg(feature = "vm-test")]
fn run(space: &AddressSpace<'_>, entry: u64, stack: u64) -> Result<Outcome, Error> {
    if !paging::interrupts_disabled() || !space.valid_return(entry, stack) {
        return Err(Error::InvalidAddress);
    }
    let context = Context {
        space,
        outcome: Cell::new(None),
        preemptible: false,
        external_files: false,
        console_read: false,
        blocking: Cell::new(None),
    };
    let active = ContextPublication::new(&context)?;
    // SAFETY: The loader initialized the RX entry and guarded RW/NX
    // stack. The syscall MSRs and local exception handlers are active. The
    // authorized CPU runs one process with IRQs masked. Its terminal return
    // resumes this call before the process root and context can be released.
    let execution = unsafe { space.with_active(|| user::bnix_enter_user(entry, stack, 0)) };
    drop(active);
    execution?;
    context
        .outcome
        .take()
        .ok_or(Error::Control("process returned without an outcome"))
}

/// Ordinary native, nonpreemptible context activation on a scoped VM-only AP.
#[cfg(feature = "vm-test")]
pub(crate) fn run_ap_terminal(
    space: &AddressSpace<'_>,
    entry: u64,
    stack: u64,
) -> Result<Outcome, Error> {
    let slot = arch::syscall::ap_entry(arch::syscall::EntryPhase::Idle)
        .ok_or(Error::Control("missing scoped ordinary AP entry"))?;
    assert!(NATIVE_ACTIVE.vacant(slot.index()));
    let result = run(space, entry, stack);
    assert!(NATIVE_ACTIVE.vacant(slot.index()));
    result
}

#[cfg(feature = "vm-test")]
fn load<'kernel>(
    kernel: &'kernel Tables,
    frames: &mut FrameAllocator<'_>,
    code: &[u8],
    prepare: impl FnOnce(&mut AddressSpace<'_>, &mut FrameAllocator<'_>) -> Result<(), Error>,
) -> Result<AddressSpace<'kernel>, Error> {
    if code.is_empty() || code.len() > FRAME_BYTES as usize {
        return Err(Error::InvalidAddress);
    }
    let mut space = AddressSpace::new(kernel, frames)?;
    let mapped = (|| {
        space.map(CODE, RW, frames)?;
        space.copy_to_user(CODE, code)?;
        space.protect(CODE, RX)?;
        space.map(STACK, RW, frames)?;
        prepare(&mut space, frames)
    })();
    if let Err(error) = mapped {
        space.destroy(frames);
        return Err(error);
    }
    Ok(space)
}

#[cfg(feature = "vm-test")]
fn run_address_space(
    space: AddressSpace<'_>,
    entry: u64,
    stack: u64,
    frames: &mut FrameAllocator<'_>,
) -> Result<Outcome, Error> {
    let outcome = run(&space, entry, stack);
    // with_active restored the kernel root. Cleanup also covers partial maps.
    space.destroy(frames);
    outcome
}

#[cfg(feature = "vm-test")]
fn run_owned(space: AddressSpace<'_>, frames: &mut FrameAllocator<'_>) -> Result<Outcome, Error> {
    run_address_space(space, CODE, STACK_TOP, frames)
}

#[cfg(feature = "vm-test")]
fn run_program(
    kernel: &Tables,
    frames: &mut FrameAllocator<'_>,
    code: &[u8],
    prepare: impl FnOnce(&mut AddressSpace<'_>, &mut FrameAllocator<'_>) -> Result<(), Error>,
) -> Result<Outcome, Error> {
    let space = load(kernel, frames, code, prepare)?;
    run_owned(space, frames)
}

fn write(space: &AddressSpace<'_>, handle: u64, address: u64, count: u64) -> i64 {
    if handle != CONSOLE {
        return BAD_HANDLE;
    }
    if count > WRITE_LIMIT as u64 {
        return BAD_ARGUMENT;
    }
    let mut buffer = [0_u8; WRITE_LIMIT];
    let bytes = &mut buffer[..count as usize];
    match space.copy_from_user(address, bytes) {
        Ok(()) => {}
        Err(Error::InvalidAddress | Error::NotMapped | Error::AccessDenied) => return BAD_ADDRESS,
        Err(error) => panic!("native user copy: {error:?}"),
    }
    let sent = arch::serial::write_bytes(bytes);
    if sent == 0 && count != 0 {
        IO_ERROR
    } else {
        sent as i64
    }
}

pub(crate) enum Disposition {
    Resume = 0,
    Terminate = 1,
    Park = 2,
}

#[cfg(feature = "vm-test")]
const SLEEP: u64 = 2;
const WAIT: u64 = 3;
const READ: u64 = 4;
const READ_LIMIT: usize = 64;
const IPC_SEND: u64 = 5;
const IPC_RECEIVE: u64 = 6;
const SPAWN: u64 = 7;
struct IpcReceive {
    address: u64,
    len: usize,
    #[cfg(not(feature = "vm-test"))]
    root: RootIdentity,
}

struct ConsoleRead {
    address: u64,
    len: usize,
    #[cfg(not(feature = "vm-test"))]
    root: RootIdentity,
}

pub(crate) fn dispatch(frame: &mut Frame) -> Disposition {
    with_context(|context| {
        if !context.space.valid_return(frame.ip, frame.sp) {
            context.outcome.set(Some(Outcome::InvalidReturn));
            return Disposition::Terminate;
        }
        #[cfg(feature = "vm-test")]
        if arch::mp::native_bsp_slot().is_none() && frame.rax != EXIT {
            assert!(!context.preemptible);
            arch::ap_native_test::record_denial(frame.rax);
            frame.rax = NOT_IMPLEMENTED as u64;
            return Disposition::Resume;
        }
        frame.rax = match frame.rax {
            EXIT => {
                context.outcome.set(Some(Outcome::Exited(frame.rdi as u32)));
                return Disposition::Terminate;
            }
            #[cfg(feature = "vm-test")]
            SLEEP if context.preemptible && option_env!("BNIX_SLEEP_TEST") == Some("1") => {
                const MAX_TICKS: u64 = 32;
                match (1..=MAX_TICKS)
                    .contains(&frame.rdi)
                    .then(|| arch::timer::scheduled_ticks().checked_add(frame.rdi))
                    .flatten()
                {
                    Some(deadline) => {
                        context.blocking.set(Some(Blocking::Sleep(deadline)));
                        frame.rax = 0;
                        frame.enable_preemptible_return();
                        return Disposition::Park;
                    }
                    None => BAD_ARGUMENT,
                }
            }
            #[cfg(not(feature = "vm-test"))]
            bnix_abi::syscall::YIELD if context.preemptible => {
                context.blocking.set(Some(Blocking::Yield));
                frame.rax = 0;
                frame.enable_preemptible_return();
                return Disposition::Park;
            }
            #[cfg(not(feature = "vm-test"))]
            bnix_abi::syscall::SLEEP_TICKS if context.preemptible => {
                let at = arch::timer::scheduled_ticks();
                match (1..=bnix_abi::MAX_SLEEP_TICKS)
                    .contains(&frame.rdi)
                    .then(|| at.checked_add(frame.rdi))
                    .flatten()
                {
                    Some(deadline) => {
                        context
                            .blocking
                            .set(Some(Blocking::NativeSleep { at, deadline }));
                        frame.rax = 0;
                        frame.enable_preemptible_return();
                        return Disposition::Park;
                    }
                    None => BAD_ARGUMENT,
                }
            }
            WAIT if context.preemptible
                && (cfg!(not(feature = "vm-test"))
                    || option_env!("BNIX_WAIT_TEST") == Some("1")
                    || option_env!("BNIX_SPAWN_TEST") == Some("1")
                    || option_env!("BNIX_SPAWN_ARGS_TEST") == Some("1")) =>
            {
                if frame.rdi == 0 {
                    BAD_ARGUMENT
                } else {
                    context
                        .blocking
                        .set(Some(Blocking::Wait { child: frame.rdi }));
                    frame.rax = 0;
                    frame.enable_preemptible_return();
                    return Disposition::Park;
                }
            }
            READ if context.preemptible
                && (cfg!(not(feature = "vm-test"))
                    || option_env!("BNIX_CONSOLE_READ_TEST") == Some("1")) =>
            {
                let permitted = context.console_read
                    || (cfg!(feature = "vm-test")
                        && option_env!("BNIX_CONSOLE_READ_TEST") == Some("1"));
                if !permitted {
                    -13 // EACCES
                } else if frame.rdi != CONSOLE {
                    BAD_HANDLE
                } else if frame.rdx > READ_LIMIT as u64 {
                    BAD_ARGUMENT
                } else {
                    let len = frame.rdx as usize;
                    match context.space.validate_user_write(frame.rsi, len) {
                        Ok(()) if len == 0 => 0,
                        Ok(()) => {
                            context.blocking.set(Some(Blocking::Read(ConsoleRead {
                                address: frame.rsi,
                                len,
                                #[cfg(not(feature = "vm-test"))]
                                root: context.activation.identity(),
                            })));
                            frame.rax = 0;
                            frame.enable_preemptible_return();
                            return Disposition::Park;
                        }
                        Err(Error::InvalidAddress | Error::NotMapped | Error::AccessDenied) => {
                            BAD_ADDRESS
                        }
                        Err(error) => panic!("native console read destination: {error:?}"),
                    }
                }
            }
            IPC_SEND | IPC_RECEIVE
                if context.preemptible
                    && (cfg!(not(feature = "vm-test"))
                        || option_env!("BNIX_IPC_TEST") == Some("1")) =>
            {
                match prepare_ipc(context.space, frame) {
                    Ok(request) => {
                        context.blocking.set(Some(request));
                        frame.rax = 0;
                        frame.enable_preemptible_return();
                        return Disposition::Park;
                    }
                    Err(error) => error,
                }
            }
            bnix_abi::syscall::FILE_OPEN
            | bnix_abi::syscall::FILE_READ
            | bnix_abi::syscall::FILE_SEEK
            | bnix_abi::syscall::FILE_CLOSE
            | bnix_abi::syscall::FILE_WRITE
            | bnix_abi::syscall::FILE_RENAME
            | bnix_abi::syscall::FILE_REMOVE
            | bnix_abi::syscall::FILE_CREATE
                if context.preemptible
                    && (cfg!(not(feature = "vm-test"))
                        || option_env!("BNIX_VFS_TEST") == Some("1")
                        || context.external_files) =>
            {
                match native_files::capture(context.space, frame) {
                    Ok(request) => {
                        context.blocking.set(Some(Blocking::File(request)));
                        frame.rax = 0;
                        frame.enable_preemptible_return();
                        return Disposition::Park;
                    }
                    Err(error) => error,
                }
            }
            SPAWN
                if context.preemptible
                    && (cfg!(not(feature = "vm-test"))
                        || option_env!("BNIX_SPAWN_TEST") == Some("1")
                        || option_env!("BNIX_SPAWN_ARGS_TEST") == Some("1")) =>
            {
                let count = if cfg!(not(feature = "vm-test"))
                    || option_env!("BNIX_SPAWN_ARGS_TEST") == Some("1")
                {
                    frame.r10
                } else {
                    0
                };
                match spawn_input::capture(context.space, frame.rdi, frame.rsi, frame.rdx, count) {
                    Ok(path) => {
                        context.blocking.set(Some(Blocking::Spawn(path)));
                        frame.rax = 0;
                        frame.enable_preemptible_return();
                        return Disposition::Park;
                    }
                    Err(error) => error,
                }
            }
            #[cfg(feature = "vm-test")]
            nested_test::PROBE_CALL
                if option_env!("BNIX_NESTED_SYSCALL_TEST") == Some("1") && !context.preemptible =>
            {
                arch::timer::test_nested_syscall_tick((frame as *const Frame).addr());
                arch::timer::test_nested_syscall_tick((frame as *const Frame).addr());
                nested_test::REPLY
            }
            WRITE => write(context.space, frame.rdi, frame.rsi, frame.rdx),
            _ => NOT_IMPLEMENTED,
        } as u64;
        if context.preemptible {
            frame.enable_preemptible_return();
        }
        Disposition::Resume
    })
    .expect("native syscall without a process")
}

fn prepare_ipc(space: &AddressSpace<'_>, frame: &Frame) -> Result<Blocking, i64> {
    if frame.rdi == 0 || !(1..=IPC_LIMIT as u64).contains(&frame.rdx) {
        return Err(BAD_ARGUMENT);
    }
    let peer = frame.rdi;
    let len = frame.rdx as usize;
    let request = match frame.rax {
        IPC_SEND => {
            let mut bytes = [0; IPC_LIMIT];
            space
                .copy_from_user(frame.rsi, &mut bytes[..len])
                .map(|()| Blocking::Send {
                    peer,
                    message: IpcMessage { bytes, len },
                })
        }
        IPC_RECEIVE => space
            .validate_user_write(frame.rsi, len)
            .map(|()| Blocking::Receive {
                peer,
                target: IpcReceive {
                    address: frame.rsi,
                    len,
                    #[cfg(not(feature = "vm-test"))]
                    root: space.identity(),
                },
            }),
        _ => unreachable!(),
    };
    request.map_err(|error| match error {
        Error::InvalidAddress | Error::NotMapped | Error::AccessDenied => BAD_ADDRESS,
        other => panic!("native IPC buffer: {other:?}"),
    })
}

pub(crate) fn record_fault(vector: usize, code: u64, cr2: u64) -> bool {
    // Only synchronous faults attributable to the current user instruction
    // are recoverable here. Critical faults retain the kernel fatal path.
    if !matches!(vector, 0 | 1 | 3..=7 | 10..=14 | 16 | 17 | 19 | 21) {
        return false;
    }
    with_context(|context| {
        context.outcome.set(Some(Outcome::Fault {
            vector,
            code,
            address: if vector == 14 { cr2 } else { 0 },
        }));
    })
    .is_some()
}

/// # Safety
/// The labels must bound a live immutable assembly blob in kernel .rodata.
#[cfg(feature = "vm-test")]
unsafe fn payload(start: *const u8, end: *const u8) -> &'static [u8] {
    let length = end
        .addr()
        .checked_sub(start.addr())
        .expect("ordered assembly labels");
    // SAFETY: The caller guarantees the linker range and static lifetime.
    unsafe { slice::from_raw_parts(with_exposed_provenance(start.addr()), length) }
}

pub(crate) fn boot_init<'kernel>(
    kernel: &'kernel Tables,
    frames: &mut impl FrameAccess,
    executable: &[u8],
    archive: &bnix_initramfs::Archive<'kernel>,
) -> Result<(), elf::LoadError> {
    boot_init_inner(kernel, frames, executable, archive, None)
}

fn boot_init_inner<'kernel>(
    kernel: &'kernel Tables,
    frames: &mut impl FrameAccess,
    executable: &[u8],
    archive: &bnix_initramfs::Archive<'kernel>,
    external: Option<&mut dyn native_files::ExternalService>,
) -> Result<(), elf::LoadError> {
    let before = frames.available();
    let task = elf::load(kernel, frames, executable, &[b"/sbin/init"], &[])?.into_native_task();
    #[cfg(feature = "vm-test")]
    let (outcome, preemptions, tasks) = {
        let _ = (archive, external);
        let (outcome, preemptions) = task.run_boot(frames)?;
        (outcome, preemptions, 1)
    };
    #[cfg(not(feature = "vm-test"))]
    let (outcome, preemptions, tasks, spawned, reaped, parked_waits, reads, bytes, idle_ticks) = {
        use crate::memory::heap;
        use native_scheduler::processes::Processes;

        let heap_before = heap::usage();
        let requested = core::mem::size_of::<Processes<'_, 8>>();
        let result = match Processes::<8>::try_heap(task, frames) {
            Ok(owner) => {
                let held = heap::usage();
                let address = owner.as_ptr().addr();
                // Move only the vector handle. Dispatch borrows one selected
                // record, and both scheduler outcomes return the allocation.
                let (owner, result) = Processes::run_boot(owner, kernel, frames, archive, external);
                let stable = owner.as_ptr().addr() == address && owner.len() == 1;
                // Even an error drains the task roots inside run_boot. Drop
                // the scheduler allocation before measuring conservation.
                drop(owner);
                if stable {
                    result.map(|report| (report, held))
                } else {
                    Err(Error::Control("native scheduler owner moved"))
                }
            }
            Err(error) => Err(error),
        };
        let heap_after = heap::usage();
        if heap_after.live_bytes != heap_before.live_bytes
            || heap_after.allocations != heap_before.allocations
            || frames.available() != before
        {
            return Err(Error::Control("native scheduler owner cleanup failed").into());
        }
        if option_env!("BNIX_NATIVE_SLEEP_CANCEL_TRACE") == Some("1") && result.is_err() {
            arch::serial::line(format_args!(
                "BNIX_BOOT_SLEEP_CANCEL_RESOURCES frames_before={before} frames_after={} live_before={} live_after={} allocations_before={} allocations_after={}",
                frames.available(),
                heap_before.live_bytes,
                heap_after.live_bytes,
                heap_before.allocations,
                heap_after.allocations
            ));
        }
        let (report, held) = result?;
        let reserved = held
            .live_bytes
            .checked_sub(heap_before.live_bytes)
            .filter(|bytes| *bytes >= requested)
            .ok_or(Error::Control(
                "native scheduler heap reservation accounting failed",
            ))?;
        if held.allocations != heap_before.allocations + 1 {
            return Err(
                Error::Control("native scheduler heap owner allocation count failed").into(),
            );
        }
        arch::serial::line(format_args!(
            "BNIX_BOOT_HEAP_OWNER requested={requested} reserved={reserved} live_before={} live_held={} live_after={} free_before={} free_after={} allocations_before={} allocations_after={} stable=1",
            heap_before.live_bytes,
            held.live_bytes,
            heap_after.live_bytes,
            heap::CAPACITY - heap_before.live_bytes,
            heap::CAPACITY - heap_after.live_bytes,
            heap_before.allocations,
            heap_after.allocations,
        ));
        (
            report.outcome,
            report.preemptions,
            report.spawned + 1,
            report.spawned,
            report.reaped,
            report.parked_waits,
            report.console_reads,
            report.console_bytes,
            report.console_idle_ticks,
        )
    };
    if outcome != Outcome::Exited(0) || frames.available() != before {
        return Err(Error::Control("native exit or process frame recovery failed").into());
    }
    #[cfg(not(feature = "vm-test"))]
    arch::serial::line(format_args!(
        "BNIX_BOOT_LIFECYCLE spawned={spawned} reaped={reaped}"
    ));
    #[cfg(not(feature = "vm-test"))]
    arch::serial::line(format_args!("BNIX_BOOT_WAIT parked={parked_waits}"));
    #[cfg(not(feature = "vm-test"))]
    if reads != 0 {
        arch::serial::line(format_args!(
            "BNIX_BOOT_CONSOLE reads={reads} bytes={bytes} idle_ticks={idle_ticks}"
        ));
    }
    arch::serial::line(format_args!(
        "BNIX_BOOT_SCHEDULER tasks={tasks} preemptions={preemptions} frames=restored"
    ));
    arch::serial::line(format_args!("BNIX_INIT_READY abi=1 exit=0 frames=restored"));
    Ok(())
}

enum Blocking {
    #[cfg(not(feature = "vm-test"))]
    Yield,
    #[cfg(feature = "vm-test")]
    Sleep(u64),
    #[cfg(not(feature = "vm-test"))]
    NativeSleep {
        at: u64,
        deadline: u64,
    },
    Wait {
        child: u64,
    },
    Read(ConsoleRead),
    File(native_files::Request),
    Spawn(spawn_input::SpawnInput),
    Send {
        peer: u64,
        message: IpcMessage,
    },
    Receive {
        peer: u64,
        target: IpcReceive,
    },
}

enum Slice {
    Preempted,
    Terminated(Outcome),
    Blocked(Blocking),
}

#[cfg(feature = "vm-test")]
fn run_scheduled(
    space: &AddressSpace<'_>,
    continuation: &mut user::UserContinuation,
) -> Result<Slice, Error> {
    run_scheduled_with_console(space, continuation, false, false)
}

fn run_scheduled_with_console(
    space: &AddressSpace<'_>,
    continuation: &mut user::UserContinuation,
    #[cfg(not(feature = "vm-test"))] cpu: arch::mp::NativeCpuSlot,
    console_read: bool,
    external_files: bool,
) -> Result<Slice, Error> {
    let (ip, sp) = continuation.ip_sp();
    if !paging::interrupts_disabled() || !space.valid_return(ip, sp) {
        return Err(Error::InvalidAddress);
    }
    let make_context = |#[cfg(not(feature = "vm-test"))] activation: ActiveRoot| Context {
        space,
        #[cfg(not(feature = "vm-test"))]
        activation,
        outcome: Cell::new(None),
        preemptible: true,
        console_read,
        external_files,
        blocking: Cell::new(None),
    };
    // SAFETY: The continuation belongs exclusively to the validated space.
    // The BSP and SYSCALL handlers keep interrupts disabled. CPL3 IRQ0 and
    // reviewed blocking syscalls may suspend a slice. Faults and exits
    // resume this same owner without retaining its published context.
    #[cfg(not(feature = "vm-test"))]
    let context = unsafe {
        space.dispatch_on(cpu, |activation| {
            let context = make_context(activation);
            let active = ContextPublication::new(&context)?;
            continuation.run();
            // Withdraw the native context while its exact root is still
            // active. Only then may dispatch_on restore the kernel root.
            assert_eq!(space.active_on(cpu), Some(context.activation));
            drop(active);
            Ok::<_, Error>(context)
        })??
    };
    #[cfg(feature = "vm-test")]
    let context = {
        let context = make_context();
        let active = ContextPublication::new(&context)?;
        let result = unsafe { space.with_active(|| continuation.run()) };
        drop(active);
        result?;
        context
    };
    Ok(match (context.outcome.take(), context.blocking.take()) {
        (Some(outcome), None) => Slice::Terminated(outcome),
        (None, Some(request)) => Slice::Blocked(request),
        (None, None) => Slice::Preempted,
        (Some(_), Some(_)) => return Err(Error::Control("ambiguous scheduled outcome")),
    })
}

#[cfg(feature = "vm-test")]
fn run_slice(
    space: &AddressSpace<'_>,
    continuation: &mut user::UserContinuation,
) -> Result<Option<Outcome>, Error> {
    match run_scheduled(space, continuation)? {
        Slice::Preempted => Ok(None),
        Slice::Terminated(outcome) => Ok(Some(outcome)),
        Slice::Blocked(_) => Err(Error::Control(
            "unexpected blocking request in synchronous fixture",
        )),
    }
}
