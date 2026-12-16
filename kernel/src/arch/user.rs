//! Single-BSP user entry and return to the owning kernel call.

use core::arch::global_asm;
#[cfg(feature = "vm-test")]
use core::mem::size_of;
use core::ptr::addr_of;

global_asm!(include_str!("user.S"), vm_gate = const cfg!(feature = "vm-test") as u8);

pub(crate) const USER_CS: u64 = 0x23;
pub(crate) const USER_SS: u64 = 0x1b;

#[repr(C)]
#[cfg(feature = "vm-test")]
pub(crate) struct Frame {
    pub(crate) ip: u64,
    cs: u64,
    flags: u64,
    pub(crate) sp: u64,
    ss: u64,
}

unsafe extern "C" {
    #[cfg(feature = "vm-test")]
    pub(crate) fn bnix_user_gate();
    pub(crate) fn bnix_enter_user(entry: u64, stack: u64, argument: u64);
    pub(crate) fn bnix_resume_user_host() -> !;
    static bnix_rsp0_stack: u8;
    static bnix_rsp0_stack_top: u8;
}

pub(crate) fn on_rsp0(address: usize, bytes: usize) -> bool {
    let start = addr_of!(bnix_rsp0_stack).addr();
    let end = addr_of!(bnix_rsp0_stack_top).addr();
    address >= start && address.checked_add(bytes).is_some_and(|last| last <= end)
}

#[unsafe(no_mangle)]
#[cfg(feature = "vm-test")]
extern "C" fn bnix_user_gate_dispatch(frame: *const Frame, request: u64) -> u64 {
    super::paging::clear_user_access();
    assert!(frame.is_aligned() && on_rsp0(frame.addr(), size_of::<Frame>()));
    // SAFETY: The gate supplies the aligned, five-word CPU frame on the
    // kernel's RSP0 stack. This borrow ends before assembly consumes the frame.
    let frame = unsafe { &*frame };
    assert_eq!((frame.cs, frame.ss), (USER_CS, USER_SS));
    assert_eq!(frame.flags & 0x3200, 0); // IF and IOPL stay clear in the probe.
    crate::memory::paging::user_probe::handle_gate(frame, request)
}
