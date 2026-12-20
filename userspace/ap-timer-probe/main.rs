#![no_std]
#![no_main]

use core::arch::global_asm;
use core::panic::PanicInfo;

global_asm!(
    r#".section .text.entry,"ax""#,
    ".global _start",
    "_start:",
    "mov r12d, 0x13579bdf",
    "mov r13d, 0x2468ace0",
    "movd xmm0, r13d",
    "fld1",
    "2:",
    "pause",
    "inc r14",
    "cmp r14, 25000000",
    "jae 3f",
    "cmp eax, 2",
    "jb 2b",
    "jne 3f",
    "cmp r12d, 0x13579bdf",
    "jne 3f",
    "movd edx, xmm0",
    "cmp edx, 0x2468ace0",
    "jne 3f",
    "sub rsp, 8",
    "fistp dword ptr [rsp]",
    "cmp dword ptr [rsp], 1",
    "lea rsp, [rsp + 8]",
    "jne 3f",
    "pushfq",
    "pop rdx",
    "test edx, 0x200",
    "jz 3f",
    "mov edi, 31",
    "jmp 4f",
    "3:",
    "mov edi, 99",
    "4:",
    "xor eax, eax",
    "syscall",
    "ud2",
);

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
