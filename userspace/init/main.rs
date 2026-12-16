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
    exit(
        if write_console(b"init: native userspace started\n").is_ok() {
            0
        } else {
            3
        },
    );
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    exit(4)
}
