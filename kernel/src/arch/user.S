/* Single-BSP IRETQ entry and return to the suspended kernel caller. */
.section .bss
.balign 8
.Luser_host_rsp:
    .quad 0

.section .text
.global bnix_enter_user
bnix_enter_user:
    /* Save the SysV callee-saved state on the current BSP stack. */
    push rbp
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov [rip + .Luser_host_rsp], rsp

    /* IRETQ frame: SS, RSP, RFLAGS (IF and IOPL clear), CS, RIP. */
    push 0x1b
    push rsi
    push 2
    push 0x23
    push rdi
    mov rdi, rdx
    xor eax, eax
    xor ebx, ebx
    xor ecx, ecx
    xor edx, edx
    xor esi, esi
    xor ebp, ebp
    xor r8d, r8d
    xor r9d, r9d
    xor r10d, r10d
    xor r11d, r11d
    xor r12d, r12d
    xor r13d, r13d
    xor r14d, r14d
    xor r15d, r15d
    iretq

.if {vm_gate}
.global bnix_user_gate
bnix_user_gate:
    cld
    mov rsi, rdi
    mov rdi, rsp
    /* The aligned TSS.RSP0 top minus the five-word CPU frame is 8 mod 16. */
    sub rsp, 8
    call bnix_user_gate_dispatch
    add rsp, 8
    test rax, rax
    jz bnix_resume_user_host
    iretq
.endif

.global bnix_resume_user_host
bnix_resume_user_host:
    /* An exit or terminal fault abandons the trap stack and resumes the BSP. */
    mov rsp, [rip + .Luser_host_rsp]
    mov qword ptr [rip + .Luser_host_rsp], 0
    mov ax, 0x10
    mov ss, ax
    mov ds, ax
    mov es, ax
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    pop rbp
    ret
