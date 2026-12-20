#![no_std]
#![no_main]

use core::arch::global_asm;
use core::panic::PanicInfo;

const MODE: &str = env!("BNIX_AP_NATIVE_DEFERRED_WRITE_TEST");
const MULTI: u64 = if matches!(MODE.as_bytes(), b"multi") {
    1
} else {
    0
};
const HANDLE: u64 = if matches!(MODE.as_bytes(), b"bad-handle") {
    2
} else {
    1
};
const NULL: u64 = if matches!(MODE.as_bytes(), b"bad-address") {
    1
} else {
    0
};
const EXPECTED: i64 = if NULL == 1 {
    -14
} else if HANDLE == 2 {
    -9
} else {
    21
};

global_asm!(
    r#".section .text.entry,"ax""#,
    ".global _start",
    "_start:",
    "mov r12d, 0x13579bdf",
    "mov r13d, 0x2468ace0",
    "movd xmm0, r13d",
    "fld1",
    "xor r15d, r15d",
    "xor eax, eax",
    "cpuid",
    "cmp eax, 7",
    "jb 1f",
    "mov eax, 7",
    "xor ecx, ecx",
    "cpuid",
    "test ebx, 1",
    "jz 1f",
    "mov r15d, 1",
    "mov edx, 0x555000",
    "wrfsbase rdx",
    "movabs rdx, 0xffff800000000000",
    "wrgsbase rdx",
    "1:",
    "mov eax, 1",
    "mov edi, {handle}",
    ".if {multi}",
    // Select a unique read-only payload from the checked initial argv.
    "cmp qword ptr [rsp], 2",
    "jne 3f",
    "mov rbx, [rsp+16]",
    "cmp byte ptr [rbx+1], 0",
    "jne 3f",
    "movzx esi, byte ptr [rbx]",
    "sub esi, 65",
    "cmp esi, 2",
    "ja 3f",
    "imul esi, 21",
    "lea r14, [rip+.Lmulti_payload]",
    "add r14, rsi",
    "lea rbp, [rip+.Lmulti_expected]",
    "add rbp, rsi",
    "mov rsi, r14",
    ".else",
    "lea rsi, [rip+.Lpayload]",
    ".endif",
    ".if {null}",
    "xor esi, esi",
    ".endif",
    "mov edx, 21",
    "syscall",
    "cmp rax, {expected}",
    "jne 3f",
    "cmp r12d, 0x13579bdf",
    "jne 3f",
    "cmp r13d, 0x2468ace0",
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
    "test r15d, r15d",
    "jz 5f",
    "cmp r15d, 1",
    "jne 3f",
    "rdfsbase rdx",
    "cmp rdx, 0x555000",
    "jne 3f",
    "rdgsbase rdx",
    "movabs rcx, 0xffff800000000000",
    "cmp rdx, rcx",
    "jne 3f",
    "5:",
    // Verify all source bytes are unchanged after the deferred operation.
    ".if {multi}",
    "mov rsi, r14",
    "mov rdi, rbp",
    ".else",
    "lea rsi, [rip+.Lpayload]",
    "lea rdi, [rip+.Lexpected]",
    ".endif",
    "mov ecx, 21",
    "repe cmpsb",
    "jne 3f",
    "mov edi, 37",
    "jmp 4f",
    "3:",
    "mov edi, 99",
    "4:",
    "xor eax, eax",
    "syscall",
    "ud2",
    r#".section .rodata,"a""#,
    ".Lpayload:",
    r#".ascii "ap-deferred-write-ok\n""#,
    ".Lexpected:",
    r#".ascii "ap-deferred-write-ok\n""#,
    ".if {multi}",
    ".Lmulti_payload:",
    r#".ascii "ap-deferred-write-A!\n""#,
    r#".ascii "ap-deferred-write-B!\n""#,
    r#".ascii "ap-deferred-write-C!\n""#,
    ".Lmulti_expected:",
    r#".ascii "ap-deferred-write-A!\n""#,
    r#".ascii "ap-deferred-write-B!\n""#,
    r#".ascii "ap-deferred-write-C!\n""#,
    ".endif",
    multi = const MULTI,
    handle = const HANDLE,
    null = const NULL,
    expected = const EXPECTED,
);

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
