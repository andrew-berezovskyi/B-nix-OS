//! Permanent owner of the finalized default ordinary kernel table descriptor.

use core::{
    cell::UnsafeCell,
    mem::MaybeUninit,
    sync::atomic::{AtomicU8, Ordering},
};

use super::{Error, FrameAllocator, RW, Tables, space::AddressSpace};
use crate::arch::{mp, paging, serial};

const EMPTY: u8 = 0;
const INITIALIZING: u8 = 1;
const READY: u8 = 2;

struct Owner {
    state: AtomicU8,
    tables: UnsafeCell<MaybeUninit<Tables>>,
}

// SAFETY: The checked BSP moves the finalized Tables descriptor into this
// static exactly once, publishes READY with Release only after initialization,
// and never exposes a mutable reference to it. Accessors acquire READY before
// reading its immutable Rust value. The existing BSP-only frame allocator and
// mapping operations still perform the controlled direct-map alias changes;
// this owner does not authorize concurrent edits or new mapping operations.
unsafe impl Sync for Owner {}

static OWNER: Owner = Owner {
    state: AtomicU8::new(EMPTY),
    tables: UnsafeCell::new(MaybeUninit::uninit()),
};

impl Owner {
    fn get(&'static self) -> Option<&'static Tables> {
        if self.state.load(Ordering::Acquire) != READY {
            return None;
        }
        // SAFETY: READY is published exactly once after the complete value is
        // initialized. The value occupies static storage and is never changed
        // or dropped. Its ordinary Rust lifetime is genuinely static.
        Some(unsafe { (&*self.tables.get()).assume_init_ref() })
    }

    fn install(&'static self, tables: Tables) -> Result<&'static Tables, Error> {
        // Keep the immutable type's Sync contract independently enforced if
        // Tables gains new fields in a later implementation.
        fn require_sync<T: Sync>() {}
        require_sync::<Tables>();
        if mp::native_bsp_slot().is_none()
            || !paging::interrupts_disabled()
            || paging::root() != tables.root
            || self
                .state
                .compare_exchange(EMPTY, INITIALIZING, Ordering::AcqRel, Ordering::Acquire)
                .is_err()
        {
            return Err(Error::Control(
                "kernel tables require the initial verified BSP owner",
            ));
        }
        // SAFETY: Only the successful EMPTY -> INITIALIZING transition owns
        // the uninitialized storage. No getter can observe it until READY.
        // Move the whole value; no borrowed stack address or erased lifetime.
        unsafe { (*self.tables.get()).write(tables) };
        self.state.store(READY, Ordering::Release);
        self.get()
            .ok_or(Error::Control("frozen kernel tables publication failed"))
    }
}

/// This normal default boot path runs after the final bootstrap mapping edits.
/// The scoped MMIO storage-service profiles deliberately retain their earlier
/// mutable Tables lease, and do not use this permanent owner.
pub(crate) fn seal(
    tables: Tables,
    frames: &mut FrameAllocator<'_>,
) -> Result<&'static Tables, Error> {
    assert!(OWNER.get().is_none());
    let kernel = OWNER.install(tables)?;
    assert!(core::ptr::eq(
        kernel,
        OWNER.get().expect("published frozen owner")
    ));
    let baseline = frames.available();
    let mut space: AddressSpace<'static> = AddressSpace::new(kernel, frames)?;
    let user_root = space.root();
    let result = (|| {
        if user_root == kernel.root || frames.available() >= baseline {
            return Err(Error::Control(
                "frozen owner address-space allocation failed",
            ));
        }
        const PAGE: u64 = 0x410000;
        const WITNESS: &[u8] = b"frozen tables";
        space.map(PAGE, RW, frames)?;
        space.copy_to_user(PAGE, WITNESS)?;
        let mut copied = [0; WITNESS.len()];
        space.copy_from_user(PAGE, &mut copied)?;
        if copied.as_slice() != WITNESS || paging::root() != kernel.root {
            return Err(Error::Control("frozen owner checked copy failed"));
        }
        Ok(())
    })();
    // Even a partial witness mapping belongs to this static-root task. Return
    // its frames by the existing BSP-only teardown before reporting failure.
    space.destroy(frames);
    if frames.available() != baseline
        || paging::root() != kernel.root
        || !paging::interrupts_disabled()
    {
        return Err(Error::Control(
            "frozen owner address-space reclamation failed",
        ));
    }
    result?;
    serial::line(format_args!(
        "BNIX_KERNEL_TABLES_FROZEN root={:#x} user_root={user_root:#x} owner=bsp static=1 copy=verified frames=recovered",
        kernel.root
    ));
    Ok(kernel)
}
