use bnix_lifecycle::{ExitStatus, INIT};

use super::{
    native_scheduler::{
        Task,
        processes::{Event, Processes},
    },
    *,
};

const DATA: u64 = 0x0060_0000;
const CAPACITY: usize = 3;

global_asm!(
    include_str!("spawn_test.S"),
    data = const DATA,
    spawn = const SPAWN,
    wait = const WAIT,
    bad_address = const BAD_ADDRESS,
    bad_argument = const BAD_ARGUMENT,
    not_implemented = const NOT_IMPLEMENTED,
);

unsafe extern "C" {
    static bnix_spawn_user_start: u8;
    static bnix_spawn_user_end: u8;
    static bnix_spawn_unsupported_start: u8;
    static bnix_spawn_unsupported_end: u8;
}

fn task<'kernel>(
    tables: &'kernel Tables,
    frames: &mut FrameAllocator<'_>,
    role: u8,
) -> Task<'kernel> {
    // SAFETY: The linker labels delimit the immutable assembly fixture.
    let code = unsafe {
        payload(
            addr_of!(bnix_spawn_user_start),
            addr_of!(bnix_spawn_user_end),
        )
    };
    let space = load(tables, frames, code, |space, frames| {
        space.map(DATA, RW, frames)?;
        space.copy_to_user(DATA, &[role])
    })
    .unwrap();
    Task::new(space, CODE, STACK_TOP)
}

pub(crate) fn run(
    tables: &Tables,
    frames: &mut FrameAllocator<'_>,
    archive: &bnix_initramfs::Archive<'_>,
) {
    let baseline = frames.available();
    // SAFETY: The linker labels delimit an independent immutable ABI probe.
    let outside = unsafe {
        payload(
            addr_of!(bnix_spawn_unsupported_start),
            addr_of!(bnix_spawn_unsupported_end),
        )
    };
    assert_eq!(
        run_program(tables, frames, outside, |_, _| Ok(())).unwrap(),
        Outcome::Exited(0)
    );
    assert_eq!(frames.available(), baseline);

    let mut processes = Processes::<CAPACITY>::new(task(tables, frames, 0));
    let parent = processes
        .spawn(INIT, task(tables, frames, 1), frames)
        .unwrap();
    let init_root = processes.space(INIT).unwrap().root();
    let parent_root = processes.space(parent).unwrap().root();
    assert_ne!(init_root, parent_root);
    let timer = arch::timer::PreemptionTimer::unmask();
    let mut spawn_replies = 0;
    let mut exited_children = 0;
    let mut parent_exited = false;
    let mut observed_supervisor = false;
    for _ in 0..160 {
        let before = frames.available();
        match processes
            .step_with_archive(frames, tables, archive)
            .unwrap()
        {
            Event::SpawnReturned(id, result) => {
                assert_eq!(id, parent);
                assert_eq!(result, [-2, 3, -11, 4][spawn_replies]);
                spawn_replies += 1;
                if result > 0 {
                    let child = bnix_lifecycle::Pid::new(result as u64).unwrap();
                    let child_root = processes.space(child).unwrap().root();
                    assert!(![init_root, parent_root].contains(&child_root));
                    assert!(frames.available() < before);
                } else {
                    assert_eq!(frames.available(), before, "spawn failure lost frames");
                }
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
                assert_eq!(id.get(), [3, 4][exited_children]);
                assert_eq!(notification.parent, parent);
                assert!(processes.space(id).is_none());
                exited_children += 1;
            }
            Event::Preempted(INIT) => observed_supervisor = true,
            Event::Preempted(_) | Event::WaitParked(_, _) | Event::WaitResolved(_) => (),
            other => panic!("unexpected event in native spawn profile: {other:?}"),
        }
    }
    assert!(parent_exited && observed_supervisor);
    assert_eq!((spawn_replies, exited_children), (4, 2));
    drop(timer);
    processes.shutdown(frames);
    assert_eq!(frames.available(), baseline);
    arch::serial::line(format_args!(
        "BNIX_SPAWN_OK children=2 missing=1 malformed=3 invalid=1 full=1 unsupported=1 statuses=2,0 pids=3,4 frames={baseline} restored={}",
        frames.available()
    ));
}
