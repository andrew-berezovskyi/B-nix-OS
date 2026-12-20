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

pub(super) struct Task<'kernel> {
    pub(super) space: AddressSpace<'kernel>,
    pub(super) continuation: UserContinuation,
}

impl<'kernel> Task<'kernel> {
    pub(super) fn new(space: AddressSpace<'kernel>, entry: u64, stack: u64) -> Self {
        Self {
            space,
            continuation: UserContinuation::new(entry, stack),
        }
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
