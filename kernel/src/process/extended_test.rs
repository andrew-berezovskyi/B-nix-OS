use super::*;

const DATA: u64 = 0x0060_0000;

global_asm!(include_str!("extended_test.S"), data = const DATA);

unsafe extern "C" {
    static bnix_extended_start: u8;
    static bnix_extended_end: u8;
}

fn host_segments() -> (u16, u16, u64, u64) {
    use core::arch::asm;

    let fs: u16;
    let gs: u16;
    let mut base = [0; 2];
    // SAFETY: The fixture runs on the BSP at CPL0 and reads only segment
    // selectors and the architecturally defined FS/GS base MSRs.
    unsafe {
        asm!("mov {0:x}, fs", "mov {1:x}, gs", out(reg) fs, out(reg) gs,
            options(nomem, nostack, preserves_flags));
        for (index, value) in base.iter_mut().enumerate() {
            let low: u32;
            let high: u32;
            asm!("rdmsr", in("ecx") 0xc000_0100 + index as u32,
                out("eax") low, out("edx") high, options(nomem, nostack, preserves_flags));
            *value = (u64::from(high) << 32) | u64::from(low);
        }
    }
    (fs, gs, base[0], base[1])
}

pub(crate) fn run(tables: &Tables, frames: &mut FrameAllocator<'_>, fsgsbase: bool) {
    let segments = host_segments();
    let baseline = frames.available();
    // SAFETY: The immutable assembly fixture is bounded by its linker labels.
    let code = unsafe { payload(addr_of!(bnix_extended_start), addr_of!(bnix_extended_end)) };
    let mut make = |mode| {
        load(tables, frames, code, |space, frames| {
            space.map(DATA, RW, frames)?;
            space.copy_to_user(DATA, &[mode, 0x56, 0x78, u8::from(fsgsbase)])
        })
        .unwrap()
    };
    let exiting = make(0);
    let faulting = make(1);
    let sibling = make(2);
    assert_eq!(run_owned(exiting, frames).unwrap(), Outcome::Exited(0));
    assert_eq!(host_segments(), segments);
    assert_eq!(
        run_owned(faulting, frames).unwrap(),
        Outcome::Fault {
            vector: 6,
            code: 0,
            address: 0
        }
    );
    assert_eq!(host_segments(), segments);
    assert_eq!(run_owned(sibling, frames).unwrap(), Outcome::Exited(2));
    assert_eq!(host_segments(), segments);
    assert_eq!(frames.available(), baseline);
    arch::serial::line(format_args!(
        "BNIX_EXTENDED_OK x87=isolated sse=isolated tls=isolated fsgsbase={} syscall=preserved exit=0 fault=6 sibling=2 frames={baseline} restored={}",
        u8::from(fsgsbase),
        frames.available()
    ));
}
