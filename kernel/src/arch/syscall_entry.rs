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

/// Registration determines the CPU role. An idle binding alone never
/// authorizes an AP to publish a process or enter user mode.
#[derive(Clone, Copy)]
pub(crate) enum EntryPhase {
    Idle,
    Running,
}

impl EntryScratch {
    pub(super) fn continuation_clear(&self) -> bool {
        self.supervisor_sp == 0 && self.scheduled_frame == 0 && self.scheduled_extended == 0
    }

    /// Compare only with this CPU's own storage, never a pointer from a frame
    /// or an MSR. Both raw and scheduled continuations save a supervisor SP.
    pub(super) fn bound(&self, registered_top: u64, alternate_gs: u64, phase: EntryPhase) -> bool {
        let owner = core::ptr::from_ref(self).addr() as u64;
        registered_top != 0
            && registered_top.is_multiple_of(16)
            && self.rsp0 == registered_top
            && self.self_pointer == owner
            && alternate_gs == owner
            && match phase {
                EntryPhase::Idle => self.continuation_clear(),
                EntryPhase::Running => {
                    self.supervisor_sp != 0
                        && (self.scheduled_frame == 0) == (self.scheduled_extended == 0)
                }
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    const TOP: u64 = 0x20000;

    #[test]
    fn assembly_entry_offsets_match_the_privileged_stack_abi() {
        assert_eq!(
            [
                USER_SP,
                RSP0,
                SUPERVISOR_SP,
                SELF_POINTER,
                SCHEDULED_FRAME,
                SCHEDULED_EXTENDED
            ],
            [0, 8, 16, 32, 40, 48]
        );
    }

    #[test]
    fn binding_is_local_to_the_assigned_storage_and_stack() {
        let mut entry = EntryScratch::new(TOP, 0);
        let owner = core::ptr::from_ref(&entry).addr() as u64;
        entry.self_pointer = owner;
        assert!(entry.bound(TOP, owner, EntryPhase::Idle));
        assert!(!entry.bound(TOP, owner, EntryPhase::Running));
        let other = EntryScratch::new(TOP, owner);
        let foreign = core::ptr::from_ref(&other).addr() as u64;
        assert!(!other.bound(TOP, owner, EntryPhase::Idle));
        assert!(!other.bound(TOP, foreign, EntryPhase::Idle));
        assert!(!entry.bound(TOP, foreign, EntryPhase::Idle));
        assert!(!entry.bound(TOP + 4096, owner, EntryPhase::Idle));
        for top in [0, TOP - 8] {
            entry.rsp0 = top;
            assert!(!entry.bound(top, owner, EntryPhase::Idle));
        }
    }

    #[test]
    fn raw_and_scheduled_boundaries_require_complete_continuations() {
        let mut entry = EntryScratch::new(TOP, 0);
        let owner = core::ptr::from_ref(&entry).addr() as u64;
        entry.self_pointer = owner;
        entry.supervisor_sp = 0x30000;
        assert!(entry.bound(TOP, owner, EntryPhase::Running));
        assert!(!entry.bound(TOP, owner, EntryPhase::Idle));
        entry.scheduled_frame = 0x40000;
        assert!(!entry.bound(TOP, owner, EntryPhase::Running));
        entry.scheduled_extended = 0x50000;
        assert!(entry.bound(TOP, owner, EntryPhase::Running));
        assert!(!entry.bound(TOP, owner, EntryPhase::Idle));
        entry.scheduled_frame = 0;
        assert!(!entry.bound(TOP, owner, EntryPhase::Running));
        entry.supervisor_sp = 0;
        assert!(!entry.bound(TOP, owner, EntryPhase::Idle));
        assert!(!entry.bound(TOP, owner, EntryPhase::Running));
        entry.scheduled_extended = 0;
        // The last user stack sample is not part of the host continuation.
        entry.user_sp = 0x60000;
        assert!(entry.bound(TOP, owner, EntryPhase::Idle));
    }
}
