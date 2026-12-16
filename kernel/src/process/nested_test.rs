use super::*;

pub(super) const PROBE_CALL: u64 = 0x4e53;
pub(super) const REPLY: i64 = 0x6e65_7374;

global_asm!(include_str!("nested_test.S"), probe = const PROBE_CALL, reply = const REPLY);

unsafe extern "C" {
    static bnix_nested_user_start: u8;
    static bnix_nested_user_end: u8;
}

pub(crate) fn run(tables: &Tables, frames: &mut FrameAllocator<'_>) {
    let baseline = frames.available();
    let root = paging::root();
    let timer = arch::timer::PreemptionTimer::unmask();
    let before = timer.ticks();
    // SAFETY: These labels delimit the immutable native assembly fixture.
    let code = unsafe {
        payload(
            addr_of!(bnix_nested_user_start),
            addr_of!(bnix_nested_user_end),
        )
    };
    assert_eq!(
        run_program(tables, frames, code, |_, _| Ok(())).unwrap(),
        Outcome::Exited(0)
    );
    assert_eq!(timer.ticks() - before, 2);
    assert_eq!(paging::root(), root);
    assert!(paging::interrupts_disabled());
    drop(timer);
    assert_eq!(frames.available(), baseline);
    arch::serial::line(format_args!(
        "BNIX_NESTED_SYSCALL_OK irq=2 cs=0x8 stack=rsp0 cr3=preserved if=masked ac=clear regs=preserved frames={baseline} restored={}",
        frames.available()
    ));
}
