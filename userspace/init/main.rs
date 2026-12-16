#![no_std]
#![no_main]

use core::arch::{asm, global_asm};
use core::panic::PanicInfo;
use core::ptr::{read_volatile, with_exposed_provenance};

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
    let message = b"init: native userspace started\n";
    let written: usize;
    // SAFETY: Native write validates this static buffer in the process root.
    unsafe {
        asm!("syscall", inlateout("rax") 1_usize => written,
            in("rdi") 1_usize, in("rsi") message.as_ptr(), in("rdx") message.len(),
            lateout("rcx") _, lateout("r11") _, options(nostack));
    }
    exit(if written == message.len() { 0 } else { 3 });
}

fn exit(status: usize) -> ! {
    // SAFETY: Native exit consumes RDI and does not return.
    unsafe { asm!("syscall", "ud2", in("rax") 0_usize, in("rdi") status, options(noreturn)) }
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    exit(4)
}
