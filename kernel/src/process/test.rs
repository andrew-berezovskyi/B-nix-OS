use super::*;

const DATA: u64 = 0x0060_0000;
const CROSS: u64 = DATA + FRAME_BYTES - 6;
const GAP: u64 = DATA + 2 * FRAME_BYTES;
const CYCLES: usize = 1_000;

global_asm!(
    include_str!("test.S"),
    exit = const EXIT, sleep = const SLEEP, write = const WRITE, console = const CONSOLE,
    bad_handle = const BAD_HANDLE, bad_address = const BAD_ADDRESS,
    bad_argument = const BAD_ARGUMENT, not_implemented = const NOT_IMPLEMENTED,
    data = const DATA, cross = const CROSS, gap = const GAP,
);

unsafe extern "C" {
    static bnix_native_calls_start: u8;
    static bnix_native_calls_end: u8;
    static bnix_native_fault_start: u8;
    static bnix_native_fault_end: u8;
    static bnix_native_ud_start: u8;
    static bnix_native_ud_end: u8;
    static bnix_native_bad_stack_start: u8;
    static bnix_native_bad_stack_end: u8;
    static bnix_native_sibling_start: u8;
    static bnix_native_sibling_end: u8;
}

pub(crate) fn run(tables: &Tables, frames: &mut FrameAllocator<'_>) {
    let baseline = frames.available();
    let kernel_root = paging::root();
    // SAFETY: Each named pair encloses an immutable fixture in assembly .rodata.
    let (calls, fault, illegal, bad_stack, sibling_code, exit) = unsafe {
        (
            payload(
                addr_of!(bnix_native_calls_start),
                addr_of!(bnix_native_calls_end),
            ),
            payload(
                addr_of!(bnix_native_fault_start),
                addr_of!(bnix_native_fault_end),
            ),
            payload(addr_of!(bnix_native_ud_start), addr_of!(bnix_native_ud_end)),
            payload(
                addr_of!(bnix_native_bad_stack_start),
                addr_of!(bnix_native_bad_stack_end),
            ),
            payload(
                addr_of!(bnix_native_sibling_start),
                addr_of!(bnix_native_sibling_end),
            ),
            payload(
                addr_of!(bnix_native_boot_start),
                addr_of!(bnix_native_boot_end),
            ),
        )
    };
    let sibling = load(tables, frames, sibling_code, |space, frames| {
        space.map(DATA, RW, frames)?;
        space.copy_to_user(DATA, &[0x7b])
    })
    .unwrap();
    let sibling_baseline = frames.available();
    assert_eq!(
        run_program(tables, frames, calls, |space, frames| {
            space.map(DATA, RW, frames)?;
            space.map(DATA + FRAME_BYTES, RW, frames)?;
            space.copy_to_user(CROSS, b"native-console\n")?;
            space.copy_to_user(GAP - 2, b"NO")
        })
        .unwrap(),
        Outcome::Exited(42)
    );
    assert_eq!(frames.available(), sibling_baseline);
    arch::serial::line(format_args!(
        "BNIX_NATIVE_CALLS exit=42 rejected=8 flags=clean"
    ));

    let no_data = |_: &mut AddressSpace<'_>, _: &mut FrameAllocator<'_>| Ok(());
    assert_eq!(
        run_program(tables, frames, fault, no_data).unwrap(),
        Outcome::Fault {
            vector: 14,
            code: 4,
            address: GAP
        }
    );
    assert_eq!(frames.available(), sibling_baseline);
    arch::serial::line(format_args!("BNIX_NATIVE_FAULT vector=14 frames=restored"));
    assert_eq!(
        run_program(tables, frames, illegal, no_data).unwrap(),
        Outcome::Fault {
            vector: 6,
            code: 0,
            address: 0
        }
    );
    assert_eq!(frames.available(), sibling_baseline);
    arch::serial::line(format_args!("BNIX_NATIVE_FAULT vector=6 frames=restored"));
    assert_eq!(
        run_program(tables, frames, bad_stack, no_data).unwrap(),
        Outcome::InvalidReturn
    );
    assert_eq!(frames.available(), sibling_baseline);
    arch::serial::line(format_args!("BNIX_NATIVE_BAD_RETURN frames=restored"));

    assert_eq!(run_owned(sibling, frames).unwrap(), Outcome::Exited(23));
    assert_eq!(frames.available(), baseline);
    assert_eq!(paging::root(), kernel_root);
    arch::serial::line(format_args!("BNIX_NATIVE_SIBLING exit=23 frames=restored"));
    assert_eq!(
        run_program(tables, frames, exit, |space, frames| {
            space.map(DATA, RW, frames)?;
            space.map(DATA, RW, frames)
        }),
        Err(Error::AlreadyMapped)
    );
    assert_eq!(frames.available(), baseline);

    for _ in 0..CYCLES {
        assert_eq!(
            run_program(tables, frames, exit, no_data).unwrap(),
            Outcome::Exited(0)
        );
        assert_eq!(frames.available(), baseline);
    }
    assert_eq!(paging::root(), kernel_root);
    arch::serial::line(format_args!(
        "BNIX_NATIVE_OK cycles={CYCLES} rollback=1 frames={baseline} restored={}",
        frames.available()
    ));
}
