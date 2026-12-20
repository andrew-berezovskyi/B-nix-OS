#![no_std]
#![no_main]

use core::arch::global_asm;
use core::panic::PanicInfo;

global_asm!(
    r#".section .text.entry,"ax""#,
    ".global _start",
    "_start:",
    "xor eax, eax",
    "mov rax, [rax]", // A real CPL3 read from the unmapped null page.
    "ud2",            // A readable null mapping is a failed page-fault witness.
);

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
