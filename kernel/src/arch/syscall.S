/* SYSCALL supplies user RIP in RCX and flags in R11. RSP is still untrusted. */
.section .bss
.balign 8
.Lnative_user_rsp:
    .quad 0

.section .text
.global bnix_syscall_entry
bnix_syscall_entry:
    mov [rip + .Lnative_user_rsp], rsp
    lea rsp, [rip + bnix_rsp0_stack_top]
    push 0x1b
    push qword ptr [rip + .Lnative_user_rsp]
    push r11
    push 0x23
    push rcx
    push rdi
    push rsi
    push rdx
    push r10
    push r8
    push r9
    push rax
    mov rdi, rsp
    /* Twelve words preserve the SysV stack alignment before CALL. */
    call bnix_syscall_dispatch
    test rax, rax
    jnz bnix_resume_user_host
    pop rax
    pop r9
    pop r8
    pop r10
    pop rdx
    pop rsi
    pop rdi
    iretq
