use super::{
    super::wait_queue::{Condition, WaitQueue},
    *,
};

const PROGRESS: u64 = DATA + 8;
const RELEASE: u64 = DATA + 16;
const WAIT_TICKS: u64 = 5;

global_asm!(
    include_str!("deadline.S"),
    data = const DATA,
    progress = const PROGRESS,
    release = const RELEASE,
);

unsafe extern "C" {
    static bnix_deadline_start: u8;
    static bnix_deadline_end: u8;
}

fn progress(task: &Task<'_>) -> u64 {
    let mut value = [0; 8];
    task.space.copy_from_user(PROGRESS, &mut value).unwrap();
    u64::from_le_bytes(value)
}

pub(crate) fn run(tables: &Tables, frames: &mut FrameAllocator<'_>) {
    let baseline = frames.available();
    let root = paging::root();
    let sleeper = ThreadId::new(1).unwrap();
    let runner = ThreadId::new(2).unwrap();
    let [mut sleeping, mut running] = load_tasks(tables, frames, [sleeper, runner]);
    assert_ne!(sleeping.space.root(), running.space.root());

    let timer = arch::timer::PreemptionTimer::unmask();
    let parked_progress = start_task(&mut sleeping);
    let parked = timer.ticks();
    let deadline = parked.checked_add(WAIT_TICKS).unwrap();
    let mut ready = ReadyQueue::<2>::new();
    let mut waiting = WaitQueue::<1>::new();
    waiting
        .block(sleeper, Condition::Deadline(deadline))
        .unwrap();
    ready.enqueue(runner).unwrap();
    let mut peer_slices = 0;
    let mut early = 0;
    loop {
        assert_eq!(ready.dequeue(), Some(runner));
        assert_eq!(
            run_slice(&running.space, &mut running.continuation).unwrap(),
            None
        );
        assert_eq!(paging::root(), root);
        peer_slices += 1;
        let now = timer.ticks();
        assert_eq!(now, parked + peer_slices);
        assert_eq!(progress(&sleeping), parked_progress);
        let wake = waiting.expire(now, &mut ready).unwrap();
        match wake {
            Some(id) => {
                assert_eq!(id, sleeper);
                assert_eq!(now, deadline);
                break;
            }
            None => {
                assert!(now < deadline);
                early += 1;
                ready.enqueue(runner).unwrap();
            }
        }
    }
    let sibling_progress = progress(&running);
    assert!(sibling_progress > 0, "ready sibling made no user progress");
    assert_eq!(ready.dequeue(), Some(sleeper));
    assert_eq!(waiting.expire(deadline, &mut ready).unwrap(), None);

    // Leave the exit latch closed for another complete scheduled user slice.
    // This distinguishes an actual resumed continuation from a mere wakeup.
    assert_eq!(
        run_slice(&sleeping.space, &mut sleeping.continuation).unwrap(),
        None
    );
    assert!(progress(&sleeping) > parked_progress);
    assert_eq!(timer.ticks(), deadline + 1);
    finish_tasks([(sleeper, sleeping), (runner, running)], frames);
    drop(timer);
    assert_eq!(frames.available(), baseline);
    arch::serial::line(format_args!(
        "BNIX_DEADLINE_OK slept={WAIT_TICKS} early_checks={early} peer_slices={peer_slices} peer_progress={sibling_progress} resumed=1 frames={baseline} restored={}",
        frames.available()
    ));
}

pub(crate) fn run_idle(tables: &Tables, frames: &mut FrameAllocator<'_>) {
    let baseline = frames.available();
    let root = paging::root();
    let ids = [ThreadId::new(1).unwrap(), ThreadId::new(2).unwrap()];
    let mut tasks = load_tasks(tables, frames, ids);
    assert_ne!(tasks[0].space.root(), tasks[1].space.root());

    let timer = arch::timer::PreemptionTimer::unmask();
    let parked_progress = tasks.each_mut().map(start_task);
    let parked = timer.ticks();
    let deadline = parked.checked_add(WAIT_TICKS).unwrap();
    let mut ready = ReadyQueue::<2>::new();
    let mut waiting = WaitQueue::<2>::new();
    for id in ids {
        waiting.block(id, Condition::Deadline(deadline)).unwrap();
    }

    let mut early = 0;
    for expected_tick in parked + 1..=deadline {
        assert_eq!(ready.dequeue(), None);
        let now = timer.idle_until_tick();
        assert!(paging::interrupts_disabled());
        assert_eq!(paging::root(), root);
        assert_eq!(now, expected_tick);
        assert_eq!(tasks.each_ref().map(progress), parked_progress);
        if now < deadline {
            assert_eq!(waiting.expire(now, &mut ready).unwrap(), None);
            early += 1;
        }
    }

    for id in ids {
        assert_eq!(waiting.expire(deadline, &mut ready).unwrap(), Some(id));
    }
    assert_eq!(waiting.expire(deadline, &mut ready).unwrap(), None);
    let idle_ticks = timer.ticks() - parked;
    for ((id, task), previous) in ids.into_iter().zip(&mut tasks).zip(parked_progress) {
        assert_eq!(ready.dequeue(), Some(id));
        assert_eq!(
            run_slice(&task.space, &mut task.continuation).unwrap(),
            None
        );
        assert!(progress(task) > previous);
    }
    assert_eq!(ready.dequeue(), None);
    let [first, second] = tasks;
    finish_tasks([(ids[0], first), (ids[1], second)], frames);
    drop(timer);
    assert_eq!(frames.available(), baseline);
    arch::serial::line(format_args!(
        "BNIX_IDLE_WAKE_OK blocked=2 idle_ticks={idle_ticks} early_checks={early} resumed=2 frames={baseline} restored={}",
        frames.available()
    ));
}
fn load_tasks<'kernel>(
    tables: &'kernel Tables,
    frames: &mut FrameAllocator<'_>,
    ids: [ThreadId; 2],
) -> [Task<'kernel>; 2] {
    // SAFETY: The labels enclose the immutable assembly fixture.
    let code = unsafe { payload(addr_of!(bnix_deadline_start), addr_of!(bnix_deadline_end)) };
    ids.map(|id| Task {
        space: load(tables, frames, code, |space, frames| {
            space.map(DATA, RW, frames)?;
            space.copy_to_user(DATA, &id.get().to_le_bytes())
        })
        .unwrap(),
        continuation: user::UserContinuation::new(CODE, STACK_TOP),
    })
}

fn start_task(task: &mut Task<'_>) -> u64 {
    for _ in 0..WAIT_TICKS {
        assert_eq!(
            run_slice(&task.space, &mut task.continuation).unwrap(),
            None
        );
        if progress(task) != 0 {
            break;
        }
    }
    let parked_progress = progress(task);
    assert!(parked_progress > 0, "sleeper never began its workload");
    parked_progress
}

fn finish_tasks(tasks: [(ThreadId, Task<'_>); 2], frames: &mut FrameAllocator<'_>) {
    for (id, mut task) in tasks {
        task.space
            .copy_to_user(RELEASE, &1_u64.to_le_bytes())
            .unwrap();
        let mut exit = None;
        for _ in 0..WAIT_TICKS {
            exit = run_slice(&task.space, &mut task.continuation).unwrap();
            if exit.is_some() {
                break;
            }
        }
        assert_eq!(exit, Some(Outcome::Exited(id.get() as u32)));
        task.space.destroy(frames);
    }
}
