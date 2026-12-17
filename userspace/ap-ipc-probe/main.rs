#![no_std]
#![no_main]

use core::arch::global_asm;
use core::panic::PanicInfo;

global_asm!(
    r#".section .text.entry,"ax""#,
    ".global _start",
    "_start:",
    "mov eax, 6",
    "mov edi, 1",
    "xor esi, esi",
    "mov edx, 24",
    "syscall",
    "cmp rax, -14",
    "jne 1f",
    "mov r12d, 0x173b6381",
    "movd xmm0, r12d",
    "fld1",
    "mov eax, 6",
    "mov edi, 1",
    "movabs rsi, 0x00007fffffffe000",
    "mov edx, 24",
    "syscall",
    "cmp eax, 24",
    "jne 1f",
    "cmp r12d, 0x173b6381",
    "jne 1f",
    "movd eax, xmm0",
    "cmp eax, r12d",
    "jne 1f",
    "sub rsp, 8",
    "fistp dword ptr [rsp]",
    "cmp dword ptr [rsp], 1",
    "lea rsp, [rsp + 8]",
    "jne 1f",
    "movabs rsi, 0x00007fffffffe000",
    "lea rdi, [rip + .Lmessage]",
    "mov ecx, 24",
    "repe cmpsb",
    "jne 1f",
    "mov edi, 37",
    "jmp 2f",
    "1:",
    "mov edi, 98",
    "2:",
    "xor eax, eax",
    "syscall",
    "ud2",
    ".Lmessage:",
    r#".ascii "bnix-smp-ipc: payload 01""#,
);

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
