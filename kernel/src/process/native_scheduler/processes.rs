//! Scheduler-owned live roots and parent-owned terminal records.

use bnix_lifecycle::{
    Error as LifecycleError, ExitNotification, ExitStatus, INIT, Pid, ProcessTable,
};

use super::*;
use crate::process::{
    Blocking,
    scheduler::ReadyQueue,
    wait_queue::{Condition, Event as WaitEvent, WaitQueue},
};

pub(in crate::process) const WAIT_NO_CHILD: i64 = -10;
pub(in crate::process) const WAIT_FAULT_TAG: i64 = 1_i64 << 60;
const WAIT_INVALID_RETURN_TAG: i64 = 2_i64 << 60;

mod ipc;
pub(in crate::process) use ipc::{IPC_ACCESS, IPC_BROKEN, IPC_FULL, IPC_SHORT};

struct Live<'kernel> {
    id: Pid,
    task: Task<'kernel>,
}

pub(in crate::process) struct Processes<'kernel, const N: usize> {
    live: [Option<Live<'kernel>>; N],
    identities: ProcessTable<N>,
    ready: ReadyQueue<N>,
    waiting: WaitQueue<N>,
    mailbox: Option<ipc::Mailbox>,
}

#[derive(Debug)]
pub(in crate::process) enum Event {
    Preempted(Pid),
    Terminal(Pid, ExitNotification),
    WaitParked(Pid, Pid),
    WaitResolved(Pid),
    IpcParked(Pid),
    IpcResolved(Pid, i64),
    SpawnReturned(Pid, i64),
}

impl<'kernel, const N: usize> Processes<'kernel, N> {
    pub(in crate::process) fn new(init: Task<'kernel>) -> Self {
        let mut live = [const { None }; N];
        let identities = ProcessTable::new().expect("scheduler capacity includes init");
        live[0] = Some(Live {
            id: INIT,
            task: init,
        });
        let mut ready = ReadyQueue::new();
        ready.enqueue(INIT).expect("initial ready slot");
        Self {
            live,
            identities,
            ready,
            waiting: WaitQueue::new(),
            mailbox: None,
        }
    }

    pub(in crate::process) fn spawn(
        &mut self,
        parent: Pid,
        task: Task<'kernel>,
        frames: &mut FrameAllocator<'_>,
    ) -> Result<Pid, LifecycleError> {
        let id = match self.identities.spawn(parent) {
            Ok(id) => id,
            Err(error) => {
                task.space.destroy(frames);
                return Err(error);
            }
        };
        // The lifecycle table counts every live root plus the zombies. A
        // newly registered identity guarantees room in both live and ready.
        *self.live.iter_mut().find(|slot| slot.is_none()).unwrap() = Some(Live { id, task });
        self.ready.enqueue(id).expect("new process ready slot");
        Ok(id)
    }

    pub(in crate::process) fn space(&self, id: Pid) -> Option<&AddressSpace<'kernel>> {
        self.index(id)
            .map(|index| &self.live[index].as_ref().unwrap().task.space)
    }

    pub(in crate::process) fn space_mut(&mut self, id: Pid) -> Option<&mut AddressSpace<'kernel>> {
        let index = self.index(id)?;
        Some(&mut self.live[index].as_mut().unwrap().task.space)
    }

    pub(in crate::process) fn reap(
        &mut self,
        parent: Pid,
        child: Pid,
    ) -> Result<Option<ExitStatus>, LifecycleError> {
        self.identities.reap(parent, child)
    }

    pub(in crate::process) fn step(
        &mut self,
        frames: &mut FrameAllocator<'_>,
    ) -> Result<Event, Error> {
        self.step_inner(frames, None)
    }

    pub(in crate::process) fn step_with_archive(
        &mut self,
        frames: &mut FrameAllocator<'_>,
        tables: &'kernel crate::memory::paging::Tables,
        archive: &bnix_initramfs::Archive<'_>,
    ) -> Result<Event, Error> {
        self.step_inner(frames, Some((tables, archive)))
    }

    fn step_inner(
        &mut self,
        frames: &mut FrameAllocator<'_>,
        images: Option<(
            &'kernel crate::memory::paging::Tables,
            &bnix_initramfs::Archive<'_>,
        )>,
    ) -> Result<Event, Error> {
        let id = self
            .ready
            .dequeue()
            .ok_or(Error::Control("process table has no runnable task"))?;
        let index = self.index(id).expect("ready process owns a live root");
        let task = &mut self.live[index].as_mut().unwrap().task;
        let root = paging::root();
        let result = run_scheduled(&task.space, &mut task.continuation);
        assert_eq!(paging::root(), root);
        assert!(paging::interrupts_disabled());
        match result {
            Ok(Slice::Preempted) => {
                self.ready
                    .enqueue(id)
                    .expect("preempted process ready slot");
                Ok(Event::Preempted(id))
            }
            Ok(Slice::Blocked(Blocking::Wait { child })) => {
                let child = Pid::new(child).expect("syscall validated the child identity");
                Ok(self.wait_for_child(id, child))
            }
            Ok(Slice::Blocked(Blocking::Send { peer, message })) => {
                Ok(self.send_ipc(id, peer, message))
            }
            Ok(Slice::Blocked(Blocking::Receive { peer, target })) => {
                Ok(self.receive_ipc(id, peer, target))
            }
            Ok(Slice::Blocked(Blocking::Spawn(path))) => {
                let result = match images {
                    Some((tables, archive)) => {
                        self.spawn_from_archive(id, tables, archive, &path, frames)
                    }
                    None => super::super::NOT_IMPLEMENTED,
                };
                self.set_parked_result(id, result);
                self.ready
                    .enqueue(id)
                    .expect("ready slot for completed spawn");
                Ok(Event::SpawnReturned(id, result))
            }
            Ok(Slice::Terminated(outcome)) if id != INIT => {
                let exit_status = match outcome {
                    Outcome::Exited(status) => ExitStatus::Exited(status),
                    Outcome::Fault { vector, code, .. } => ExitStatus::Fault {
                        vector: u8::try_from(vector).expect("hardware exception vector fits u8"),
                        error: code,
                    },
                    Outcome::InvalidReturn => ExitStatus::InvalidReturn,
                };
                self.live[index].take().unwrap().task.space.destroy(frames);
                let notification = self
                    .identities
                    .exit(id, exit_status)
                    .expect("one terminal result for a live child");
                self.wake_parent(id, notification.parent);
                self.retire_ipc(id);
                Ok(Event::Terminal(id, notification))
            }
            // This checkpoint implements child waits but has no sleep or init shutdown.
            // The explicit owner retains cleanup responsibility on rejection.
            Ok(Slice::Terminated(_)) | Ok(Slice::Blocked(_)) => Err(Error::Control(
                "unexpected continuation outcome for this process table",
            )),
            Err(error) => Err(error),
        }
    }

    fn spawn_from_archive(
        &mut self,
        parent: Pid,
        tables: &'kernel crate::memory::paging::Tables,
        archive: &bnix_initramfs::Archive<'_>,
        request: &crate::process::spawn_input::SpawnInput,
        frames: &mut FrameAllocator<'_>,
    ) -> i64 {
        use crate::process::{BAD_ARGUMENT, elf};

        let pathname = request.path();
        let Some(image) = archive.file(pathname) else {
            return -2; // ENOENT
        };
        let task = match elf::load(tables, frames, image, request.arguments().as_slice(), &[]) {
            Ok(loaded) => loaded.into_native_task(),
            Err(elf::LoadError::Format(_)) => return -8, // ENOEXEC
            Err(elf::LoadError::Arguments) => return BAD_ARGUMENT,
            Err(elf::LoadError::Memory(Error::OutOfFrames)) => return -12, // ENOMEM
            Err(elf::LoadError::Memory(other)) => panic!("archive spawn memory: {other:?}"),
        };
        // Allocation publishes no PID. A full table rejects registration and
        // spawn destroys every provisional mapping before returning EAGAIN.
        match self.spawn(parent, task, frames) {
            Ok(pid) => i64::try_from(pid.get()).expect("bounded boot lifetime PID"),
            Err(LifecycleError::Full | LifecycleError::IdExhausted) => -11,
            Err(other) => panic!("active parent disappeared during spawn: {other:?}"),
        }
    }

    fn wait_for_child(&mut self, parent: Pid, child: Pid) -> Event {
        let result = match self.identities.reap(parent, child) {
            Ok(Some(status)) => encode_wait_status(status),
            Ok(None) => {
                // The lifecycle check and wait registration run under the
                // same IRQ-masked owner, so a child cannot exit between them.
                self.waiting
                    .block(parent, Condition::Event(WaitEvent::ChildExited(child)))
                    .expect("one wait per live process");
                return Event::WaitParked(parent, child);
            }
            Err(LifecycleError::NotChild | LifecycleError::Missing) => WAIT_NO_CHILD,
            Err(other) => panic!("active wait lost its parent: {other:?}"),
        };
        self.set_parked_result(parent, result);
        self.ready
            .enqueue(parent)
            .expect("ready slot for completed wait");
        Event::WaitResolved(parent)
    }

    fn wake_parent(&mut self, child: Pid, parent: Pid) {
        let Some(waiter) = self
            .waiting
            .notify(WaitEvent::ChildExited(child), &mut self.ready)
            .expect("ready slot for blocked parent")
        else {
            return;
        };
        assert_eq!(waiter, parent);
        let status = self
            .identities
            .reap(parent, child)
            .expect("wake carries an authorized child")
            .expect("terminal status published before wake");
        // The scheduler cannot dispatch the queued parent until this method
        // installs its result in the saved native continuation.
        self.set_parked_result(parent, encode_wait_status(status));
    }

    fn set_parked_result(&mut self, parent: Pid, result: i64) {
        let index = self
            .index(parent)
            .expect("wait reply belongs to a live parent");
        self.live[index]
            .as_mut()
            .unwrap()
            .task
            .continuation
            .set_syscall_result(result);
    }

    /// Shutdown the disposable fixture after its last reap. This does not
    /// publish a terminal status for init.
    pub(in crate::process) fn shutdown(self, frames: &mut FrameAllocator<'_>) {
        for task in self.live.into_iter().flatten() {
            task.task.space.destroy(frames);
        }
    }

    fn index(&self, id: Pid) -> Option<usize> {
        self.live
            .iter()
            .position(|entry| entry.as_ref().is_some_and(|record| record.id == id))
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
