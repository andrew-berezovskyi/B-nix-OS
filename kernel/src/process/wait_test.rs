use bnix_lifecycle::{Error as LifecycleError, ExitStatus, INIT, Pid};

use super::{
    native_scheduler::{
        Task,
        processes::{Event, Processes, WAIT_FAULT_TAG, WAIT_NO_CHILD},
    },
    scheduler::ownership::Error as OwnershipError,
    *,
};

const DATA: u64 = 0x0060_0000;
const FIRST: u64 = DATA + 8;
const SECOND: u64 = DATA + 16;
const RELEASE: u64 = DATA + 24;
const PROGRESS: u64 = DATA + 32;
const CAPACITY: usize = 4;

global_asm!(
    include_str!("wait_test.S"),
    data = const DATA,
    wait = const WAIT,
    invalid = const BAD_ARGUMENT,
    nochild = const WAIT_NO_CHILD,
    unsupported = const NOT_IMPLEMENTED,
    fault = const (WAIT_FAULT_TAG | (6_i64 << 32)),
);

unsafe extern "C" {
    static bnix_wait_start: u8;
    static bnix_wait_end: u8;
    static bnix_wait_unsupported_start: u8;
    static bnix_wait_unsupported_end: u8;
}

fn task<'kernel>(tables: &'kernel Tables, frames: &mut FrameAllocator<'_>) -> Task<'kernel> {
    // SAFETY: These labels delimit one immutable assembly program.
    let code = unsafe { payload(addr_of!(bnix_wait_start), addr_of!(bnix_wait_end)) };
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
    // SAFETY: These labels delimit an independent, immutable syscall probe.
    let unsupported = unsafe {
        payload(
            addr_of!(bnix_wait_unsupported_start),
            addr_of!(bnix_wait_unsupported_end),
        )
    };
    assert_eq!(
        run_program(tables, frames, unsupported, |_, _| Ok(())).unwrap(),
        Outcome::Exited(0)
    );
    assert_eq!(frames.available(), baseline);

    let mut processes = Processes::<CAPACITY>::new(task(tables, frames));
    let parent = processes.spawn(INIT, task(tables, frames), frames).unwrap();
    let first = processes
        .spawn(parent, task(tables, frames), frames)
        .unwrap();
    let second = processes
        .spawn(parent, task(tables, frames), frames)
        .unwrap();
    write(&mut processes, parent, DATA, 1);
    write(&mut processes, parent, FIRST, first.get());
    write(&mut processes, parent, SECOND, second.get());
    write(&mut processes, first, DATA, 2);
    write(&mut processes, first, SECOND, second.get());
    write(&mut processes, second, DATA, 3);

    let timer = arch::timer::PreemptionTimer::unmask();
    let mut parked = 0;
    let mut first_grant = None;
    let mut stale_rejected = 0;
    let mut completed = 0;
    let mut pending = None;
    let mut immediate = 0;
    let mut parent_exited = false;
    for _ in 0..160 {
        match processes.step(frames).unwrap() {
            Event::WaitParked(caller, child) => {
                assert_eq!(caller, parent);
                assert_eq!(child, [first, second][parked]);
                assert!(pending.replace(child).is_none());
                let current = processes
                    .pending_wait_grant(caller)
                    .expect("actual blocked wait grant");
                assert_eq!(current.thread(), caller);
                if let Some(first) = first_grant {
                    assert_ne!(first, current);
                    assert_eq!(
                        processes.replay_wait_grant(&first),
                        (
                            Err(OwnershipError::StaleGrant),
                            Err(OwnershipError::StaleGrant)
                        )
                    );
                    assert_eq!(processes.pending_wait_grant(caller), Some(current));
                    stale_rejected += 1;
                } else {
                    first_grant = Some(current);
                }
                parked += 1;
                assert!(processes.space(child).is_some());
                write(&mut processes, child, RELEASE, 1);
            }
            Event::Terminal(id, notification) if id == parent => {
                assert_eq!(notification.parent, INIT);
                assert_eq!(
                    processes.reap(INIT, parent),
                    Ok(Some(ExitStatus::Exited(0)))
                );
                parent_exited = true;
                break;
            }
            Event::Terminal(id, notification) => {
                assert_eq!(pending.take(), Some(id));
                assert_eq!(notification.parent, parent);
                assert!(processes.space(id).is_none());
                assert_eq!(processes.reap(parent, id), Err(LifecycleError::Missing));
                completed += 1;
            }
            Event::WaitResolved(id) => {
                assert!(id == first || id == parent);
                immediate += 1;
            }
            Event::IpcParked(_)
            | Event::IpcResolved(_, _)
            | Event::SpawnReturned(_, _)
            | Event::FileReturned => {
                panic!("unexpected native request during wait")
            }
            Event::Preempted(id) => {
                assert!(
                    pending.is_none() || id != parent,
                    "parked parent dispatched early"
                );
            }
        }
    }
    assert!(parent_exited);
    assert_eq!((parked, completed, immediate, stale_rejected), (2, 2, 2, 1));
    let previous = progress(&processes);
    for _ in 0..8 {
        assert!(matches!(
            processes.step(frames).unwrap(),
            Event::Preempted(INIT)
        ));
        if progress(&processes) > previous {
            break;
        }
    }
    assert!(progress(&processes) > previous);
    drop(timer);
    processes.shutdown(frames);
    assert_eq!(frames.available(), baseline);
    arch::serial::line(format_args!(
        "BNIX_WAIT_OK parked={parked} completed={completed} invalid=1 foreign=1 duplicate=1 unsupported=1 fault=6 parent_exit=0 frames={baseline} restored={}",
        frames.available()
    ));
}
