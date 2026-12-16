use super::{native_scheduler::Task, *};

const DATA: u64 = 0x0060_0000;
const PROGRESS: u64 = DATA + 8;
const RELEASE: u64 = DATA + 16;
const FIRST: u64 = DATA + 32;
const CROSS_GOOD: u64 = DATA + FRAME_BYTES - 1;
const CROSS_BAD: u64 = DATA + 2 * FRAME_BYTES - 1;
const GAP: u64 = DATA + 3 * FRAME_BYTES;
const RX_TIMEOUT_TICKS: u64 = 2_500;

global_asm!(
    include_str!("console_read_test.S"),
    data = const DATA,
    first = const FIRST,
    cross_good = const CROSS_GOOD,
    cross_bad = const CROSS_BAD,
    gap = const GAP,
    code = const CODE,
    read = const READ,
    limit_plus_one = const (READ_LIMIT + 1),
    bad_handle = const BAD_HANDLE,
    bad_argument = const BAD_ARGUMENT,
    bad_address = const BAD_ADDRESS,
    not_implemented = const NOT_IMPLEMENTED,
);

unsafe extern "C" {
    static bnix_read_user_start: u8;
    static bnix_read_user_end: u8;
    static bnix_read_unsupported_start: u8;
    static bnix_read_unsupported_end: u8;
}

fn task<'kernel>(
    tables: &'kernel Tables,
    frames: &mut FrameAllocator<'_>,
    role: u64,
) -> Task<'kernel> {
    // SAFETY: The assembly labels delimit one immutable CPL3 fixture.
    let code = unsafe { payload(addr_of!(bnix_read_user_start), addr_of!(bnix_read_user_end)) };
    let space = load(tables, frames, code, |space, frames| {
        space.map(DATA, RW, frames)?;
        space.map(DATA + FRAME_BYTES, RW, frames)?;
        space.copy_to_user(DATA, &role.to_le_bytes())?;
        space.copy_to_user(DATA + FRAME_BYTES, &[0xd5])
    })
    .unwrap();
    Task::new(space, CODE, STACK_TOP)
}

fn slice(task: &mut Task<'_>) -> Slice {
    let root = paging::root();
    let result = run_scheduled(&task.space, &mut task.continuation).unwrap();
    assert_eq!(paging::root(), root);
    assert!(paging::interrupts_disabled());
    result
}

fn park(task: &mut Task<'_>) -> ConsoleRead {
    for _ in 0..32 {
        match slice(task) {
            Slice::Blocked(Blocking::Read(request)) => return request,
            Slice::Preempted => (),
            _ => panic!("reader failed before blocking for console input"),
        }
    }
    panic!("reader did not issue a bounded read");
}

fn finish(task: &mut Task<'_>, expected: u32) {
    for _ in 0..32 {
        match slice(task) {
            Slice::Terminated(outcome) => {
                assert_eq!(outcome, Outcome::Exited(expected));
                return;
            }
            Slice::Preempted => (),
            Slice::Blocked(_) => panic!("unexpected blocked task at console test exit"),
        }
    }
    panic!("console test process did not exit");
}

fn progress(task: &Task<'_>) -> u64 {
    let mut bytes = [0; 8];
    task.space.copy_from_user(PROGRESS, &mut bytes).unwrap();
    u64::from_le_bytes(bytes)
}

fn await_rx(timer: &arch::timer::PreemptionTimer, sibling: &mut Task<'_>) {
    let start = timer.ticks();
    while !arch::serial::input_ready() {
        assert!(
            timer.ticks() - start < RX_TIMEOUT_TICKS,
            "COM1 input deadline expired"
        );
        assert!(matches!(slice(sibling), Slice::Preempted));
    }
}

fn complete_read(task: &mut Task<'_>, read: ConsoleRead, expected: u8) {
    // A parked task owns stable page tables. Recheck the entire validated
    // destination before removing any UART data. Only this owner consumes RX.
    task.space
        .validate_user_write(read.address, read.len)
        .unwrap();
    let mut bytes = [0; READ_LIMIT];
    let received = arch::serial::read_available(&mut bytes[..read.len]);
    assert_eq!(&bytes[..received], &[expected]);
    task.space
        .copy_to_user(read.address, &bytes[..received])
        .unwrap();
    task.continuation.set_syscall_result(received as i64);
}

pub(crate) fn run(tables: &Tables, frames: &mut FrameAllocator<'_>) {
    let baseline = frames.available();
    // SAFETY: These labels delimit an independent immutable syscall probe.
    let outside = unsafe {
        payload(
            addr_of!(bnix_read_unsupported_start),
            addr_of!(bnix_read_unsupported_end),
        )
    };
    assert_eq!(
        run_program(tables, frames, outside, |_, _| Ok(())).unwrap(),
        Outcome::Exited(0)
    );
    assert_eq!(frames.available(), baseline);

    let mut reader = task(tables, frames, 1);
    let mut sibling = task(tables, frames, 2);
    assert_ne!(reader.space.root(), sibling.space.root());
    let timer = arch::timer::PreemptionTimer::unmask();
    assert!(
        !arch::serial::input_ready(),
        "input arrived before the armed marker"
    );
    let first = park(&mut reader);
    assert_eq!((first.address, first.len), (FIRST, 1));
    for _ in 0..32 {
        assert!(matches!(slice(&mut sibling), Slice::Preempted));
        if progress(&sibling) != 0 {
            break;
        }
    }
    assert!(progress(&sibling) > 0);
    assert!(
        !arch::serial::input_ready(),
        "input arrived before the armed marker"
    );
    arch::serial::line(format_args!(
        "BNIX_CONSOLE_READ_ARMED reader=parked sibling=progressed"
    ));
    await_rx(&timer, &mut sibling);
    complete_read(&mut reader, first, b'A');

    // Prove a second byte is already pending when the reader receives its
    // first result and attempts the invalid requests. Only a later valid
    // request may remove the byte from the hardware FIFO.
    await_rx(&timer, &mut sibling);
    let second = park(&mut reader);
    assert_eq!((second.address, second.len), (CROSS_GOOD, 2));
    assert!(
        arch::serial::input_ready(),
        "invalid request consumed pending input"
    );
    complete_read(&mut reader, second, b'Z');
    finish(&mut reader, 0);
    sibling
        .space
        .copy_to_user(RELEASE, &1_u64.to_le_bytes())
        .unwrap();
    finish(&mut sibling, 2);
    drop(timer);
    reader.space.destroy(frames);
    sibling.space.destroy(frames);
    assert_eq!(frames.available(), baseline);
    arch::serial::line(format_args!(
        "BNIX_CONSOLE_READ_OK reads=2 bytes=2 invalid=6 pending=preserved sibling=progressed resumed=2 frames={baseline} restored={}",
        frames.available()
    ));
}
