use bnix_lifecycle::{Error as LifecycleError, ExitNotification, ExitStatus, INIT, Pid};

use super::{
    native_scheduler::{
        Task,
        processes::{Event, Processes},
    },
    *,
};

const DATA: u64 = 0x0060_0000;
const PROGRESS: u64 = DATA + 8;
const COMMAND: u64 = DATA + 16;
const CAPACITY: usize = 4;

global_asm!(include_str!("lifecycle_test.S"), data = const DATA);

unsafe extern "C" {
    static bnix_lifecycle_start: u8;
    static bnix_lifecycle_end: u8;
}

fn task<'kernel>(tables: &'kernel Tables, frames: &mut FrameAllocator<'_>) -> Task<'kernel> {
    // SAFETY: Both labels delimit one immutable fixture in kernel rodata.
    let code = unsafe { payload(addr_of!(bnix_lifecycle_start), addr_of!(bnix_lifecycle_end)) };
    let space = load(tables, frames, code, |space, frames| {
        space.map(DATA, RW, frames)
    })
    .unwrap();
    Task::new(space, CODE, STACK_TOP)
}

fn write(processes: &mut Processes<'_, CAPACITY>, id: Pid, address: u64, data: u64) {
    processes
        .space_mut(id)
        .unwrap()
        .copy_to_user(address, &data.to_le_bytes())
        .unwrap();
}

fn progress(processes: &Processes<'_, CAPACITY>, id: Pid) -> u64 {
    let mut bytes = [0; 8];
    processes
        .space(id)
        .unwrap()
        .copy_from_user(PROGRESS, &mut bytes)
        .unwrap();
    u64::from_le_bytes(bytes)
}

fn terminal(
    processes: &mut Processes<'_, CAPACITY>,
    frames: &mut FrameAllocator<'_>,
    target: Pid,
) -> ExitNotification {
    for _ in 0..32 {
        match processes.step(frames).unwrap() {
            Event::Terminal(id, notification) => {
                assert_eq!(id, target);
                assert!(processes.space(id).is_none());
                return notification;
            }
            Event::Preempted(_) => (),
            other => panic!("unexpected wait in lifecycle profile: {other:?}"),
        }
    }
    panic!("expected child did not terminate");
}

pub(crate) fn run(tables: &Tables, frames: &mut FrameAllocator<'_>) {
    let baseline = frames.available();
    let mut processes = Processes::<CAPACITY>::new(task(tables, frames));
    let child = processes.spawn(INIT, task(tables, frames), frames).unwrap();
    let sibling = processes.spawn(INIT, task(tables, frames), frames).unwrap();
    let grandchild = processes
        .spawn(child, task(tables, frames), frames)
        .unwrap();
    assert_eq!(
        [INIT.get(), child.get(), sibling.get(), grandchild.get()],
        [1, 2, 3, 4]
    );
    let before_full = frames.available();
    assert_eq!(
        processes.spawn(INIT, task(tables, frames), frames),
        Err(LifecycleError::Full)
    );
    assert_eq!(frames.available(), before_full);
    let ids = [INIT, child, sibling, grandchild];
    let roots = ids.map(|id| {
        write(&mut processes, id, DATA, id.get());
        processes.space(id).unwrap().root()
    });
    for (index, root) in roots.iter().enumerate() {
        assert!(!roots[..index].contains(root));
    }

    let timer = arch::timer::PreemptionTimer::unmask();
    for _ in 0..32 {
        assert!(matches!(
            processes.step(frames).unwrap(),
            Event::Preempted(_)
        ));
        if ids.into_iter().all(|id| progress(&processes, id) > 0) {
            break;
        }
    }
    assert!(ids.into_iter().all(|id| progress(&processes, id) > 0));
    assert_eq!(processes.reap(INIT, child), Ok(None));
    assert_eq!(
        processes.reap(sibling, child),
        Err(LifecycleError::NotChild)
    );

    write(&mut processes, grandchild, COMMAND, 1);
    assert_eq!(terminal(&mut processes, frames, grandchild).parent, child);
    assert_eq!(
        processes.reap(INIT, grandchild),
        Err(LifecycleError::NotChild)
    );

    write(&mut processes, child, COMMAND, 1);
    assert_eq!(
        terminal(&mut processes, frames, child),
        ExitNotification {
            parent: INIT,
            init_adopted_zombie: true
        }
    );
    assert_eq!(
        processes.reap(INIT, child),
        Ok(Some(ExitStatus::Exited(12)))
    );
    assert_eq!(
        processes.reap(INIT, grandchild),
        Ok(Some(ExitStatus::Exited(14)))
    );
    assert_eq!(processes.reap(INIT, child), Err(LifecycleError::Missing));

    write(&mut processes, sibling, COMMAND, 2);
    assert_eq!(terminal(&mut processes, frames, sibling).parent, INIT);
    assert_eq!(
        processes.reap(INIT, sibling),
        Ok(Some(ExitStatus::Fault {
            vector: 6,
            error: 0
        }))
    );
    assert_eq!(processes.reap(INIT, sibling), Err(LifecycleError::Missing));
    let current_progress = progress(&processes, INIT);
    for _ in 0..8 {
        assert!(matches!(
            processes.step(frames).unwrap(),
            Event::Preempted(INIT)
        ));
        if progress(&processes, INIT) > current_progress {
            break;
        }
    }
    assert!(progress(&processes, INIT) > current_progress);

    let replacement = processes.spawn(INIT, task(tables, frames), frames).unwrap();
    assert_eq!(replacement.get(), 5);
    write(&mut processes, replacement, DATA, replacement.get());
    write(&mut processes, replacement, COMMAND, 1);
    assert_eq!(terminal(&mut processes, frames, replacement).parent, INIT);
    assert_eq!(
        processes.reap(INIT, replacement),
        Ok(Some(ExitStatus::Exited(15)))
    );
    drop(timer);
    processes.shutdown(frames);
    assert_eq!(frames.available(), baseline);
    arch::serial::line(format_args!(
        "BNIX_LIFECYCLE_OK live=4 reaped=4 fault=6 adopted=1 denied=2 duplicate=2 replacement=5 parent_progress=1 frames={baseline} restored={}",
        frames.available()
    ));
}
