/* SYSCALL supplies user RIP in RCX and flags in R11. RSP is still untrusted. */
.section .text
.global bnix_syscall_entry
bnix_syscall_entry:
    mov [rip + bnix_bsp_entry_scratch + {user_sp}], rsp
    mov rsp, [rip + bnix_bsp_entry_scratch + {rsp0}]
    bnix_syscall_push_frame 0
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
