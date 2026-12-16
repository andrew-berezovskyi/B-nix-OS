use super::{
    scheduler::{ReadyQueue, ThreadId},
    wait_queue::{Condition, WaitQueue},
    *,
};

const DATA: u64 = 0x0060_0000;
const PROGRESS: u64 = DATA + 8;
const RELEASE: u64 = DATA + 16;
const DELAYS: [u64; 2] = [12, 16];

global_asm!(include_str!("sleep_test.S"), data = const DATA, sleep = const SLEEP,
    first = const DELAYS[0], second = const DELAYS[1]);

unsafe extern "C" {
    static bnix_sleep_start: u8;
    static bnix_sleep_end: u8;
    static bnix_sleep_bad_start: u8;
    static bnix_sleep_bad_end: u8;
}

struct Task<'kernel> {
    space: AddressSpace<'kernel>,
    continuation: user::UserContinuation,
}

fn progress(task: &Task<'_>) -> u64 {
    let mut bytes = [0; 8];
    task.space.copy_from_user(PROGRESS, &mut bytes).unwrap();
    u64::from_le_bytes(bytes)
}

pub(crate) fn run(tables: &Tables, frames: &mut FrameAllocator<'_>) {
    let baseline = frames.available();
    let kernel = paging::root();
    // Test return validation before exposing IRQ0. This task cannot be
    // preempted between loading its invalid RSP and issuing SYSCALL.
    // SAFETY: The labels enclose a separate immutable test payload.
    let bad_code = unsafe { payload(addr_of!(bnix_sleep_bad_start), addr_of!(bnix_sleep_bad_end)) };
    let bad_task = load(tables, frames, bad_code, |_, _| Ok(())).unwrap();
    let mut bad_continuation = user::UserContinuation::new(CODE, STACK_TOP);
    assert!(matches!(
        run_scheduled(&bad_task, &mut bad_continuation).unwrap(),
        Slice::Terminated(Outcome::InvalidReturn)
    ));
    bad_task.destroy(frames);
    assert_eq!(frames.available(), baseline);
    arch::serial::line(format_args!("BNIX_SLEEP_BAD_RETURN rejected=1"));
    let ids = [ThreadId::new(1).unwrap(), ThreadId::new(2).unwrap()];
    // SAFETY: These labels delimit a single immutable user-test assembly blob.
    let code = unsafe { payload(addr_of!(bnix_sleep_start), addr_of!(bnix_sleep_end)) };
    let mut tasks = ids.map(|id| {
        let space = load(tables, frames, code, |space, frames| {
            space.map(DATA, RW, frames)?;
            let value = id.get().to_le_bytes();
            space.copy_to_user(DATA, &value)?;
            space.copy_to_user(DATA + 24, &value)
        })
        .unwrap();
        Some(Task {
            space,
            continuation: user::UserContinuation::new(CODE, STACK_TOP),
        })
    });
    assert_ne!(
        tasks[0].as_ref().unwrap().space.root(),
        tasks[1].as_ref().unwrap().space.root()
    );

    let mut ready = ReadyQueue::<2>::new();
    let mut waits = WaitQueue::<2>::new();
    for id in ids {
        ready.enqueue(id).unwrap();
    }
    let timer = arch::timer::PreemptionTimer::unmask();
    let mut deadlines: [Option<(u64, u64)>; 2] = [None, None];
    let mut woken = [false; 2];
    let mut idle_ticks = 0;
    let mut peer_progress = 0;
    let mut exits = 0;
    let mut slept = 0;
    while exits < tasks.len() {
        let now = timer.ticks();
        for (index, wait) in deadlines.iter().enumerate() {
            if let Some((_, parked_progress)) = wait {
                assert_eq!(progress(tasks[index].as_ref().unwrap()), *parked_progress);
            }
        }
        while let Some(id) = waits.expire(now, &mut ready).unwrap() {
            let index = id.get() as usize - 1;
            let (deadline, _) = deadlines[index].take().unwrap();
            assert_eq!(now, deadline);
            woken[index] = true;
        }
        let Some(id) = ready.dequeue() else {
            assert!(deadlines.iter().any(Option::is_some));
            idle_ticks += timer.idle_until_tick() - now;
            continue;
        };
        let index = id.get() as usize - 1;
        assert!(deadlines[index].is_none());
        let task = tasks[index].as_mut().unwrap();
        let slice = run_scheduled(&task.space, &mut task.continuation).unwrap();
        assert_eq!(paging::root(), kernel);
        assert!(paging::interrupts_disabled());
        match slice {
            Slice::Preempted => {
                if index == 1 && deadlines[0].is_some() {
                    let made = progress(task);
                    if made != 0 {
                        peer_progress = made;
                        task.space
                            .copy_to_user(RELEASE, &1_u64.to_le_bytes())
                            .unwrap();
                    }
                }
                ready.enqueue(id).unwrap();
            }
            Slice::Blocked(Blocking::Sleep(deadline)) => {
                assert!(!woken[index]);
                assert_eq!(deadline, timer.ticks() + DELAYS[index]);
                deadlines[index] = Some((deadline, progress(task)));
                waits.block(id, Condition::Deadline(deadline)).unwrap();
                slept += 1;
            }
            Slice::Blocked(_) => panic!("unexpected blocking operation in sleep profile"),
            Slice::Terminated(outcome) => {
                assert!(woken[index]);
                assert_eq!(outcome, Outcome::Exited(id.get() as u32));
                tasks[index].take().unwrap().space.destroy(frames);
                exits += 1;
            }
        }
    }
    drop(timer);
    assert_eq!(slept, 2);
    assert!(peer_progress > 0 && idle_ticks > 0);
    assert_eq!(frames.available(), baseline);
    arch::serial::line(format_args!(
        "BNIX_SLEEP_OK calls={slept} invalid=6 idle_ticks={idle_ticks} peer_progress={peer_progress} resumed={exits} frames={baseline} restored={}",
        frames.available()
    ));
}
