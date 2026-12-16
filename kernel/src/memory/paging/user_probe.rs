//! Private VM test of the CPU privilege boundary and paging permissions.

use core::arch::global_asm;
use core::ptr::{addr_of, read_volatile, with_exposed_provenance, write_volatile};
use core::slice;
use core::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use super::space::{AddressSpace, USER_END};
use super::{Error, FRAME_BYTES, FrameAllocator, RO, RW, RX, Tables};
use crate::arch::{self, user};

global_asm!(include_str!("user_probe.S"), data = const DATA);

const CODE: u64 = 0x0040_0000;
const STACK: u64 = CODE + 2 * FRAME_BYTES;
const STACK_TOP: u64 = STACK + FRAME_BYTES;
const GUARD: u64 = STACK - FRAME_BYTES;
const DATA: u64 = 0x0060_0000;
const PRIVATE: u64 = DATA + 2 * FRAME_BYTES;
const CYCLES: usize = 1_000;

const STARTED: u8 = 1;
const REPLIED: u8 = 2;
const EXITED: u8 = 3;
static PHASE: AtomicU8 = AtomicU8::new(0);
static ARGUMENT: AtomicU64 = AtomicU64::new(0);
static ACTIVE_ROOT: AtomicU64 = AtomicU64::new(0);

unsafe extern "C" {
    static bnix_user_blob_start: u8;
    static bnix_user_blob_end: u8;
    static bnix_user_roundtrip: u8;
    static bnix_user_read_address: u8;
    static bnix_user_write_kernel: u8;
    static bnix_user_execute_stack: u8;
    static bnix_user_cli: u8;
    static bnix_user_isolation: u8;
}

fn prepare(space: &mut AddressSpace<'_>, frames: &mut FrameAllocator<'_>) {
    space.map(CODE, RW, frames).unwrap();
    space.map(STACK, RW, frames).unwrap();
    assert_eq!(space.copy_to_user(GUARD, &[0]), Err(Error::NotMapped));
    let source = addr_of!(bnix_user_blob_start).addr();
    let len = addr_of!(bnix_user_blob_end).addr() - source;
    assert!((1..=FRAME_BYTES as usize).contains(&len));
    // SAFETY: The assembly labels bound immutable bytes in the live kernel
    // .rodata mapping. Exposed provenance is needed for the linker range.
    let bytes = unsafe { slice::from_raw_parts(with_exposed_provenance(source), len) };
    space.copy_to_user(CODE, bytes).unwrap();
    space.protect(CODE, RX).unwrap();
}

pub(crate) fn run(case: &str, tables: &Tables, frames: &mut FrameAllocator<'_>) {
    if case == "address-spaces" {
        isolate(tables, frames);
        return;
    }
    let available = frames.available();
    let mut space = AddressSpace::new(tables, frames).unwrap();
    prepare(&mut space, frames);
    let mut foreign = None;
    let (entry, argument) = match case {
        "ring3" => (addr_of!(bnix_user_roundtrip), 0),
        "ring3-supervisor" | "ring3-supervisor-write" => {
            let entry = if case == "ring3-supervisor" {
                addr_of!(bnix_user_read_address)
            } else {
                addr_of!(bnix_user_write_kernel)
            };
            (entry, arch::paging::stack_pointer() & !(FRAME_BYTES - 1))
        }
        "ring3-nx" => (addr_of!(bnix_user_execute_stack), STACK),
        "ring3-cli" => (addr_of!(bnix_user_cli), 0),
        "ring3-foreign" => {
            let mut owner = AddressSpace::new(tables, frames).unwrap();
            owner.map(PRIVATE, RW, frames).unwrap();
            owner.copy_to_user(PRIVATE, &[0x57]).unwrap();
            assert_eq!(space.copy_to_user(PRIVATE, &[0]), Err(Error::NotMapped));
            arch::serial::line(format_args!(
                "BNIX_SPACE_FOREIGN owner={:#x} reader={:#x}",
                owner.root(),
                space.root()
            ));
            foreign = Some(owner);
            (addr_of!(bnix_user_read_address), PRIVATE)
        }
        _ => panic!("unknown Ring 3 test profile {case}"),
    };
    arch::serial::line(format_args!(
        "BNIX_USER_ARMED case={case} target={argument:#x}"
    ));
    enter(&space, entry, argument);

    assert_eq!(case, "ring3");
    if let Some(owner) = foreign {
        owner.destroy(frames);
    }
    space.destroy(frames);
    assert_eq!(frames.available(), available);
    assert_eq!(tables.lookup(CODE), Err(Error::NotMapped));
    assert_eq!(tables.lookup(STACK), Err(Error::NotMapped));
    let (guard, top) = arch::exceptions::guarded_stacks()[0];
    assert!((guard + FRAME_BYTES..top).contains(&arch::paging::stack_pointer()));
    arch::serial::line(format_args!("BNIX_USER_OK return=bsp frames=restored"));
}

fn enter(space: &AddressSpace<'_>, entry: *const u8, argument: u64) {
    let offset = entry.addr() - addr_of!(bnix_user_blob_start).addr();
    assert!(entry.addr() < addr_of!(bnix_user_blob_end).addr());
    let before = arch::paging::root();
    assert_ne!(before, space.root());
    ACTIVE_ROOT.store(space.root(), Ordering::Relaxed);
    ARGUMENT.store(argument, Ordering::Relaxed);
    PHASE.store(STARTED, Ordering::Relaxed);
    // SAFETY: The VM profile installed the gate and TSS.RSP0. The only user
    // code is the fixed payload, which runs with IF clear and returns through
    // the test gate on this root or terminates the disposable VM on a fault.
    unsafe {
        space.with_active(|| user::bnix_enter_user(CODE + offset as u64, STACK_TOP, argument))
    }
    .unwrap();
    assert_eq!(arch::paging::root(), before);
    assert_eq!(PHASE.load(Ordering::Relaxed), EXITED);
}

fn isolate(tables: &Tables, frames: &mut FrameAllocator<'_>) {
    let baseline = frames.available();
    let kernel_root = arch::paging::root();
    let mut a = AddressSpace::new(tables, frames).unwrap();
    let mut b = AddressSpace::new(tables, frames).unwrap();
    arch::serial::line(format_args!(
        "BNIX_SPACE_ROOTS kernel={kernel_root:#x} a={:#x} b={:#x}",
        a.root(),
        b.root()
    ));
    for (space, value) in [(&mut a, 0x1734_u64), (&mut b, 0x9812)] {
        prepare(space, frames);
        space.map(DATA, RW, frames).unwrap();
        space.copy_to_user(DATA, &value.to_le_bytes()).unwrap();
    }
    assert_eq!(tables.lookup(DATA), Err(Error::NotMapped));
    let entry = addr_of!(bnix_user_isolation);
    enter(&a, entry, 0x1734);
    enter(&b, entry, 0x9812);
    enter(&a, entry, !0x1734);
    let mut actual = [0; 8];
    a.copy_from_user(DATA, &mut actual).unwrap();
    assert_eq!(u64::from_le_bytes(actual), 0x1734);
    b.copy_from_user(DATA, &mut actual).unwrap();
    assert_eq!(u64::from_le_bytes(actual), !0x9812);
    check_copies(&mut a, frames);
    a.destroy(frames);
    b.copy_from_user(DATA, &mut actual).unwrap();
    assert_eq!(u64::from_le_bytes(actual), !0x9812);
    b.destroy(frames);
    assert_eq!(frames.available(), baseline);

    for _ in 0..CYCLES {
        let mut space = AddressSpace::new(tables, frames).unwrap();
        for address in [DATA, USER_END - FRAME_BYTES] {
            space.map(address, RW, frames).unwrap();
            space.copy_from_user(address, &mut actual).unwrap();
            assert_eq!(actual, [0; 8]);
            space.copy_to_user(address, &[0xff; 8]).unwrap();
        }
        space.destroy(frames);
        assert_eq!(frames.available(), baseline);
    }
    check_exhaustion(tables, frames);
    assert_eq!(frames.available(), baseline);
    arch::serial::line(format_args!(
        "BNIX_SPACE_OK runs=3 copy=checked oom=rolled-back cycles={CYCLES} frames={baseline} restored={}",
        frames.available()
    ));
}

fn check_copies(space: &mut AddressSpace<'_>, frames: &mut FrameAllocator<'_>) {
    let start = DATA + FRAME_BYTES - 2;
    let second = DATA + FRAME_BYTES;
    let mut bytes = [0xee; 4];
    assert_eq!(
        space.copy_to_user(start, &[1, 2, 3, 4]),
        Err(Error::NotMapped)
    );
    assert_eq!(
        space.copy_from_user(start, &mut bytes),
        Err(Error::NotMapped)
    );
    assert_eq!(bytes, [0xee; 4]);
    space.copy_from_user(start, &mut bytes[..2]).unwrap();
    assert_eq!(bytes[..2], [0, 0]);
    space.map(second, RW, frames).unwrap();
    space.copy_to_user(start, &[1, 2, 3, 4]).unwrap();
    space.protect(second, RO).unwrap();
    assert_eq!(space.copy_to_user(start, &[5; 4]), Err(Error::AccessDenied));
    assert_eq!(space.copy_to_user(CODE, &[0]), Err(Error::AccessDenied));
    space.copy_from_user(start, &mut bytes).unwrap();
    assert_eq!(bytes, [1, 2, 3, 4]);
    for address in [0, u64::MAX, USER_END - 2, USER_END, 0xffff_ffff_8000_0000] {
        assert_eq!(
            space.copy_from_user(address, &mut bytes),
            Err(Error::InvalidAddress)
        );
        assert_eq!(
            space.copy_to_user(address, &bytes),
            Err(Error::InvalidAddress)
        );
    }
    space.copy_to_user(DATA, &[]).unwrap();
    space.copy_from_user(DATA, &mut []).unwrap();
    space.map(USER_END - FRAME_BYTES, RW, frames).unwrap();
    space.copy_to_user(USER_END - 1, &[0x33]).unwrap();
    space.copy_from_user(USER_END - 1, &mut bytes[..1]).unwrap();
    assert_eq!(bytes[0], 0x33);
    space.unmap(second, frames).unwrap();
    assert_eq!(
        space.copy_from_user(second, &mut bytes),
        Err(Error::NotMapped)
    );
}

fn check_exhaustion(tables: &Tables, frames: &mut FrameAllocator<'_>) {
    let mut space = AddressSpace::new(tables, frames).unwrap();
    let spare: [u64; 3] = core::array::from_fn(|_| frames.allocate().unwrap());
    let mut head = 0;
    while let Some(frame) = frames.allocate() {
        // SAFETY: Each frame in this test list is exclusively owned and its
        // writable supervisor direct mapping remains installed.
        unsafe { write_volatile(tables.entry(frame, 0), head) };
        head = frame;
    }
    assert!(matches!(
        AddressSpace::new(tables, frames),
        Err(Error::OutOfFrames)
    ));
    for frame in spare {
        frames.free(frame).unwrap();
    }
    // An empty lower branch needs a data frame plus three table frames.
    assert_eq!(space.map(DATA, RW, frames), Err(Error::OutOfFrames));
    assert_eq!(frames.available(), spare.len());
    assert_eq!(space.copy_to_user(DATA, &[0]), Err(Error::NotMapped));
    while head != 0 {
        // SAFETY: The list still owns this frame and initialized its next word.
        let next = unsafe { read_volatile(tables.entry(head, 0)) };
        frames.free(head).unwrap();
        head = next;
    }
    space.destroy(frames);
}

pub(crate) fn handle_gate(frame: &user::Frame, request: u64) -> u64 {
    assert!(matches!(
        option_env!("BNIX_USER_TEST"),
        Some("ring3" | "address-spaces")
    ));
    assert_eq!(arch::paging::root(), ACTIVE_ROOT.load(Ordering::Relaxed));
    assert!((CODE..CODE + FRAME_BYTES).contains(&frame.ip));
    match (PHASE.load(Ordering::Relaxed), request, frame.sp) {
        (STARTED, 0x61, sp) if sp == STACK_TOP - 8 => {
            PHASE.store(REPLIED, Ordering::Relaxed);
            arch::serial::line(format_args!(
                "BNIX_USER_GATE cs=0x23 stack=rsp0 phase=reply"
            ));
            0x5a
        }
        (REPLIED, 0x62, STACK_TOP) => {
            PHASE.store(EXITED, Ordering::Relaxed);
            arch::serial::line(format_args!("BNIX_USER_GATE cs=0x23 stack=rsp0 phase=exit"));
            0
        }
        _ => panic!("invalid Ring 3 probe gate sequence"),
    }
}

pub(crate) fn accept_fault(
    vector: usize,
    code: u64,
    ip: u64,
    frame: usize,
    cs: u64,
    cr2: u64,
) -> bool {
    if PHASE.load(Ordering::Relaxed) != STARTED
        || arch::paging::root() != ACTIVE_ROOT.load(Ordering::Relaxed)
        || cs != user::USER_CS
        || !user::on_rsp0(frame, 7 * size_of::<u64>())
    {
        return false;
    }
    let target = ARGUMENT.load(Ordering::Relaxed);
    let Some(case) = option_env!("BNIX_USER_TEST") else {
        return false;
    };
    let from_code = (CODE..CODE + FRAME_BYTES).contains(&ip);
    let matched = match case {
        "ring3-supervisor" => vector == 14 && code == 0x05 && from_code && cr2 == target,
        "ring3-supervisor-write" => vector == 14 && code == 0x07 && from_code && cr2 == target,
        "ring3-nx" => vector == 14 && code == 0x15 && ip == target && cr2 == target,
        "ring3-cli" => vector == 13 && code == 0 && from_code,
        "ring3-foreign" => vector == 14 && code == 0x04 && from_code && cr2 == target,
        _ => false,
    };
    if matched {
        arch::serial::line(format_args!(
            "BNIX_USER_FAULT_OK case={case} vector={vector} error={code:#x} stack=rsp0 target={target:#x}"
        ));
    }
    matched
}
