//! Scheduler-owned live roots and parent-owned terminal records.

use bnix_lifecycle::{
    Credentials, Error as LifecycleError, ExitNotification, ExitStatus, INIT, Pid, ProcessTable,
};

use super::*;
use crate::process::{
    Blocking, native_files,
    scheduler::ownership::{Disposition, Error as OwnershipError, Run, Wake},
    wait_queue::{Condition, Event as WaitEvent, WaitQueue},
};

#[cfg(feature = "vm-test")]
use crate::process::scheduler::ownership::Owners;

pub(in crate::process) const WAIT_NO_CHILD: i64 = -10;
pub(in crate::process) const WAIT_FAULT_TAG: i64 = 1_i64 << 60;
const WAIT_INVALID_RETURN_TAG: i64 = 2_i64 << 60;
// This table has exactly one logical scheduling owner. The actual hardware
// BSP is checked on every dispatch; AP task placement remains disabled.
const BSP_QUEUE: usize = crate::arch::mp::BSP_QUEUE;
const BSP_AFFINITY: u64 = 1;
#[cfg(not(feature = "vm-test"))]
const OWNER_QUEUES: usize = crate::boot::mp::MAX_CPUS;

// Keep the existing single allocation and its calibrated 16 KiB heap class.
#[cfg(not(feature = "vm-test"))]
const _: () = {
    let bytes = core::mem::size_of::<Processes<'static, 8>>();
    assert!(bytes > 8192 && bytes <= 16384);
};
// The boot supervisor and its explicitly allowlisted shell role retain the
// existing fixed identities. A pathname or caller-provided uid cannot select
// a credential: only trusted admission here may assign one.
const BOOT_INIT_CREDENTIALS: Credentials = Credentials {
    uid: 1000,
    gid: 1000,
};
#[cfg(not(feature = "vm-test"))]
const BOOT_SHELL_CREDENTIALS: Credentials = Credentials {
    uid: 1001,
    gid: 2002,
};

#[cfg(not(feature = "vm-test"))]
const TRACE_NATIVE_SLEEP: bool = match option_env!("BNIX_NATIVE_SLEEP_TRACE") {
    Some(value) => matches!(value.as_bytes(), [b'1']),
    None => false,
};

#[cfg(not(feature = "vm-test"))]
const TRACE_SLEEP_CANCEL: bool = match option_env!("BNIX_NATIVE_SLEEP_CANCEL_TRACE") {
    Some(value) => matches!(value.as_bytes(), [b'1']),
    None => false,
};

#[cfg(not(feature = "vm-test"))]
const TRACE_NATIVE_YIELD: bool = match option_env!("BNIX_NATIVE_YIELD_TRACE") {
    Some(value) => matches!(value.as_bytes(), [b'1']),
    None => false,
};

#[cfg(not(feature = "vm-test"))]
mod completion_inbox;
#[cfg(not(feature = "vm-test"))]
mod console;
#[cfg(not(feature = "vm-test"))]
mod direct_map;
#[cfg(not(feature = "vm-test"))]
static NATIVE_MAPS: direct_map::DirectMap<OWNER_QUEUES> = direct_map::DirectMap::new();
#[cfg(not(feature = "vm-test"))]
mod execution;
mod ipc;
#[cfg(not(feature = "vm-test"))]
mod root_ledger;
#[cfg(not(feature = "vm-test"))]
mod root_registry;
#[cfg(not(feature = "vm-test"))]
mod runnable_owner;
#[cfg(not(feature = "vm-test"))]
mod shutdown;
#[cfg(feature = "vm-test")]
pub(in crate::process) use crate::process::ipc_slot::{
    IPC_ACCESS, IPC_BROKEN, IPC_FULL, IPC_SHORT,
};
#[cfg(not(feature = "vm-test"))]
use root_ledger::{Admission, Error as ReservationError, Reservation};
#[cfg(not(feature = "vm-test"))]
use root_registry::RootRegistry;
#[cfg(not(feature = "vm-test"))]
use runnable_owner::{AdmissionError, RunnableOwner};

#[cfg(not(feature = "vm-test"))]
enum SpawnAdmissionError {
    Lifecycle(LifecycleError),
    Owner(AdmissionError),
}

#[cfg(not(feature = "vm-test"))]
impl SpawnAdmissionError {
    fn result(self) -> i64 {
        match self {
            Self::Lifecycle(LifecycleError::Full | LifecycleError::IdExhausted)
            // A previously dispatched parent may return across the close.
            // Only the exact shutdown refusal is retryable; an unavailable
            // live route remains an invariant failure below.
            | Self::Owner(AdmissionError::Closed(OwnershipError::CpuUnavailable))
            | Self::Owner(AdmissionError::Owner(
                OwnershipError::TableFull
                | OwnershipError::QueueFull
                | OwnershipError::GenerationExhausted,
            )) => -11, // EAGAIN
            Self::Lifecycle(error) => panic!("active parent disappeared during spawn: {error:?}"),
            Self::Owner(error) => panic!("active parent lost ready admission: {error:?}"),
        }
    }
}

/// An owned completion carries no borrow of a task, service or queue.
/// Native execution produces one only after verified return on the BSP.
#[cfg(not(feature = "vm-test"))]
#[must_use]
struct Completion {
    accepted: runnable_owner::AcceptedReturn,
    receipt: root_ledger::Withdrawn<RootIdentity, crate::arch::mp::NativeCpuSlot>,
    result: Result<Slice, Error>,
}

/// A reducer may see a native result only after consuming the exact return
/// receipt. The VM scheduler already holds its local grant and slot.
#[must_use]
struct ReturnedSlice {
    run: Run,
    index: usize,
    result: Result<Slice, Error>,
}

// Check the real handoff, including every blocked syscall payload and the
// error path. Execution leases remain CPU-local.
#[cfg(not(feature = "vm-test"))]
const _: fn() = || {
    fn owned<T: Send + 'static>() {}
    owned::<Completion>();
};

mod service_slots;

struct Live<'kernel> {
    id: Pid,
    task: Task<'kernel>,
}

pub(in crate::process) struct Processes<'kernel, const N: usize> {
    live: [Option<Live<'kernel>>; N],
    // Only the BSP service reducer borrows descriptors. An execution-slot
    // loan cannot carry them, even transiently during root assignment.
    archive_files: service_slots::ServiceSlots<Pid, native_files::Files<'kernel>, N>,
    identities: ProcessTable<N>,
    #[cfg(feature = "vm-test")]
    owners: Owners<N, 1, N>,
    #[cfg(not(feature = "vm-test"))]
    owners: RunnableOwner<N, OWNER_QUEUES, N>,
    #[cfg(not(feature = "vm-test"))]
    completions: completion_inbox::Inbox<Completion, OWNER_QUEUES>,
    waiting: WaitQueue<N, Wake>,
    #[cfg(not(feature = "vm-test"))]
    console: console::Console,
    mailbox: Option<ipc::Mailbox>,
    #[cfg(not(feature = "vm-test"))]
    root_ledger: RootRegistry<RootIdentity, crate::arch::mp::NativeCpuSlot, N>,
    #[cfg(not(feature = "vm-test"))]
    spawned: u64,
    #[cfg(not(feature = "vm-test"))]
    reaped: u64,
}

#[derive(Debug)]
pub(in crate::process) enum Event {
    #[cfg(feature = "vm-test")]
    Preempted(Pid),
    Terminal(Pid, ExitNotification),
    WaitParked(Pid, Pid),
    WaitResolved(Pid),
    IpcParked(Pid),
    IpcResolved(Pid, i64),
    #[cfg(not(feature = "vm-test"))]
    InitTerminal(Outcome),
    #[cfg(not(feature = "vm-test"))]
    ConsoleParked(Pid),
    #[cfg(not(feature = "vm-test"))]
    SleepParked(Pid, u64, u64),
    SpawnReturned(Pid, i64),
    #[cfg(feature = "vm-test")]
    FileReturned,
}

impl<'kernel, const N: usize> Processes<'kernel, N> {
    pub(in crate::process) fn new(init: Task<'kernel>) -> Self {
        let mut live = [const { None }; N];
        let identities =
            ProcessTable::new(BOOT_INIT_CREDENTIALS).expect("scheduler capacity includes init");
        #[cfg(not(feature = "vm-test"))]
        let (root_ledger, admission) = {
            let ledger = RootRegistry::new();
            let admission = ledger
                .begin_admission(0, Self::root_reservation(&init))
                .expect("initial native root reservation");
            (ledger, admission)
        };
        live[0] = Some(Live {
            id: INIT,
            task: init,
        });
        let mut archive_files = service_slots::ServiceSlots::new();
        assert!(archive_files.attach(0, INIT, native_files::Files::new()));
        #[cfg(not(feature = "vm-test"))]
        root_ledger
            .commit_admission(admission)
            .expect("published initial native root");
        #[cfg(feature = "vm-test")]
        let mut owners = Owners::new().expect("single logical BSP owner");
        #[cfg(not(feature = "vm-test"))]
        let owners = RunnableOwner::from_boot(
            crate::arch::mp::scheduler_routes().expect("confirmed bootstrap route"),
        )
        .expect("bootstrap-only native task placement");
        assert_eq!(
            owners
                .register_balanced(INIT, BSP_AFFINITY)
                .expect("initial ready owner"),
            BSP_QUEUE
        );
        #[cfg(not(feature = "vm-test"))]
        {
            let routes = owners
                .boot_snapshot(INIT)
                .expect("invalid initial scheduler routes");
            crate::arch::serial::line(format_args!(
                "BNIX_SCHED_BOOT_ROUTES bsp_slot={} parked={} parked_mask=0x{:x} eligible={}",
                routes.bsp_slot, routes.parked, routes.parked_mask, routes.eligible
            ));
        }
        Self {
            live,
            archive_files,
            identities,
            owners,
            #[cfg(not(feature = "vm-test"))]
            completions: completion_inbox::Inbox::new(),
            waiting: WaitQueue::new(),
            #[cfg(not(feature = "vm-test"))]
            console: console::Console::default(),
            mailbox: None,
            #[cfg(not(feature = "vm-test"))]
            root_ledger,
            #[cfg(not(feature = "vm-test"))]
            spawned: 0,
            #[cfg(not(feature = "vm-test"))]
            reaped: 0,
        }
    }

    /// Reserve the complete ordinary owner before admitting its initial
    /// task. Keep construction temporaries in this short-lived frame; the
    /// returned one-element allocation will not grow or move during boot.
    #[cfg(not(feature = "vm-test"))]
    #[inline(never)]
    pub(in crate::process) fn try_heap(
        init: Task<'kernel>,
        frames: &mut impl FrameAccess,
    ) -> Result<alloc::vec::Vec<Self>, Error> {
        let mut owner = alloc::vec::Vec::new();
        if owner.try_reserve_exact(1).is_err() {
            init.retire(frames);
            return Err(Error::Control(
                "native scheduler owner heap allocation failed",
            ));
        }
        owner.push(Self::new(init));
        Ok(owner)
    }

    #[cfg(feature = "vm-test")]
    pub(in crate::process) fn spawn(
        &mut self,
        parent: Pid,
        task: Task<'kernel>,
        frames: &mut FrameAllocator<'_>,
    ) -> Result<Pid, LifecycleError> {
        let id = self.register(parent, task, frames, None)?;
        self.register_ready(id);
        Ok(id)
    }

    #[cfg(feature = "vm-test")]
    pub(in crate::process) fn spawn_with_credentials(
        &mut self,
        parent: Pid,
        task: Task<'kernel>,
        frames: &mut FrameAllocator<'_>,
        credentials: Credentials,
    ) -> Result<Pid, LifecycleError> {
        let id = self.register(parent, task, frames, Some(credentials))?;
        self.register_ready(id);
        Ok(id)
    }

    fn register(
        &mut self,
        parent: Pid,
        task: Task<'kernel>,
        frames: &mut impl FrameAccess,
        credentials: Option<Credentials>,
        #[cfg(not(feature = "vm-test"))] admission: Admission<RootIdentity>,
    ) -> Result<Pid, LifecycleError> {
        #[cfg(not(feature = "vm-test"))]
        let index = {
            assert_eq!(admission.reservation(), Self::root_reservation(&task));
            self.root_ledger
                .verify_admission(&admission)
                .expect("exact pending root before native identity publication");
            let index = admission.slot();
            assert!(self.live[index].is_none());
            index
        };
        let admitted = match credentials {
            Some(assigned) => self.identities.spawn_with_credentials(parent, assigned),
            None => self.identities.spawn(parent),
        };
        let id = match admitted {
            Ok(id) => id,
            Err(error) => {
                #[cfg(feature = "vm-test")]
                task.space.destroy(frames);
                #[cfg(not(feature = "vm-test"))]
                self.abort_admission(admission, task, frames);
                return Err(error);
            }
        };
        // The lifecycle table counts every live root plus the zombies. A
        // newly registered identity guarantees room in both live and ready.
        #[cfg(feature = "vm-test")]
        let index = self.live.iter().position(Option::is_none).unwrap();
        assert!(self.live[index].is_none());
        assert!(
            self.archive_files
                .attach(index, id, native_files::Files::new())
        );
        self.live[index] = Some(Live { id, task });
        #[cfg(not(feature = "vm-test"))]
        {
            self.root_ledger
                .commit_admission(admission)
                .expect("published native root reservation");
            self.spawned += 1;
        }
        Ok(id)
    }

    #[cfg(feature = "vm-test")]
    fn register_ready(&mut self, id: Pid) {
        assert_eq!(
            self.owners
                .register_balanced(id, BSP_AFFINITY)
                .expect("registered live process has a ready owner"),
            BSP_QUEUE
        );
    }

    fn finish(&mut self, run: &Run, disposition: Disposition) {
        self.owners
            .finish(run.queue(), run, disposition)
            .expect("exact native dispatch grant");
    }

    fn park(&mut self, run: &Run) -> Wake {
        self.owners
            .park(run.queue(), run)
            .expect("exact native park grant")
    }

    #[cfg(feature = "vm-test")]
    fn validate_wake(&self, grant: &Wake) {
        self.owners
            .validate_wake(BSP_QUEUE, grant)
            .expect("exact blocked native process can wake")
    }

    #[cfg(feature = "vm-test")]
    fn wake(&mut self, grant: &Wake) {
        self.owners
            .wake(BSP_QUEUE, grant)
            .expect("exact blocked native owner")
    }

    #[cfg(feature = "vm-test")]
    pub(in crate::process) fn pending_wait_grant(&self, id: Pid) -> Option<Wake> {
        self.waiting.key_for(id)
    }

    /// A disposable actual wait fixture replays a previously consumed grant
    /// against the same process's newer block. Both owner checks must reject.
    #[cfg(feature = "vm-test")]
    pub(in crate::process) fn replay_wait_grant(
        &mut self,
        grant: &Wake,
    ) -> (Result<(), OwnershipError>, Result<(), OwnershipError>) {
        let preflight = self.owners.validate_wake(BSP_QUEUE, grant);
        let attempt = self.owners.wake(BSP_QUEUE, grant);
        (preflight, attempt)
    }

    pub(in crate::process) fn credentials(&self, id: Pid) -> Result<Credentials, LifecycleError> {
        self.identities.credentials(id)
    }

    pub(in crate::process) fn space(&self, id: Pid) -> Option<&AddressSpace<'kernel>> {
        self.index(id)
            .map(|index| &self.live[index].as_ref().unwrap().task.space)
    }

    #[cfg(feature = "vm-test")]
    pub(in crate::process) fn space_mut(&mut self, id: Pid) -> Option<&mut AddressSpace<'kernel>> {
        let index = self.index(id)?;
        Some(&mut self.live[index].as_mut().unwrap().task.space)
    }

    pub(in crate::process) fn reap(
        &mut self,
        parent: Pid,
        child: Pid,
    ) -> Result<Option<ExitStatus>, LifecycleError> {
        let status = self.identities.reap(parent, child)?;
        #[cfg(not(feature = "vm-test"))]
        if status.is_some() {
            self.reaped += 1;
        }
        Ok(status)
    }

    #[cfg(feature = "vm-test")]
    pub(in crate::process) fn step(
        &mut self,
        frames: &mut FrameAllocator<'_>,
    ) -> Result<Event, Error> {
        self.step_inner(frames, None, None)
    }

    #[cfg(feature = "vm-test")]
    pub(in crate::process) fn step_with_archive(
        &mut self,
        frames: &mut impl FrameAccess,
        tables: &'kernel crate::memory::paging::Tables,
        archive: &bnix_initramfs::Archive<'kernel>,
    ) -> Result<Event, Error> {
        self.step_inner(frames, Some((tables, archive)), None)
    }

    #[cfg(feature = "vm-test")]
    pub(in crate::process) fn step_with_external(
        &mut self,
        frames: &mut FrameAllocator<'_>,
        service: &mut dyn native_files::ExternalService,
    ) -> Result<Event, Error> {
        // The scoped storage fixture admits its own already registered tasks.
        // It has no archive spawn authority.
        self.step_inner(frames, None, Some(service))
    }

    fn dispatch_cpu() -> Result<crate::arch::mp::NativeCpuSlot, Error> {
        #[cfg(not(feature = "vm-test"))]
        let owner = crate::process::idle_native_owner();
        #[cfg(feature = "vm-test")]
        let owner = crate::arch::mp::native_bsp_slot().filter(|_| paging::interrupts_disabled());
        owner.ok_or(Error::Control(
            "native dispatch requires a verified vacant CPU with masked interrupts",
        ))
    }

    /// Queue zero is the only authorized BSP queue, regardless of the
    /// topology ordinal assigned to the verified hardware owner.
    #[cfg(not(feature = "vm-test"))]
    fn next_run(
        owners: &RunnableOwner<N, OWNER_QUEUES, N>,
        cpu: crate::arch::mp::NativeCpuSlot,
    ) -> Result<runnable_owner::BoundRun<crate::arch::mp::NativeCpuSlot>, Error> {
        owners
            .dispatch_local(cpu)
            .map_err(|_| Error::Control("native queue dispatch ownership failed"))?
            .ok_or(Error::Control("process table has no runnable task"))
    }

    #[cfg(feature = "vm-test")]
    fn next_run(&mut self) -> Result<Run, Error> {
        Self::dispatch_cpu()?;
        self.owners
            .dispatch(BSP_QUEUE)
            .map_err(|_| Error::Control("native queue dispatch ownership failed"))?
            .ok_or(Error::Control("process table has no runnable task"))
    }

    #[cfg(feature = "vm-test")]
    fn step_inner(
        &mut self,
        frames: &mut impl FrameAccess,
        images: Option<(
            &'kernel crate::memory::paging::Tables,
            &bnix_initramfs::Archive<'kernel>,
        )>,
        external: Option<&mut dyn native_files::ExternalService>,
    ) -> Result<Event, Error> {
        let run = self.next_run()?;
        let index = self
            .index(run.thread())
            .expect("ready process owns a live root");
        assert!(self.archive_files.owns(index, run.thread()));
        let task = &mut self.live[index].as_mut().unwrap().task;
        let root = paging::root();
        let result = task.run_with_console(false, external.is_some());
        assert_eq!(paging::root(), root);
        assert!(paging::interrupts_disabled());
        self.resolve_slice(
            ReturnedSlice { run, index, result },
            frames,
            images,
            external,
        )
    }

    fn resolve_slice(
        &mut self,
        returned: ReturnedSlice,
        frames: &mut impl FrameAccess,
        images: Option<(
            &'kernel crate::memory::paging::Tables,
            &bnix_initramfs::Archive<'kernel>,
        )>,
        external: Option<&mut dyn native_files::ExternalService>,
    ) -> Result<Event, Error> {
        let ReturnedSlice { run, index, result } = returned;
        let id = run.thread();
        match result {
            #[cfg(feature = "vm-test")]
            Ok(Slice::Preempted) => {
                self.finish(&run, Disposition::Ready);
                Ok(Event::Preempted(id))
            }
            #[cfg(not(feature = "vm-test"))]
            Ok(Slice::Preempted | Slice::Blocked(Blocking::Yield)) => {
                unreachable!("ready returns are published before service reduction")
            }
            #[cfg(not(feature = "vm-test"))]
            Ok(Slice::Blocked(Blocking::NativeSleep { at, deadline })) => {
                self.waiting
                    .validate_block(id)
                    .expect("one wait per live process");
                let grant = self.park(&run);
                self.waiting
                    .block(grant, Condition::Deadline(deadline))
                    .expect("preflight reserved the exact sleep membership");
                Ok(Event::SleepParked(id, at, deadline))
            }
            Ok(Slice::Blocked(Blocking::Wait { child })) => {
                let child = Pid::new(child).expect("syscall validated the child identity");
                Ok(self.wait_for_child(&run, child))
            }
            Ok(Slice::Blocked(Blocking::Send { peer, message })) => {
                self.send_ipc(&run, peer, message)
            }
            Ok(Slice::Blocked(Blocking::Receive { peer, target })) => {
                self.receive_ipc(&run, peer, target)
            }
            #[cfg(not(feature = "vm-test"))]
            Ok(Slice::Blocked(Blocking::Read(request))) => {
                assert!(self.console.may_read(id) && !self.console.waiting());
                let grant = self.park(&run);
                self.console.park(grant, request);
                Ok(Event::ConsoleParked(id))
            }
            Ok(Slice::Blocked(Blocking::Spawn(path))) => {
                let result = match images {
                    Some((tables, archive)) => {
                        self.spawn_from_archive(&run, tables, archive, &path, frames)
                    }
                    None => super::super::NOT_IMPLEMENTED,
                };
                // Ordinary successful spawn already consumed its pending
                // pair after actual child admission. Failure still completes
                // the existing single parent Run. VM retains its old order.
                #[cfg(not(feature = "vm-test"))]
                if result <= 0 {
                    self.set_parked_result(id, result);
                    self.finish(&run, Disposition::Ready);
                }
                #[cfg(feature = "vm-test")]
                {
                    self.set_parked_result(id, result);
                    self.finish(&run, Disposition::Ready);
                    if result > 0 {
                        self.register_ready(Pid::new(result as u64).unwrap());
                    }
                }
                Ok(Event::SpawnReturned(id, result))
            }
            #[cfg(not(feature = "vm-test"))]
            Ok(Slice::Blocked(Blocking::File(_))) => {
                unreachable!("native file replies are reduced on the originating slot")
            }
            #[cfg(feature = "vm-test")]
            Ok(Slice::Blocked(Blocking::File(request))) => {
                let result = if let Some(service) = external {
                    let credentials = self.credentials(id).expect("dispatched process is live");
                    let live = self.live[index].as_mut().unwrap();
                    service.serve(id, credentials, &mut live.task.space, request)
                } else if let Some((_, archive)) = images {
                    let live = self.live[index].as_mut().unwrap();
                    assert_eq!(live.id, id);
                    let files = self
                        .archive_files
                        .get(index, id)
                        .expect("live archive descriptor owner");
                    native_files::serve(files, &mut live.task.space, archive, request)
                } else {
                    super::super::NOT_IMPLEMENTED
                };
                self.set_parked_result(id, result);
                self.finish(&run, Disposition::Ready);
                Ok(Event::FileReturned)
            }
            Ok(Slice::Terminated(outcome)) if id != INIT => {
                let exit_status = lifecycle_status(&outcome);
                self.finish(&run, Disposition::Retired);
                if let Some(service) = external {
                    service.retire(id)?;
                }
                #[cfg(feature = "vm-test")]
                {
                    self.close_archive(index, id);
                    self.live[index].take().unwrap().task.space.destroy(frames);
                }
                #[cfg(not(feature = "vm-test"))]
                self.retire_task(index, id, frames);
                let notification = self
                    .identities
                    .exit(id, exit_status)
                    .expect("one terminal result for a live child");
                self.wake_parent(id, notification.parent);
                #[cfg(not(feature = "vm-test"))]
                self.console.retire(id);
                self.retire_ipc(id)?;
                Ok(Event::Terminal(id, notification))
            }
            #[cfg(not(feature = "vm-test"))]
            Ok(Slice::Terminated(outcome)) => {
                self.finish(&run, Disposition::Retired);
                if let Some(service) = external {
                    service.retire(INIT)?;
                }
                self.retire_task(index, INIT, frames);
                self.identities
                    .retire_init(lifecycle_status(&outcome))
                    .expect("one terminal result for the initial supervisor");
                // This owner will end immediately. The shutdown path cancels
                // any remaining mailbox and wait authority before reclaiming
                // children; there is no peer that should be resumed here.
                Ok(Event::InitTerminal(outcome))
            }
            #[cfg(feature = "vm-test")]
            // The disposable fixture rejects unsupported blocking and init shutdown.
            // The explicit owner retains cleanup responsibility on rejection.
            Ok(Slice::Terminated(_)) | Ok(Slice::Blocked(_)) => {
                self.finish(&run, Disposition::Retired);
                Err(Error::Control(
                    "unexpected continuation outcome for this process table",
                ))
            }
            Err(error) => {
                self.finish(&run, Disposition::Retired);
                Err(error)
            }
        }
    }

    #[cfg(not(feature = "vm-test"))]
    fn preflight_child(&self, run: &Run) -> Result<Pid, SpawnAdmissionError> {
        let child = self
            .identities
            .preflight_spawn(run.thread())
            .map_err(SpawnAdmissionError::Lifecycle)?;
        self.owners
            .validate_child_after_return(run.queue(), run, child, BSP_AFFINITY, BSP_QUEUE)
            .map_err(SpawnAdmissionError::Owner)?;
        Ok(child)
    }

    fn spawn_from_archive(
        &mut self,
        run: &Run,
        tables: &'kernel crate::memory::paging::Tables,
        archive: &bnix_initramfs::Archive<'_>,
        request: &crate::process::spawn_input::SpawnInput,
        frames: &mut impl FrameAccess,
    ) -> i64 {
        use crate::process::{BAD_ARGUMENT, elf};

        let parent = run.thread();
        let pathname = request.path();
        // The initial production image exposes a single boot supervisor
        // capability. Fixture profiles exercise general bounded admission.
        #[cfg(not(feature = "vm-test"))]
        if parent != INIT || pathname != "/bin/shell" {
            return -13; // EACCES
        }
        let Some(image) = archive.file(pathname) else {
            return -2; // ENOENT
        };
        let arguments = request.arguments();
        #[cfg(not(feature = "vm-test"))]
        let interactive = arguments.as_slice() == [b"/bin/shell".as_slice(), b"--interactive"];
        #[cfg(not(feature = "vm-test"))]
        if interactive && self.console.has_owner() {
            return -16; // EBUSY
        }
        #[cfg(not(feature = "vm-test"))]
        let predicted = match self.preflight_child(run) {
            Ok(child) => child,
            Err(error) => return error.result(),
        };
        // Both preflights are read-only. Refuse before allocating a root,
        // reserving a live slot or publishing a PID. Keep this admission
        // through ELF cleanup and every provisional child rollback below.
        #[cfg(not(feature = "vm-test"))]
        let Some(_edit) = NATIVE_MAPS.try_spawn() else {
            return -11; // EAGAIN, like transient child admission refusal
        };
        let task = match elf::load(tables, frames, image, arguments.as_slice(), &[]) {
            Ok(loaded) => loaded.into_native_task(),
            Err(elf::LoadError::Format(_)) => return -8, // ENOEXEC
            Err(elf::LoadError::Arguments) => return BAD_ARGUMENT,
            Err(elf::LoadError::Memory(Error::OutOfFrames)) => return -12, // ENOMEM
            Err(elf::LoadError::Memory(other)) => panic!("archive spawn memory: {other:?}"),
        };
        // Allocation publishes no PID. Claim the exact local resource before
        // the second admission preflight; late refusal closes its charge only
        // after the actual provisional Task has been reclaimed.
        #[cfg(not(feature = "vm-test"))]
        let admission = {
            let reservation = Self::root_reservation(&task);
            let Some(index) = self.live.iter().position(Option::is_none) else {
                self.root_ledger
                    .validate_unpublished(reservation)
                    .expect("distinct provisional root before capacity rollback");
                task.retire(frames);
                return -11;
            };
            match self.root_ledger.begin_admission(index, reservation) {
                Ok(admission) => admission,
                Err(error) => {
                    // Overflow follows successful exact uniqueness checks. A
                    // conflicting owner remains a fail-closed invariant error.
                    if error == ReservationError::Overflow {
                        task.retire(frames);
                    }
                    panic!("native root reservation accounting: {error:?}");
                }
            }
        };
        #[cfg(not(feature = "vm-test"))]
        match self.preflight_child(run) {
            Ok(child) if child == predicted => {}
            Ok(_) => {
                self.abort_admission(admission, task, frames);
                panic!("native child identity changed during exclusive admission");
            }
            Err(error) => {
                self.abort_admission(admission, task, frames);
                return error.result();
            }
        }
        #[cfg(not(feature = "vm-test"))]
        let child_grant = match self.owners.reserve_child_after_return(
            run.queue(),
            run,
            predicted,
            BSP_AFFINITY,
            BSP_QUEUE,
        ) {
            Ok(grant) => grant,
            Err(error) => {
                self.abort_admission(admission, task, frames);
                return SpawnAdmissionError::Owner(error).result();
            }
        };
        // Registration remains canonical and rejects a failed admission by
        // destroying all provisional mappings. Its pending runnable grant is
        // unpublished until the exact root and lifecycle record are live.
        #[cfg(not(feature = "vm-test"))]
        let credentials = Some(BOOT_SHELL_CREDENTIALS);
        #[cfg(feature = "vm-test")]
        let credentials = None;
        match self.register(
            parent,
            task,
            frames,
            credentials,
            #[cfg(not(feature = "vm-test"))]
            admission,
        ) {
            Ok(pid) => {
                #[cfg(not(feature = "vm-test"))]
                assert_eq!(pid, predicted, "preflighted native child identity");
                #[cfg(not(feature = "vm-test"))]
                if interactive {
                    self.console.grant(pid);
                    self.authorize_ipc(INIT, pid);
                }
                let result = i64::try_from(pid.get()).expect("bounded boot lifetime PID");
                #[cfg(not(feature = "vm-test"))]
                {
                    let child_index = self.index(pid).expect("admitted native child");
                    self.verify_live_root(child_index);
                    self.set_parked_result(parent, result);
                    self.owners
                        .commit_child_after_return(run.queue(), run, child_grant)
                        .expect("exact reserved native child publication");
                }
                result
            }
            Err(error) => {
                #[cfg(not(feature = "vm-test"))]
                self.owners
                    .cancel_child(run.queue(), run, child_grant)
                    .expect("cancel exact unpublished child after root rollback");
                match error {
                    LifecycleError::Full | LifecycleError::IdExhausted => -11,
                    other => panic!("active parent disappeared during spawn: {other:?}"),
                }
            }
        }
    }

    fn wait_for_child(&mut self, run: &Run, child: Pid) -> Event {
        let parent = run.thread();
        let result = match self.reap(parent, child) {
            Ok(Some(status)) => encode_wait_status(status),
            Ok(None) => {
                // The lifecycle check and wait registration run under the
                // same IRQ-masked owner, so a child cannot exit between them.
                self.waiting
                    .validate_block(parent)
                    .expect("one wait per live process");
                let grant = self.park(run);
                // The same owner is exclusive between preflight and record;
                // no condition change can intervene while parking the Run.
                self.waiting
                    .block(grant, Condition::Event(WaitEvent::ChildExited(child)))
                    .expect("preflight reserved the exact wait membership");
                return Event::WaitParked(parent, child);
            }
            Err(LifecycleError::NotChild | LifecycleError::Missing) => WAIT_NO_CHILD,
            Err(other) => panic!("active wait lost its parent: {other:?}"),
        };
        self.set_parked_result(parent, result);
        self.finish(run, Disposition::Ready);
        Event::WaitResolved(parent)
    }

    fn wake_parent(&mut self, child: Pid, parent: Pid) {
        #[cfg(feature = "vm-test")]
        let Some(grant) = self
            .waiting
            .notify_with(WaitEvent::ChildExited(child), |grant| {
                if grant.thread() != parent {
                    return Err(OwnershipError::NotOwner);
                }
                self.owners.wake(BSP_QUEUE, &grant)
            })
            .expect("ready slot for blocked parent")
        else {
            return;
        };
        #[cfg(not(feature = "vm-test"))]
        let Some((grant, claim)) = self
            .waiting
            .notify_claim_with(WaitEvent::ChildExited(child), |grant| {
                if grant.thread() != parent {
                    return Err(OwnershipError::NotOwner);
                }
                self.owners.reserve_condition(&grant)
            })
            .expect("reserved ready slot for blocked parent")
        else {
            return;
        };
        let parent = grant.thread();
        #[cfg(not(feature = "vm-test"))]
        {
            let index = self
                .index(parent)
                .expect("blocked native parent owns a live root");
            self.verify_live_root(index);
        }
        let status = self
            .reap(parent, child)
            .expect("wake carries an authorized child")
            .expect("terminal status published before wake");
        // The ordinary parent remains reserved and undispatchable until its
        // actual authorized terminal result is installed. VM retains its
        // existing serialized wake/reap/result order.
        self.set_parked_result(parent, encode_wait_status(status));
        #[cfg(not(feature = "vm-test"))]
        self.owners
            .commit_condition(claim)
            .expect("publish exact reserved parent wait result");
    }

    fn set_parked_result(&mut self, parent: Pid, result: i64) {
        let index = self
            .index(parent)
            .expect("wait reply belongs to a live parent");
        #[cfg(not(feature = "vm-test"))]
        self.verify_live_root(index);
        self.live[index]
            .as_mut()
            .unwrap()
            .task
            .set_syscall_result(result);
    }

    #[cfg(not(feature = "vm-test"))]
    fn abort_admission(
        &self,
        admission: Admission<RootIdentity>,
        task: Task<'kernel>,
        frames: &mut impl FrameAccess,
    ) {
        let reservation = Self::root_reservation(&task);
        assert_eq!(admission.reservation(), reservation);
        self.root_ledger
            .verify_admission(&admission)
            .expect("exact pending native root");
        let retained = task.retire_retaining_root(frames);
        assert_eq!(retained.accounted_frames(), reservation.frames);
        self.root_ledger
            .abort_admission(admission)
            .expect("withdraw exact provisional reservation before root release");
        assert_eq!(retained.release(frames), reservation.frames);
    }

    #[cfg(not(feature = "vm-test"))]
    fn root_reservation(task: &Task<'kernel>) -> Reservation<RootIdentity> {
        Self::mapping_reservation(&task.space, &task.continuation.binding)
    }

    #[cfg(not(feature = "vm-test"))]
    fn mapping_reservation(
        space: &AddressSpace<'kernel>,
        binding: &super::MappingBinding,
    ) -> Reservation<RootIdentity> {
        binding
            .verify(space)
            .expect("exact native reservation lifetime");
        let count = binding.admitted_frames;
        assert_eq!(
            space.owned_frame_count(),
            count,
            "static native root reservation changed"
        );
        Reservation::new(space.identity(), space.root(), count)
    }

    #[cfg(not(feature = "vm-test"))]
    fn verify_live_root(&self, index: usize) {
        let task = &self.live[index]
            .as_ref()
            .expect("live root reservation slot")
            .task;
        self.root_ledger
            .verify(index, Self::root_reservation(task))
            .expect("registered native root lifetime");
    }

    #[cfg(feature = "vm-test")]
    fn close_archive(&mut self, index: usize, id: Pid) {
        assert!(self.archive_files.retire(index, id));
    }

    #[cfg(not(feature = "vm-test"))]
    fn retire_task(&mut self, index: usize, id: Pid, frames: &mut impl FrameAccess) {
        execution::retire_task(
            &mut self.live[index],
            index,
            id,
            &self.root_ledger,
            &mut self.archive_files,
            frames,
        );
    }

    /// Revoke the inactive owner and every pending condition before freeing
    /// any root. Only the exclusive, IRQ-masked BSP may abandon an owner.
    /// External descriptor ownership must also be removed before returning
    /// frames. On rejection the caller must fail closed and keep the roots.
    fn drain_live(
        &mut self,
        #[cfg(not(feature = "vm-test"))] permit: &shutdown::Permit<
            '_,
            crate::arch::mp::NativeCpuSlot,
        >,
        frames: &mut impl FrameAccess,
        #[cfg(not(feature = "vm-test"))] external: Option<&mut dyn native_files::ExternalService>,
    ) -> Result<(), Error> {
        #[cfg(feature = "vm-test")]
        if crate::arch::mp::native_bsp_slot().is_none() || !paging::interrupts_disabled() {
            return Err(Error::Control(
                "native shutdown requires the verified masked BSP",
            ));
        }
        #[cfg(not(feature = "vm-test"))]
        {
            let cpu = permit.cpu;
            self.root_ledger
                .verify_shutdown(&self.live, |entry| {
                    entry.task.space.require_dispatch_idle(cpu).ok()?;
                    Some(Self::root_reservation(&entry.task))
                })
                .map_err(|_| Error::Control("native shutdown requires exact inactive roots"))?;
        }
        if !self.archive_files.matches(&self.live, |entry| entry.id) {
            return Err(Error::Control("archive owner mismatch before shutdown"));
        }
        self.owners
            .revoke_inactive(BSP_QUEUE)
            .map_err(|_| Error::Control("native shutdown has outstanding execution authority"))?;
        self.waiting = WaitQueue::new();
        self.mailbox = None;
        #[cfg(not(feature = "vm-test"))]
        self.console.revoke();
        #[cfg(not(feature = "vm-test"))]
        if let Some(service) = external {
            permit.retire_services(&self.live, |entry| service.retire(entry.id))?;
        }
        // Do not move the large table onto the supervisor stack or publish
        // fabricated terminal records for abandoned, inactive tasks.
        #[cfg(feature = "vm-test")]
        for index in 0..N {
            if let Some(task) = self.live[index].take() {
                self.close_archive(index, task.id);
                task.task.space.destroy(frames);
            }
        }
        #[cfg(not(feature = "vm-test"))]
        for index in 0..N {
            if let Some(entry) = &self.live[index] {
                self.retire_task(index, entry.id, frames);
            }
        }
        #[cfg(not(feature = "vm-test"))]
        if !self.root_ledger.is_empty() {
            return Err(Error::Control(
                "native root reservation accounting remained after shutdown",
            ));
        }
        if !self.archive_files.is_empty() {
            return Err(Error::Control("archive owner remained after shutdown"));
        }
        Ok(())
    }

    /// Shutdown the disposable fixture after its last reap. This does not
    /// publish a terminal status for init.
    #[cfg(feature = "vm-test")]
    pub(in crate::process) fn shutdown(mut self, frames: &mut FrameAllocator<'_>) {
        self.drain_live(frames).expect("inactive fixture shutdown");
    }

    fn index(&self, id: Pid) -> Option<usize> {
        // Service rows span the exact lifetime of live records, not zombies.
        // Resolve only the requested IPC, wait or address-space participant.
        let index = self.archive_files.index_of(id)?;
        assert_eq!(self.live[index].as_ref().map(|entry| entry.id), Some(id));
        Some(index)
    }
}

fn lifecycle_status(outcome: &Outcome) -> ExitStatus {
    match outcome {
        Outcome::Exited(status) => ExitStatus::Exited(*status),
        Outcome::Fault { vector, code, .. } => ExitStatus::Fault {
            vector: u8::try_from(*vector).expect("hardware exception vector fits u8"),
            error: *code,
        },
        Outcome::InvalidReturn => ExitStatus::InvalidReturn,
    }
}

fn encode_wait_status(status: ExitStatus) -> i64 {
    match status {
        ExitStatus::Exited(code) => i64::from(code),
        ExitStatus::Fault { vector, error } => {
            let code = u32::try_from(error).expect("x86 hardware error code fits 32 bits");
            WAIT_FAULT_TAG | (i64::from(vector) << 32) | i64::from(code)
        }
        ExitStatus::InvalidReturn => WAIT_INVALID_RETURN_TAG,
    }
}

#[cfg(not(feature = "vm-test"))]
pub(in crate::process) struct BootReport {
    pub(in crate::process) outcome: Outcome,
    pub(in crate::process) preemptions: u64,
    pub(in crate::process) parked_waits: u64,
    pub(in crate::process) spawned: u64,
    pub(in crate::process) reaped: u64,
    pub(in crate::process) console_reads: u64,
    pub(in crate::process) console_bytes: u64,
    pub(in crate::process) console_idle_ticks: u64,
}

#[cfg(not(feature = "vm-test"))]
impl<'kernel, const N: usize> Processes<'kernel, N> {
    fn shutdown_failed(outcome: &Result<Outcome, Error>, cleanup: Error) -> ! {
        // A failed authority release must not make retained roots or
        // external handles available to a new owner. Preserve both the
        // original scheduler outcome and cleanup failure for diagnosis.
        panic!("native scheduler shutdown after {outcome:?}: {cleanup:?}");
    }

    pub(in crate::process) fn run_boot(
        mut owner: alloc::vec::Vec<Self>,
        tables: &'kernel crate::memory::paging::Tables,
        frames: &mut impl FrameAccess,
        archive: &bnix_initramfs::Archive<'kernel>,
        mut external: Option<&mut dyn native_files::ExternalService>,
    ) -> (alloc::vec::Vec<Self>, Result<BootReport, Error>) {
        // Own the existing stable single-element allocation. A mutable loan
        // of the whole process table never spans the native continuation.
        assert_eq!(owner.len(), 1);
        assert!(owner[0].index(INIT).is_some());
        let timer = PreemptionTimer::unmask();
        let mut preemptions = 0;
        let mut parked_waits = 0;
        let mut sleep_parked = 0_u64;
        let mut sleep_woke = 0_u64;
        let mut sleep_idle_ticks = 0;
        let mut trace_yield_successor = false;
        let outcome = 'schedule: loop {
            let selected_record;
            let lifecycle;
            let (lease, pending, ready_owner, descriptors, roots, selected_index) = {
                let Self {
                    owners,
                    waiting,
                    console,
                    archive_files: files,
                    identities,
                    live,
                    root_ledger,
                    completions,
                    ..
                } = &mut owner[0];
                let owners = &*owners;
                let now = timer.ticks();
                loop {
                    match waiting.expire_claim_with(now, |grant| owners.reserve_condition(&grant)) {
                        Ok(Some((grant, claim))) => {
                            // Sleep already saved its result on entry. Publish it
                            // only after consuming the matching deadline.
                            owners
                                .commit_condition(claim)
                                .expect("reserved native deadline publication");
                            sleep_woke += 1;
                            if TRACE_NATIVE_SLEEP {
                                crate::arch::serial::line(format_args!(
                                    "BNIX_BOOT_SLEEP_WAKE pid={} at={now}",
                                    grant.thread().get()
                                ));
                            }
                        }
                        Ok(None) => break,
                        Err(_) => {
                            break 'schedule Err(Error::Control(
                                "native deadline wake ownership failed",
                            ));
                        }
                    }
                }
                if let Some(pid) = console.ready_reader() {
                    let index = files
                        .index_of(pid)
                        .expect("blocked reader owns an archive row");
                    let entry = live[index]
                        .as_mut()
                        .expect("blocked reader owns a live process");
                    console.deliver(index, entry, root_ledger, owners);
                }
                if owners.is_empty(BSP_QUEUE).expect("logical BSP ready queue")
                    && (console.waiting() || waiting.has_deadline())
                {
                    let before = timer.ticks();
                    let after = timer.idle_until_tick();
                    let elapsed = after - before;
                    if console.waiting() {
                        console.record_idle(elapsed);
                    }
                    if waiting.has_deadline() {
                        sleep_idle_ticks += elapsed;
                    }
                    continue;
                }
                // No grant, root pin, inbox row or queue lock exists yet.
                // A concurrent ELF editor must leave the ready FIFO intact.
                // Only this BSP dispatcher owns the boot timer wake path.
                let cpu = match Self::dispatch_cpu() {
                    Ok(cpu) => cpu,
                    Err(error) => break 'schedule Err(error),
                };
                let permit = match NATIVE_MAPS.try_slice(cpu.index()) {
                    Ok(permit) => permit,
                    Err(direct_map::Refusal::Closed) => {
                        timer.idle_until_tick();
                        continue;
                    }
                    Err(direct_map::Refusal::InvalidSlot | direct_map::Refusal::AlreadyCharged) => {
                        break 'schedule Err(Error::Control(
                            "invalid or occupied native map reader",
                        ));
                    }
                };
                let trace = core::mem::take(&mut trace_yield_successor);
                let run = match Self::next_run(owners, cpu) {
                    Ok(dispatch) => dispatch,
                    Err(error) => break 'schedule Err(error),
                };
                let id = run.thread();
                if TRACE_NATIVE_YIELD && trace {
                    crate::arch::serial::line(format_args!(
                        "BNIX_BOOT_YIELD_DISPATCH pid={}",
                        id.get()
                    ));
                }
                // Never scan peer tasks for dispatch. ExecutionLease::prepare
                // independently verifies the selected live ID before pinning.
                let descriptors = files.select(id).expect("ready process owns an archive row");
                let row = descriptors.witness();
                let index = row.index();
                selected_record = &mut live[index];
                // Keep identity lookup with the BSP. Neither credentials nor a
                // lifecycle reference enter the lease or its completion.
                lifecycle = &*identities;
                let selected = execution::DispatchSlot {
                    record: &mut *selected_record,
                    row,
                    registry: root_ledger,
                    inbox: completions,
                    permit,
                };
                let (lease, pending) = execution::ExecutionLease::prepare(
                    run,
                    selected,
                    console.may_read(id),
                    external.is_some(),
                );
                (lease, pending, owners, descriptors, &*root_ledger, index)
            };
            // The BSP is still the only admitted executor. Its synchronous
            // publication must satisfy this particular reducer witness.
            lease.execute(ready_owner);
            let Ok(returned) = pending.try_reduce(ready_owner) else {
                panic!("missing exact native completion for bootstrap reduction");
            };
            if let Ok(Slice::Preempted | Slice::Blocked(Blocking::Yield)) = &returned.result {
                let run = returned.run;
                let id = run.thread();
                ready_owner
                    .requeue_after_slice(&run)
                    .expect("exact native dispatch grant");
                if matches!(returned.result, Ok(Slice::Preempted)) {
                    preemptions += 1;
                } else if TRACE_NATIVE_YIELD {
                    trace_yield_successor = true;
                    crate::arch::serial::line(format_args!("BNIX_BOOT_YIELD pid={}", id.get()));
                }
                continue;
            }
            // A file reply needs one task and its exact service row. The
            // BSP consumed both the receiver and the inactive root receipt;
            // no mutable scheduler, peer record or leaf guard spans I/O.
            if let Ok(Slice::Blocked(Blocking::File(request))) = returned.result {
                let run = returned.run;
                assert_eq!(selected_index, returned.index);
                let record = selected_record.as_mut().expect("live native file caller");
                assert_eq!(record.id, run.thread());
                let task = &mut record.task;
                roots
                    .verify(selected_index, Self::root_reservation(task))
                    .expect("registered native root lifetime");
                let files = descriptors
                    .for_return(returned.index, run.thread())
                    .expect("exact archive receipt owner");
                // Resolve only after validating the returned physical slot.
                // A mounted service owns the whole request, including refusal
                // and close. Never retry a failed request through the archive.
                let result = if let Some(service) = external.as_deref_mut() {
                    let id = run.thread();
                    let credentials = lifecycle
                        .credentials(id)
                        .expect("dispatched process is live");
                    service.serve(id, credentials, &mut task.space, request)
                } else {
                    native_files::serve(files, &mut task.space, archive, request)
                };
                roots
                    .verify(selected_index, Self::root_reservation(task))
                    .expect("registered native root lifetime");
                task.set_syscall_result(result);
                ready_owner
                    .finish(run.queue(), &run, Disposition::Ready)
                    .expect("exact native dispatch grant");
                continue;
            }
            // The accepted Run stays charged across any timer wait. Never
            // repeat finish, external retirement or detach on contention.
            let retirement = matches!(&returned.result, Ok(Slice::Terminated(_))).then(|| {
                NATIVE_MAPS.terminal_edit(|| {
                    timer.idle_until_tick();
                })
            });
            // Only service and terminal handling need the full scheduler.
            let scheduler = &mut owner[0];
            let images = Some((tables, archive));
            let event = match external.as_mut() {
                Some(service) => {
                    scheduler.resolve_slice(returned, frames, images, Some(&mut **service))
                }
                None => scheduler.resolve_slice(returned, frames, images, None),
            };
            drop(retirement);
            match event {
                Ok(Event::Terminal(id, note)) => {
                    assert!(scheduler.space(id).is_none() && note.parent == INIT);
                }
                Ok(Event::WaitParked(parent, child)) => {
                    assert!(parent == INIT && scheduler.space(child).is_some());
                    parked_waits += 1;
                }
                Ok(Event::WaitResolved(id)) => assert!(scheduler.space(id).is_some()),
                Ok(Event::ConsoleParked(id)) => assert!(scheduler.console.may_read(id)),
                Ok(Event::SleepParked(id, at, deadline)) => {
                    assert!(scheduler.space(id).is_some());
                    sleep_parked += 1;
                    if TRACE_NATIVE_SLEEP {
                        crate::arch::serial::line(format_args!(
                            "BNIX_BOOT_SLEEP_PARK pid={} at={at} deadline={deadline}",
                            id.get()
                        ));
                    }
                }
                Ok(Event::IpcParked(id)) => assert!(scheduler.console.owned_by(id)),
                Ok(Event::IpcResolved(id, status)) => {
                    assert!(scheduler.space(id).is_some());
                    assert!(status <= crate::process::IPC_LIMIT as i64);
                }
                Ok(Event::SpawnReturned(parent, result)) => {
                    if result > 0 {
                        assert_eq!(parent, INIT);
                        assert!(scheduler.space(Pid::new(result as u64).unwrap()).is_some());
                    }
                }
                Ok(Event::InitTerminal(outcome)) => break Ok(outcome),
                Err(error) => break Err(error),
            }
        };
        // Observe only the independent leaves while the BSP still holds
        // the masked timer. On refusal the caller must retain the original
        // allocation: returning a normal scheduler result would drop it.
        let permit = {
            let Self {
                owners,
                completions,
                ..
            } = &owner[0];
            let ready =
                if crate::arch::mp::native_bsp_slot().is_none() || !paging::interrupts_disabled() {
                    Err("native shutdown requires the verified masked BSP")
                } else {
                    shutdown::preflight(
                        owners,
                        completions,
                        &NATIVE_MAPS,
                        BSP_QUEUE,
                        crate::process::idle_native_owner,
                    )
                };
            match ready {
                Ok(proof) => proof,
                Err(message) => Self::shutdown_failed(&outcome, Error::Control(message)),
            }
        };
        // Only now may the init trace, terminal assertions and full drain
        // inspect service rows and live slots. A prior scheduler error is
        // never replaced by a successful cleanup.
        let scheduler = &mut owner[0];
        let outcome = outcome.and_then(|outcome| {
                    if TRACE_SLEEP_CANCEL && let Outcome::Exited(status) = &outcome {
                        let root_retired = scheduler.space(INIT).is_none();
                        let credentials_revoked =
                            scheduler.credentials(INIT) == Err(LifecycleError::AlreadyExited);
                        crate::arch::serial::line(format_args!(
                            "BNIX_BOOT_SLEEP_INIT_TERMINAL status={status} root_retired={} credentials_revoked={} at={}",
                            u8::from(root_retired),
                            u8::from(credentials_revoked),
                            timer.ticks()
                        ));
                    }
                    if scheduler.spawned != scheduler.reaped
                        || !scheduler.identities.shutdown_complete()
                    {
                        return Err(Error::Control(
                            "boot init exited before reaping every child",
                        ));
                    }
                    if !scheduler.completions.is_empty()
                        || !scheduler.owners.is_drained()
                        || scheduler.live.iter().any(Option::is_some)
                        || !scheduler.archive_files.is_empty()
                    {
                        return Err(Error::Control(
                            "boot native ownership remained after terminal reap",
                        ));
                    }
            Ok(outcome)
        });
        drop(timer);
        let (spawned, reaped) = (scheduler.spawned, scheduler.reaped);
        let (console_reads, console_bytes, console_idle_ticks) = scheduler.console.totals();
        let sleep_cancelled = scheduler.waiting.deadline_count() as u64;
        if let Err(cleanup) = scheduler.drain_live(&permit, frames, external) {
            Self::shutdown_failed(&outcome, cleanup);
        }
        if scheduler.waiting.deadline_count() != 0
            || sleep_woke.checked_add(sleep_cancelled) != Some(sleep_parked)
        {
            panic!("native sleep membership cleanup failed after {outcome:?}");
        }
        if TRACE_SLEEP_CANCEL {
            crate::arch::serial::line(format_args!(
                "BNIX_BOOT_SLEEP_CANCEL_OWNER spawned={spawned} reaped={reaped} owners_drained={} roots_live={} deadlines={}",
                u8::from(scheduler.owners.is_drained()),
                scheduler.live.iter().flatten().count(),
                scheduler.waiting.deadline_count()
            ));
        }
        if TRACE_NATIVE_SLEEP && sleep_parked != 0 && (outcome.is_ok() || TRACE_SLEEP_CANCEL) {
            crate::arch::serial::line(format_args!(
                "BNIX_BOOT_SLEEP parked={sleep_parked} woke={sleep_woke} cancelled={sleep_cancelled} idle_ticks={sleep_idle_ticks}"
            ));
        }
        drop(permit);
        let report = outcome.map(|outcome| BootReport {
            outcome,
            preemptions,
            parked_waits,
            spawned,
            reaped,
            console_reads,
            console_bytes,
            console_idle_ticks,
        });
        (owner, report)
    }
}
