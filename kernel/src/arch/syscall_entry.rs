//! The CPU-owned storage that precedes a syscall frame on guarded RSP0.

use core::mem::{align_of, offset_of, size_of};

#[repr(C, align(4096))]
pub(super) struct EntryScratch {
    user_sp: u64,
    rsp0: u64,
    supervisor_sp: u64,
    supervisor_root: u64,
    self_pointer: u64,
}

pub(super) const USER_SP: usize = offset_of!(EntryScratch, user_sp);
pub(super) const RSP0: usize = offset_of!(EntryScratch, rsp0);
#[cfg(feature = "vm-test")]
pub(super) const SUPERVISOR_SP: usize = offset_of!(EntryScratch, supervisor_sp);
#[cfg(feature = "vm-test")]
pub(super) const SUPERVISOR_ROOT: usize = offset_of!(EntryScratch, supervisor_root);
#[cfg(feature = "vm-test")]
pub(super) const SELF_POINTER: usize = offset_of!(EntryScratch, self_pointer);

const _: () = {
    assert!(size_of::<EntryScratch>() == 4096);
    assert!(align_of::<EntryScratch>() == 4096);
    assert!(USER_SP == 0);
    assert!(RSP0 == 8);
    assert!(offset_of!(EntryScratch, supervisor_sp) == 16);
    assert!(offset_of!(EntryScratch, supervisor_root) == 24);
    assert!(offset_of!(EntryScratch, self_pointer) == 32);
};

impl EntryScratch {
    pub(super) const fn new(rsp0: u64, self_pointer: u64) -> Self {
        Self {
            user_sp: 0,
            rsp0,
            supervisor_sp: 0,
            supervisor_root: 0,
            self_pointer,
        }
    }
}
