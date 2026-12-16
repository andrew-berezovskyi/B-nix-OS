use bnix_lifecycle::{ExitStatus, INIT, Pid};

use super::{
    native_scheduler::{
        Task,
        processes::{Event, Processes},
    },
    *,
};

const DATA: u64 = 0x0060_0000;
const NEGATIVES_DONE: u64 = DATA + 16;
const RELEASE: u64 = DATA + 24;
const CAPACITY: usize = 3;

global_asm!(
    include_str!("spawn_args_test.S"),
    data = const DATA,
    spawn = const SPAWN,
    wait = const WAIT,
    bad_address = const BAD_ADDRESS,
    bad_argument = const BAD_ARGUMENT,
);

unsafe extern "C" {
    static bnix_spawn_args_start: u8;
    static bnix_spawn_args_end: u8;
}

fn task<'kernel>(
    tables: &'kernel Tables,
    frames: &mut FrameAllocator<'_>,
    role: u8,
) -> Task<'kernel> {
    // SAFETY: These labels delimit one immutable executable test payload.
    let code = unsafe {
        payload(
            addr_of!(bnix_spawn_args_start),
            addr_of!(bnix_spawn_args_end),
        )
    };
    let space = load(tables, frames, code, |space, frames| {
        space.map(DATA, RW, frames)?;
        space.copy_to_user(DATA, &[role])
    })
    .unwrap();
    Task::new(space, CODE, STACK_TOP)
}

fn read_flag(processes: &Processes<'_, CAPACITY>, parent: Pid) -> bool {
    let mut flag = [0_u8; 1];
    processes
        .space(parent)
        .unwrap()
        .copy_from_user(NEGATIVES_DONE, &mut flag)
        .unwrap();
    flag[0] == 1
}

pub(crate) fn run(
    tables: &Tables,
    frames: &mut FrameAllocator<'_>,
    archive: &bnix_initramfs::Archive<'_>,
) {
    let baseline = frames.available();
    let mut processes = Processes::<CAPACITY>::new(task(tables, frames, 0));
    let parent = processes
        .spawn(INIT, task(tables, frames, 1), frames)
        .unwrap();
    let parent_root = processes.space(parent).unwrap().root();
    let supervisor_root = processes.space(INIT).unwrap().root();
    let before_admission = frames.available();
    let timer = arch::timer::PreemptionTimer::unmask();
    let mut validated = false;
    let mut created = false;
    let mut child_exited = false;
    let mut parent_exited = false;
    for _ in 0..128 {
        match processes
            .step_with_archive(frames, tables, archive)
            .unwrap()
        {
            Event::Preempted(id) if id == parent && !validated && read_flag(&processes, parent) => {
                assert_eq!(
                    frames.available(),
                    before_admission,
                    "bad arguments allocated frames"
                );
                processes
                    .space_mut(parent)
                    .unwrap()
                    .copy_to_user(RELEASE, &[1])
                    .unwrap();
                validated = true;
            }
            Event::SpawnReturned(id, result) => {
                assert!(validated && !created);
                assert_eq!(id, parent);
                assert_eq!(result, 3, "rejected argv must not consume a PID");
                let child_root = processes.space(Pid::new(3).unwrap()).unwrap().root();
                assert!(![parent_root, supervisor_root].contains(&child_root));
                created = true;
            }
            Event::Terminal(id, note) if id == parent => {
                assert!(child_exited);
                assert_eq!(note.parent, INIT);
                assert_eq!(
                    processes.reap(INIT, parent),
                    Ok(Some(ExitStatus::Exited(0)))
                );
                parent_exited = true;
                break;
            }
            Event::Terminal(id, note) => {
                assert_eq!(id.get(), 3);
                assert_eq!(note.parent, parent);
                assert!(processes.space(id).is_none());
                child_exited = true;
            }
            Event::Preempted(_) | Event::WaitParked(_, _) | Event::WaitResolved(_) => (),
            other => panic!("unexpected event during argv spawn: {other:?}"),
        }
    }
    assert!(validated && created && child_exited && parent_exited);
    drop(timer);
    processes.shutdown(frames);
    assert_eq!(frames.available(), baseline);
    arch::serial::line(format_args!(
        "BNIX_SPAWN_ARGS_OK children=1 argc=3 status=0 pid=3 pointers=3 limits=3 nul=1 frames={baseline} restored={}",
        frames.available()
    ));
}
