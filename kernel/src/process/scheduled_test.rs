use alloc::vec::Vec;

use super::{
    scheduler::{ReadyQueue, ThreadId},
    *,
};

pub(crate) mod deadline;

const THREADS: usize = 16;
const DATA: u64 = 0x0060_0000;

global_asm!(include_str!("scheduled_test.S"), data = const DATA);

unsafe extern "C" {
    static bnix_scheduled_start: u8;
    static bnix_scheduled_end: u8;
}

struct Task<'kernel> {
    space: AddressSpace<'kernel>,
    continuation: user::UserContinuation,
}

pub(crate) fn run(tables: &Tables, frames: &mut FrameAllocator<'_>) {
    let baseline = frames.available();
    let root = paging::root();
    let mut ready = ReadyQueue::<THREADS>::new();
    let mut tasks = Vec::with_capacity(THREADS);
    // SAFETY: Both immutable labels are from the same assembled fixture.
    let code = unsafe { payload(addr_of!(bnix_scheduled_start), addr_of!(bnix_scheduled_end)) };
    for index in 0..THREADS {
        let id = ThreadId::new(index as u64 + 1).unwrap();
        let space = load(tables, frames, code, |space, frames| {
            space.map(DATA, RW, frames)?;
            let value = id.get().to_le_bytes();
            space.copy_to_user(DATA, &value)?;
            space.copy_to_user(DATA + 8, &value)
        })
        .unwrap();
        assert!(
            !tasks
                .iter()
                .flatten()
                .any(|task: &Task<'_>| task.space.root() == space.root())
        );
        tasks.push(Some(Task {
            space,
            continuation: user::UserContinuation::new(CODE, STACK_TOP),
        }));
        ready.enqueue(id).unwrap();
    }

    // Cancel and requeue the last ready entry without disturbing FIFO order.
    let last = ThreadId::new(THREADS as u64).unwrap();
    assert!(ready.remove(last));
    ready.enqueue(last).unwrap();
    let timer = arch::timer::PreemptionTimer::unmask();
    let tick_start = timer.ticks();
    let mut preemptions = [0_u64; THREADS];
    let mut exits = 0;
    let mut faults = 0;
    while let Some(id) = ready.dequeue() {
        let index = id.get() as usize - 1;
        let task = tasks[index].as_mut().unwrap();
        let outcome = run_slice(&task.space, &mut task.continuation).unwrap();
        assert_eq!(paging::root(), root);
        assert!(paging::interrupts_disabled());
        let flags: u64;
        // SAFETY: Read the live supervisor flags on the restored BSP stack.
        unsafe {
            core::arch::asm!("pushfq", "pop {}", out(reg) flags, options(preserves_flags));
        }
        assert_eq!(flags & (1 << 18), 0, "CPL3 AC leaked into the BSP");
        let Some(outcome) = outcome else {
            preemptions[index] += 1;
            ready.enqueue(id).unwrap();
            continue;
        };
        assert!(
            preemptions.iter().all(|&count| count > 0),
            "tasks did not all overlap"
        );
        match outcome {
            Outcome::Exited(status) if index < THREADS - 1 => {
                assert_eq!(u64::from(status), id.get());
                exits += 1;
            }
            Outcome::Fault {
                vector: 6,
                code: 0,
                address: 0,
            } if index == THREADS - 1 => {
                assert!(exits < 15, "no sibling survived the scheduled fault");
                faults += 1;
            }
            other => panic!("scheduled task {id} failed: {other:?}"),
        }
        tasks[index].take().unwrap().space.destroy(frames);
    }
    let ticks = timer.ticks() - tick_start;
    assert_eq!(ticks, preemptions.iter().sum::<u64>());
    drop(timer);
    assert_eq!((exits, faults), (15, 1));
    assert_eq!(frames.available(), baseline);
    arch::serial::line(format_args!(
        "BNIX_SCHEDULER_OK tasks=16 exits={exits} faults={faults} preemptions={} min={} registers=preserved fpu=preserved tls=preserved ac=isolated roots=distinct frames={baseline} restored={}",
        preemptions.iter().sum::<u64>(),
        preemptions.iter().min().unwrap(),
        frames.available()
    ));
}
