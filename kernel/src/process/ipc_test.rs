use bnix_lifecycle::{ExitStatus, INIT, Pid};

use super::{
    native_scheduler::{
        Task,
        processes::{Event, IPC_ACCESS, IPC_BROKEN, IPC_FULL, IPC_SHORT, Processes},
    },
    *,
};

const DATA: u64 = 0x0060_0000;
const PEER: u64 = DATA + 8;
const GATE_ONE: u64 = DATA + 16;
const GATE_TWO: u64 = DATA + 24;
const EXIT_GATE: u64 = DATA + 32;
const PROGRESS: u64 = DATA + 40;
const CAPACITY: usize = 3;

global_asm!(
    include_str!("ipc_test.S"),
    data = const DATA,
    send = const IPC_SEND,
    receive = const IPC_RECEIVE,
    bad_address = const BAD_ADDRESS,
    bad_argument = const BAD_ARGUMENT,
    denied = const IPC_ACCESS,
    full = const IPC_FULL,
    short = const IPC_SHORT,
    broken = const IPC_BROKEN,
    unsupported = const NOT_IMPLEMENTED,
);

unsafe extern "C" {
    static bnix_ipc_start: u8;
    static bnix_ipc_end: u8;
    static bnix_ipc_unsupported_start: u8;
    static bnix_ipc_unsupported_end: u8;
}

fn task<'kernel>(tables: &'kernel Tables, frames: &mut FrameAllocator<'_>) -> Task<'kernel> {
    // SAFETY: Both labels delimit the linked immutable assembly fixture.
    let code = unsafe { payload(addr_of!(bnix_ipc_start), addr_of!(bnix_ipc_end)) };
    let space = load(tables, frames, code, |space, frames| {
        space.map(DATA, RW, frames)
    })
    .unwrap();
    Task::new(space, CODE, STACK_TOP)
}

fn write(processes: &mut Processes<'_, CAPACITY>, id: Pid, address: u64, value: u64) {
    processes
        .space_mut(id)
        .unwrap()
        .copy_to_user(address, &value.to_le_bytes())
        .unwrap();
}

fn progress(processes: &Processes<'_, CAPACITY>) -> u64 {
    let mut bytes = [0; 8];
    processes
        .space(INIT)
        .unwrap()
        .copy_from_user(PROGRESS, &mut bytes)
        .unwrap();
    u64::from_le_bytes(bytes)
}

pub(crate) fn run(tables: &Tables, frames: &mut FrameAllocator<'_>) {
    let baseline = frames.available();
    // SAFETY: These separate labels delimit the immutable unsupported probe.
    let outside = unsafe {
        payload(
            addr_of!(bnix_ipc_unsupported_start),
            addr_of!(bnix_ipc_unsupported_end),
        )
    };
    assert_eq!(
        run_program(tables, frames, outside, |_, _| Ok(())).unwrap(),
        Outcome::Exited(0)
    );
    let mut processes = Processes::<CAPACITY>::new(task(tables, frames));
    let sender = processes.spawn(INIT, task(tables, frames), frames).unwrap();
    let receiver = processes.spawn(INIT, task(tables, frames), frames).unwrap();
    for (id, role, peer) in [
        (INIT, 0, receiver),
        (sender, 1, receiver),
        (receiver, 2, sender),
    ] {
        write(&mut processes, id, DATA, role);
        write(&mut processes, id, PEER, peer.get());
    }
    let roots = [INIT, sender, receiver].map(|id| processes.space(id).unwrap().root());
    assert!(roots[0] != roots[1] && roots[0] != roots[2] && roots[1] != roots[2]);
    processes.authorize_ipc(sender, receiver);

    let timer = arch::timer::PreemptionTimer::unmask();
    let (mut parked, mut delivered, mut full, mut short, mut foreign) = (0, 0, 0, 0, 0);
    let mut queued = 0;
    let mut exits = 0;
    let mut observed_sibling_progress = false;
    let mut read_was_parked = false;
    let before = progress(&processes);
    for _ in 0..160 {
        match processes.step(frames).unwrap() {
            Event::IpcParked(id) => {
                assert_eq!(id, receiver);
                assert!(!read_was_parked);
                read_was_parked = true;
                parked += 1;
                if parked == 2 {
                    write(&mut processes, sender, EXIT_GATE, 1);
                }
            }
            Event::Preempted(id) => {
                assert!(
                    !read_was_parked || id != receiver,
                    "IPC reader resumed early"
                );
                if id == INIT && progress(&processes) > before && parked == 1 && queued == 0 {
                    observed_sibling_progress = true;
                    write(&mut processes, sender, GATE_ONE, 1);
                }
            }
            Event::IpcResolved(id, result) => match (id, result) {
                (INIT, IPC_ACCESS) => foreign += 1,
                (id, 5) if id == sender => {
                    assert!(read_was_parked && observed_sibling_progress);
                    read_was_parked = false;
                    queued += 1;
                    delivered += 1; // The owner completed the saved receiver in the send step.
                    write(&mut processes, sender, GATE_TWO, 1);
                }
                (id, 6) if id == sender => queued += 1,
                (id, IPC_FULL) if id == sender => {
                    full += 1;
                    write(&mut processes, receiver, GATE_TWO, 1);
                }
                (id, IPC_SHORT) if id == receiver => short += 1,
                (id, 6) if id == receiver => delivered += 1,
                other => panic!("unexpected IPC reply: {other:?}"),
            },
            Event::Terminal(id, notification) => {
                assert_eq!(notification.parent, INIT);
                assert_eq!(processes.reap(INIT, id), Ok(Some(ExitStatus::Exited(0))));
                exits += 1;
                if id == sender {
                    assert!(read_was_parked);
                    read_was_parked = false;
                    assert!(processes.ipc_closed());
                }
                if exits == 2 {
                    break;
                }
            }
            other => panic!("unexpected scheduler event in IPC profile: {other:?}"),
        }
    }
    assert_eq!(
        (parked, queued, delivered, full, short, foreign, exits),
        (2, 2, 2, 1, 1, 1, 2)
    );
    assert!(observed_sibling_progress);
    drop(timer);
    processes.shutdown(frames);
    assert_eq!(frames.available(), baseline);
    arch::serial::line(format_args!(
        "BNIX_IPC_OK parked={parked} delivered={delivered} full={full} short={short} foreign={foreign} invalid=4 broken=1 peer_progress=1 frames={baseline} restored={}",
        frames.available()
    ));
}
