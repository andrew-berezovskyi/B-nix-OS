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
    /* Match the full CPL3 interrupt continuation layout. RCX and R11
       contain the architectural SYSCALL return values and are clobbered. */
    .irp gpr,rax,rbx,rcx,rdx,rsi,rdi,rbp,r8,r9,r10,r11,r12,r13,r14,r15
        push \gpr
    .endr
    mov rdi, rsp
    /* Twenty words preserve the SysV stack alignment before CALL. */
    call bnix_syscall_dispatch
.if {scheduler}
    cmp rax, 2
    je bnix_suspend_syscall
.endif
    test rax, rax
    jnz bnix_resume_user_host
    .irp gpr,r15,r14,r13,r12,r11,r10,r9,r8,rbp,rdi,rsi,rdx,rcx,rbx,rax
        pop \gpr
    .endr
    iretq
