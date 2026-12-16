#![no_std]
#![no_main]

use core::arch::global_asm;
use core::panic::PanicInfo;
use core::ptr::{read_volatile, with_exposed_provenance};

use bnix_runtime::{exit, write_console};

global_asm!(
    r#".section .text.entry,"ax""#,
    ".global _start",
    "_start:",
    "mov rdi, rsp",
    "call init",
    "ud2",
);

#[unsafe(no_mangle)]
extern "C" fn init(stack: *const usize) -> ! {
    if !stack.addr().is_multiple_of(16) {
        exit(1);
    }
    // SAFETY: The native loader supplies one argument, followed by a null
    // pointer. argv[0] points to the complete NUL-terminated path.
    let valid = unsafe {
        *stack == 1 && *stack.add(2) == 0 && {
            let name = with_exposed_provenance::<u8>(*stack.add(1));
            b"/sbin/init\0"
                .iter()
                .enumerate()
                .all(|(index, byte)| read_volatile(name.add(index)) == *byte)
        }
    };
    if !valid {
        exit(2);
    }
    if write_console(b"init: native userspace started\n").is_err() {
        exit(3);
    }
    #[cfg(feature = "supervisor")]
    supervise();
    exit(0);
}

#[cfg(feature = "supervisor")]
fn supervise() {
    use bnix_runtime::{ChildStatus, ProcessError, spawn, wait};

    if spawn(b"/sbin/init", &[]) != Err(ProcessError::Kernel(-13)) {
        exit(8);
    }
    let Ok(child) = spawn(
        b"/bin/shell",
        &[b"-c", b"echo bnix: init supervised native shell"],
    ) else {
        exit(5);
    };
    if wait(child) != Ok(ChildStatus::Exited(0)) || wait(child) != Err(ProcessError::Kernel(-10)) {
        exit(6);
    }
    if write_console(b"init: native child reaped\n").is_err() {
        exit(7);
    }
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    exit(4)
}
