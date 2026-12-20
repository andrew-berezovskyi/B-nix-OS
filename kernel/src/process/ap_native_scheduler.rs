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
