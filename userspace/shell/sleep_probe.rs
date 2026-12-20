//! Private native userspace checks of the sleep ABI and actual return values.

use bnix_runtime::{ProcessError, WriteError, sleep_ticks, write_console};

pub(super) fn run() -> Result<u32, WriteError> {
    for delay in [0, 33, u64::MAX] {
        if sleep_ticks(delay) != Err(ProcessError::Kernel(-22)) {
            return Ok(24);
        }
    }
    // SAFETY: Execute the historical, unsupported call number from ordinary
    // Ring 3 to verify its ABI result. It receives only a scalar argument.
    let legacy: i64;
    unsafe {
        core::arch::asm!(
            "syscall",
            inlateout("rax") 2_u64 => legacy,
            in("rdi") 1_u64,
            lateout("rcx") _, lateout("r11") _,
            options(nostack),
        );
    }
    if legacy != -38 {
        return Ok(25);
    }
    write_console(b"native-sleep: invalid delays and legacy refused\n")?;
    if sleep_ticks(32).is_err() {
        return Ok(26);
    }
    write_console(b"native-sleep: 32 ticks returned\n")?;
    if sleep_ticks(1).is_err() {
        return Ok(27);
    }
    write_console(b"native-sleep: one tick returned\n")?;
    Ok(23)
}
