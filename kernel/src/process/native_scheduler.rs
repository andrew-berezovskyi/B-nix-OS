//! Single-BSP ownership of a resumable native task and its private root.

use crate::memory::frame_access::FrameAccess;
#[cfg(feature = "vm-test")]
use bnix_memory::FrameAllocator;

use crate::{
    arch::{paging, timer::PreemptionTimer, user::UserContinuation},
    memory::paging::{Error, space::AddressSpace},
};

#[cfg(feature = "vm-test")]
use super::run_scheduled;
use super::{Outcome, Slice, run_scheduled_with_console};
#[cfg(not(feature = "vm-test"))]
use crate::memory::paging::space::{RetainedRoot, RootIdentity};

#[cfg(not(feature = "vm-test"))]
struct BoundContinuation {
    root: RootIdentity,
    // Ordinary static ELF mappings are complete at task creation.
    admitted_frames: usize,
    state: UserContinuation,
}

pub(super) struct Task<'kernel> {
    pub(super) space: AddressSpace<'kernel>,
    #[cfg(feature = "vm-test")]
    pub(super) continuation: UserContinuation,
    #[cfg(not(feature = "vm-test"))]
    continuation: BoundContinuation,
}

impl<'kernel> Task<'kernel> {
    pub(super) fn new(space: AddressSpace<'kernel>, entry: u64, stack: u64) -> Self {
        let state = UserContinuation::new(entry, stack);
        #[cfg(not(feature = "vm-test"))]
        let continuation = BoundContinuation {
            root: space.identity(),
            admitted_frames: space.owned_frame_count(),
            state,
        };
        #[cfg(feature = "vm-test")]
        let continuation = state;
        Self {
            space,
            continuation,
        }
    }

    #[cfg(not(feature = "vm-test"))]
    fn verify_continuation_root(&self) -> Result<(), Error> {
        if self.continuation.root != self.space.identity() {
            return Err(Error::Control(
                "native continuation belongs to a different root lifetime",
            ));
        }
        Ok(())
    }

    #[cfg(not(feature = "vm-test"))]
    fn verify_deferred_root(&self, expected: RootIdentity) -> Result<(), Error> {
        self.verify_continuation_root()?;
        if expected != self.continuation.root {
            return Err(Error::Control(
                "deferred destination belongs to a different root lifetime",
            ));
        }
        Ok(())
    }

    pub(super) fn run_with_console(
        &mut self,
        #[cfg(not(feature = "vm-test"))] cpu: crate::arch::mp::NativeCpuSlot,
        can_read: bool,
        external_files: bool,
    ) -> Result<Slice, Error> {
        #[cfg(not(feature = "vm-test"))]
        let continuation = {
            self.verify_continuation_root()?;
            &mut self.continuation.state
        };
        #[cfg(feature = "vm-test")]
        let continuation = &mut self.continuation;
        run_scheduled_with_console(
            &self.space,
            continuation,
            #[cfg(not(feature = "vm-test"))]
            cpu,
            can_read,
            external_files,
        )
    }

    pub(super) fn set_syscall_result(&mut self, result: i64) {
        #[cfg(not(feature = "vm-test"))]
        let continuation = {
            self.verify_continuation_root()
                .expect("exact parked continuation root lifetime");
            &mut self.continuation.state
        };
        #[cfg(feature = "vm-test")]
        let continuation = &mut self.continuation;
        continuation.set_syscall_result(result);
    }

    #[cfg(not(feature = "vm-test"))]
    pub(super) fn admitted_frames(&self) -> usize {
        self.continuation.admitted_frames
    }

    #[cfg(not(feature = "vm-test"))]
    fn retirement_count(&self) -> usize {
        self.verify_continuation_root()
            .expect("retire exact native root lifetime");
        let count = self.admitted_frames();
        assert_eq!(
            self.space.owned_frame_count(),
            count,
            "static native frame reservation changed"
        );
        count
    }

    #[cfg(not(feature = "vm-test"))]
    pub(super) fn retire(self, frames: &mut impl FrameAccess) -> usize {
        let count = self.retirement_count();
        self.space.destroy(frames);
        count
    }

    #[cfg(not(feature = "vm-test"))]
    fn retire_retaining_root(self, frames: &mut impl FrameAccess) -> RetainedRoot<'kernel> {
        let count = self.retirement_count();
        let identity = self.continuation.root;
        let retained = self.space.destroy_retaining_root(frames);
        assert_eq!(retained.identity(), identity);
        assert_eq!(retained.accounted_frames(), count);
        retained
    }

    /// The current boot owner has one runnable task. Switch through real IRQ0
    /// continuations until termination, then retire its private mappings.
    #[cfg(feature = "vm-test")]
    pub(super) fn run_boot(
        mut self,
        frames: &mut impl FrameAccess,
    ) -> Result<(Outcome, u64), Error> {
        let root = paging::root();
        let timer = PreemptionTimer::unmask();
        let mut preemptions = 0_u64;
        let result = loop {
            let slice = run_scheduled(&self.space, &mut self.continuation);
            assert_eq!(paging::root(), root);
            assert!(paging::interrupts_disabled());
            match slice {
                Ok(Slice::Preempted) => preemptions += 1,
                Ok(Slice::Terminated(outcome)) => break Ok((outcome, preemptions)),
                #[cfg(feature = "vm-test")]
                Ok(Slice::Blocked(_)) => {
                    break Err(Error::Control(
                        "boot init cannot use test blocking operations",
                    ));
                }
                Err(error) => break Err(error),
            }
        };
        drop(timer);
        self.space.destroy(frames);
        result
    }
}

pub(super) mod processes;
