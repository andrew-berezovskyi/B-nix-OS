/* SYSCALL supplies user RIP in RCX and flags in R11. RSP is still untrusted. */
.section .text
.global bnix_syscall_entry
bnix_syscall_entry:
    /* Select only the CPU's installed privileged alternate GS base before
       any stack access. FMASK has already cleared IF, DF and AC. */
    swapgs
    lfence
    mov gs:[{user_sp}], rsp
    mov rsp, gs:[{rsp0}]
    bnix_syscall_push_frame 1
    mov rsi, gs:[{self_pointer}]
    /* Preserve the existing BSP convention for Rust, IRQ suspension and
       terminal continuations: live GS describes the interrupted task.
       The guarded frame and scratch identity are now kernel-owned. */
    swapgs
    lfence
    mov rdi, rsp
    /* Twenty words preserve the SysV stack alignment before CALL. */
    call bnix_syscall_dispatch
    cmp rax, 2
    je bnix_suspend_syscall
    test rax, rax
    jnz bnix_resume_user_host
    bnix_syscall_pop_gprs
    iretq

.purgem bnix_syscall_push_frame
.purgem bnix_syscall_pop_gprs
