//! Scoped VM AP execution through the ordinary native scheduler continuation.

use super::{Error, NATIVE_ACTIVE, Outcome, run_slice, with_context};
use crate::{
    arch::{syscall, user::UserContinuation},
    memory::paging::space::AddressSpace,
};
use core::sync::atomic::Ordering;

/// The private fixture has exclusive ownership of this continuation and a
/// validated immutable address-space loan. The existing scheduler performs
/// the actual context publication and root switch on the admitted AP.
pub(crate) fn run(
    space: &AddressSpace<'_>,
    continuation: &mut UserContinuation,
) -> Result<Option<Outcome>, Error> {
    let slot = syscall::ap_native_slot().ok_or(Error::Control(
        "AP scheduler slice has no ordinary CPU owner",
    ))?;
    assert!(
        NATIVE_ACTIVE[slot.index()]
            .load(Ordering::Acquire)
            .is_null()
    );
    let result = run_slice(space, continuation);
    assert_eq!(syscall::ap_native_slot(), Some(slot));
    assert!(
        NATIVE_ACTIVE[slot.index()]
            .load(Ordering::Acquire)
            .is_null()
    );
    result
}

pub(crate) fn current_preemptible() -> bool {
    syscall::ap_native_slot().is_some()
        && with_context(|context| context.preemptible).unwrap_or(false)
}

#[cfg(bnix_ap_native_deferred_write)]
#[derive(Clone, Copy)]
pub(crate) struct DeferredWrite {
    pub(crate) handle: u64,
    pub(crate) address: u64,
    pub(crate) count: u64,
}

#[cfg(bnix_ap_native_deferred_write)]
pub(crate) enum DeferredSlice {
    Parked(DeferredWrite),
    Terminal(Outcome),
}

#[cfg(bnix_ap_native_deferred_write)]
pub(crate) fn run_deferred(
    space: &AddressSpace<'_>,
    continuation: &mut UserContinuation,
) -> Result<DeferredSlice, Error> {
    let slot = syscall::ap_native_slot().ok_or(Error::Control("missing AP deferred owner"))?;
    assert!(
        NATIVE_ACTIVE[slot.index()]
            .load(Ordering::Acquire)
            .is_null()
    );
    let result = super::run_scheduled(space, continuation);
    assert_eq!(syscall::ap_native_slot(), Some(slot));
    assert!(
        NATIVE_ACTIVE[slot.index()]
            .load(Ordering::Acquire)
            .is_null()
    );
    match result? {
        super::Slice::Blocked(super::Blocking::ApDeferredWrite(request)) => {
            Ok(DeferredSlice::Parked(request))
        }
        super::Slice::Terminated(outcome) => Ok(DeferredSlice::Terminal(outcome)),
        _ => Err(Error::Control("unexpected AP deferred outcome")),
    }
}

/// Caller has recovered the exclusive loan and checked the exact generation.
#[cfg(bnix_ap_native_deferred_write)]
pub(crate) fn execute_deferred_write(
    space: &AddressSpace<'_>,
    kernel_root: u64,
    request: DeferredWrite,
) -> Result<i64, Error> {
    let slot =
        crate::arch::mp::native_bsp_slot().ok_or(Error::Control("missing BSP deferred owner"))?;
    if !NATIVE_ACTIVE[slot.index()]
        .load(Ordering::Acquire)
        .is_null()
        || !crate::arch::paging::interrupts_disabled()
        || crate::arch::paging::root() != kernel_root
        || space.root() == kernel_root
    {
        return Err(Error::Control("deferred WRITE BSP ownership mismatch"));
    }
    let result = super::write(space, request.handle, request.address, request.count);
    assert_eq!(crate::arch::paging::root(), kernel_root);
    Ok(result)
}
