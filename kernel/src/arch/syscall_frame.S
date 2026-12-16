/* Build the native 20-word continuation on an already-selected RSP0.
   The selector pair must match the installed GDT. RCX/R11 hold the
   architectural SYSCALL return values, not the pre-SYSCALL user GPRs. */
.macro bnix_syscall_push_frame from_gs:req
    push {user_ss}
    .if \from_gs
        push qword ptr gs:[{user_sp}]
    .else
        push qword ptr [rip + bnix_bsp_entry_scratch + {user_sp}]
    .endif
    push r11
    push {user_cs}
    push rcx
    .irp gpr,rax,rbx,rcx,rdx,rsi,rdi,rbp,r8,r9,r10,r11,r12,r13,r14,r15
        push \gpr
    .endr
.endm

.macro bnix_syscall_pop_gprs
    .irp gpr,r15,r14,r13,r12,r11,r10,r9,r8,rbp,rdi,rsi,rdx,rcx,rbx,rax
        pop \gpr
    .endr
.endm
