//! Private VM test of the CPU privilege boundary and paging permissions.

use core::arch::global_asm;
use core::ptr::{addr_of, copy_nonoverlapping, with_exposed_provenance_mut};
use core::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use super::{
    ADDRESS, Error, FRAME_BYTES, FrameAllocator, NX, PRESENT, RW, RX, Tables, USER, WRITABLE,
};
use crate::arch::{self, user};

global_asm!(include_str!("user_probe.S"));

const CODE: u64 = 0x0040_0000;
const STACK: u64 = CODE + 2 * FRAME_BYTES;
const STACK_TOP: u64 = STACK + FRAME_BYTES;
const GUARD: u64 = STACK - FRAME_BYTES;

const STARTED: u8 = 1;
const REPLIED: u8 = 2;
const EXITED: u8 = 3;
static PHASE: AtomicU8 = AtomicU8::new(0);
static ARGUMENT: AtomicU64 = AtomicU64::new(0);

unsafe extern "C" {
    static bnix_user_blob_start: u8;
    static bnix_user_blob_end: u8;
    static bnix_user_roundtrip: u8;
    static bnix_user_read_kernel: u8;
    static bnix_user_write_kernel: u8;
    static bnix_user_execute_stack: u8;
    static bnix_user_cli: u8;
}

pub(crate) fn run(case: &str, tables: &mut Tables, frames: &mut FrameAllocator<'_>) {
    let available = frames.available();
    let code_indices = Tables::indices(CODE).unwrap();
    let stack_indices = Tables::indices(STACK).unwrap();
    let code_frame = tables
        .map_owned(CODE, code_indices, RW, frames, true)
        .unwrap();
    let stack_frame = tables
        .map_owned(STACK, stack_indices, RW, frames, true)
        .unwrap();
    assert_eq!(tables.lookup(GUARD), Err(Error::NotMapped));

    let source = addr_of!(bnix_user_blob_start);
    let len = addr_of!(bnix_user_blob_end).addr() - source.addr();
    assert!((1..=FRAME_BYTES as usize).contains(&len));
    // SAFETY: The assembly labels enclose immutable bytes within .rodata.
    // CODE is an exclusively owned, writable NX page large enough for them.
    unsafe { copy_nonoverlapping(source, with_exposed_provenance_mut(CODE as usize), len) };
    let (code_table, code_leaf) = tables.lookup(CODE).unwrap();
    tables.write(
        code_table,
        code_indices[3],
        RX.leaf(code_leaf & ADDRESS).unwrap() | USER,
    );
    arch::paging::invalidate(CODE);

    for (page, frame, flags) in [
        (CODE, code_frame, PRESENT | USER),
        (STACK, stack_frame, PRESENT | USER | WRITABLE | NX),
    ] {
        let indices = Tables::indices(page).unwrap();
        let path = tables.path(indices).unwrap();
        for level in 0..3 {
            assert_eq!(
                tables.read(path[level], indices[level]) & (USER | PRESENT),
                USER | PRESENT
            );
        }
        assert_eq!(
            tables.lookup(page).unwrap().1 & (ADDRESS | PRESENT | USER | WRITABLE | NX),
            frame | flags
        );
        assert_eq!(
            tables.lookup(tables.direct(frame).unwrap()),
            Err(Error::NotMapped)
        );
    }

    let (entry, argument) = match case {
        "ring3" => (addr_of!(bnix_user_roundtrip), 0),
        "ring3-supervisor" | "ring3-supervisor-write" => {
            let entry = if case == "ring3-supervisor" {
                addr_of!(bnix_user_read_kernel)
            } else {
                addr_of!(bnix_user_write_kernel)
            };
            (entry, arch::paging::stack_pointer() & !(FRAME_BYTES - 1))
        }
        "ring3-nx" => (addr_of!(bnix_user_execute_stack), STACK),
        "ring3-cli" => (addr_of!(bnix_user_cli), 0),
        _ => panic!("unknown Ring 3 test profile {case}"),
    };
    let offset = entry.addr() - source.addr();
    assert!(offset < len);
    ARGUMENT.store(argument, Ordering::Relaxed);
    PHASE.store(STARTED, Ordering::Relaxed);
    arch::serial::line(format_args!(
        "BNIX_USER_ARMED case={case} target={argument:#x}"
    ));
    arch::disable_interrupts();
    // SAFETY: The single BSP is in the selected disposable VM profile. The
    // verified user RX code and RW/NX stack are live, RSP0 is owned by the
    // kernel, the DPL3 gate is installed, and no scheduler or IRQ can reenter.
    unsafe { user::bnix_enter_user(CODE + offset as u64, STACK_TOP, argument) };

    assert_eq!(case, "ring3");
    assert_eq!(PHASE.load(Ordering::Relaxed), EXITED);
    tables.unmap_owned(STACK, stack_indices, frames).unwrap();
    tables.unmap_owned(CODE, code_indices, frames).unwrap();
    assert_eq!(frames.available(), available);
    assert_eq!(tables.lookup(CODE), Err(Error::NotMapped));
    assert_eq!(tables.lookup(STACK), Err(Error::NotMapped));
    let (guard, top) = arch::exceptions::guarded_stacks()[0];
    assert!((guard + FRAME_BYTES..top).contains(&arch::paging::stack_pointer()));
    arch::serial::line(format_args!("BNIX_USER_OK return=bsp frames=restored"));
}

pub(crate) fn handle_gate(frame: &user::Frame, request: u64) -> u64 {
    assert_eq!(option_env!("BNIX_USER_TEST"), Some("ring3"));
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
        _ => false,
    };
    if matched {
        arch::serial::line(format_args!(
            "BNIX_USER_FAULT_OK case={case} vector={vector} error={code:#x} stack=rsp0 target={target:#x}"
        ));
    }
    matched
}
