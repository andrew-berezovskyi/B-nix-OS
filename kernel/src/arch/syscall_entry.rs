//! The CPU-owned storage that precedes a syscall frame on guarded RSP0.

use core::mem::{align_of, offset_of, size_of};

#[repr(C, align(4096))]
pub(super) struct EntryScratch {
    user_sp: u64,
    rsp0: u64,
    supervisor_sp: u64,
    supervisor_root: u64,
    self_pointer: u64,
    scheduled_frame: u64,
    scheduled_extended: u64,
}

pub(super) const USER_SP: usize = offset_of!(EntryScratch, user_sp);
pub(super) const RSP0: usize = offset_of!(EntryScratch, rsp0);
pub(super) const SUPERVISOR_SP: usize = offset_of!(EntryScratch, supervisor_sp);
#[cfg(feature = "vm-test")]
pub(super) const SUPERVISOR_ROOT: usize = offset_of!(EntryScratch, supervisor_root);
pub(super) const SELF_POINTER: usize = offset_of!(EntryScratch, self_pointer);
pub(super) const SCHEDULED_FRAME: usize = offset_of!(EntryScratch, scheduled_frame);
pub(super) const SCHEDULED_EXTENDED: usize = offset_of!(EntryScratch, scheduled_extended);

const _: () = {
    assert!(size_of::<EntryScratch>() == 4096);
    assert!(align_of::<EntryScratch>() == 4096);
    assert!(USER_SP == 0);
    assert!(RSP0 == 8);
    assert!(offset_of!(EntryScratch, supervisor_sp) == 16);
    assert!(offset_of!(EntryScratch, supervisor_root) == 24);
    assert!(offset_of!(EntryScratch, self_pointer) == 32);
    assert!(SCHEDULED_FRAME == 40);
    assert!(SCHEDULED_EXTENDED == 48);
};

impl EntryScratch {
    pub(super) fn continuation_clear(&self) -> bool {
        self.supervisor_sp == 0 && self.scheduled_frame == 0 && self.scheduled_extended == 0
    }

    pub(super) fn parked_matches(&self, rsp0: u64, self_pointer: u64) -> bool {
        self.rsp0 == rsp0 && self.self_pointer == self_pointer && self.continuation_clear()
    }

    pub(super) const fn new(rsp0: u64, self_pointer: u64) -> Self {
        Self {
            user_sp: 0,
            rsp0,
            supervisor_sp: 0,
            supervisor_root: 0,
            self_pointer,
            scheduled_frame: 0,
            scheduled_extended: 0,
        }
    }
}
