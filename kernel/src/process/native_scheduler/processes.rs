//! Scheduler-owned live roots and parent-owned terminal records.

use bnix_lifecycle::{
    Error as LifecycleError, ExitNotification, ExitStatus, INIT, Pid, ProcessTable,
};

use super::*;
use crate::process::scheduler::ReadyQueue;

struct Live<'kernel> {
    id: Pid,
    task: Task<'kernel>,
}

pub(in crate::process) struct Processes<'kernel, const N: usize> {
    live: [Option<Live<'kernel>>; N],
    identities: ProcessTable<N>,
    ready: ReadyQueue<N>,
}

#[derive(Debug)]
pub(in crate::process) enum Event {
    Preempted(Pid),
    Terminal(Pid, ExitNotification),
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
                Ok(Event::Terminal(id, notification))
            }
            // This first table does not implement blocking or init shutdown.
            // The explicit owner retains cleanup responsibility on rejection.
            Ok(Slice::Terminated(_)) | Ok(Slice::Sleep(_)) => Err(Error::Control(
                "unexpected continuation outcome for this process table",
            )),
            Err(error) => Err(error),
        }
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
