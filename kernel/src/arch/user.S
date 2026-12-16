/* Single-BSP IRETQ entry and return to the suspended kernel caller. */
.section .bss
.balign 8
.Luser_host_rsp:
    .quad 0
.Lscheduled_frame:
    .quad 0
.Lscheduled_extended:
    .quad 0

.if {vm_gate}
/* The fresh FXSAVE64 image starts with masked exceptions and empty x87 tags.
   All physical x87 and XMM data slots are zero, including empty x87 entries. */
.section .rodata
.balign 16
.Luser_fx_initial:
    .word 0x037f
    .zero 22
    .long 0x1f80
    .zero 484
.endif

.section .text
.macro save_base msr, offset, area=rsp
    mov ecx, \msr
    rdmsr
    mov [\area + \offset], eax
    mov [\area + \offset + 4], edx
.endm

.macro load_base msr, offset, area=rsp
    mov ecx, \msr
    mov eax, [\area + \offset]
    mov edx, [\area + \offset + 4]
    wrmsr
.endm
.macro save_host_context
    /* Save the SysV callee-saved state on the current BSP stack. */
    push rbp
    push rbx
    push r12
    push r13
    push r14
    push r15
    /* Save the aligned FXSAVE64 area and both visible selectors/hidden bases
       on the kernel stack. Only the transition itself uses FP or TLS state. */
    sub rsp, 536
    mov [rip + .Luser_host_rsp], rsp
    mov r12, rdi
    mov r13, rsi
    mov r14, rdx
    fxsave64 [rsp]
    mov word ptr [rsp + 528], fs
    mov word ptr [rsp + 530], gs
    save_base 0xc0000100, 512
    save_base 0xc0000101, 520
.endm
.if {vm_gate}
.global bnix_enter_user
bnix_enter_user:
    save_host_context
    /* FNINIT also clears pointers on CPUs where FXRSTOR can skip FIP/FDP. */
    fninit
    fxrstor64 [rip + .Luser_fx_initial]
    xor eax, eax
    xor edx, edx
    mov fs, ax
    mov gs, ax
    mov ecx, 0xc0000100
    wrmsr
    inc ecx
    wrmsr

    /* IRETQ frame: SS, RSP, RFLAGS (IF and IOPL clear), CS, RIP. */
    push 0x1b
    push r13
    push 2
    push 0x23
    push r12
    mov rdi, r14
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

.global bnix_user_gate
bnix_user_gate:
    cld
    /* The private gate can run on CPUs without CLAC. Keep AC only in
       the saved IRET frame and close any supervisor access window now. */
    pushfq
    and qword ptr [rsp], -262145
    popfq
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
    mov qword ptr [rip + .Lscheduled_frame], 0
    mov qword ptr [rip + .Lscheduled_extended], 0
    mov ax, 0x10
    mov ss, ax
    mov ds, ax
    mov es, ax
    fninit
    fxrstor64 [rsp]
    mov fs, word ptr [rsp + 528]
    mov gs, word ptr [rsp + 530]
    load_base 0xc0000100, 512
    load_base 0xc0000101, 520
    add rsp, 536
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    pop rbp
    ret

.global bnix_enter_scheduled
bnix_enter_scheduled:
    /* The owner retains these aligned supervisor objects until this slice returns. */
    save_host_context
    mov [rip + .Lscheduled_frame], r12
    mov [rip + .Lscheduled_extended], r13
    fninit
    fxrstor64 [r13]
    mov fs, word ptr [r13 + 528]
    mov gs, word ptr [r13 + 530]
    load_base 0xc0000100, 512, r13
    load_base 0xc0000101, 520, r13
    /* The complete fixed IRET frame lives in the owned supervisor buffer.
       Maskable IRQs stay off until IRETQ, and critical exceptions have IST. */
    mov rsp, r12
    .irp gpr,r15,r14,r13,r12,r11,r10,r9,r8,rbp,rdi,rsi,rdx,rcx,rbx,rax
        pop \gpr
    .endr
    iretq

.global bnix_preempt_user
bnix_preempt_user:
    /* Called by a direct JMP from the IRQ gate, before scratch registers
       are touched. RSP0 holds a five-word CPL3 hardware frame. */
    .irp gpr,rax,rbx,rcx,rdx,rsi,rdi,rbp,r8,r9,r10,r11,r12,r13,r14,r15
        push \gpr
    .endr
    cld
    /* A CPL3 interrupt does not clear AC. Preserve it only in the saved
       IRET flags and close the SMAP window before resuming the BSP owner.
       This flag operation works on CPUs without the CLAC instruction. */
    pushfq
    and qword ptr [rsp], -262145
    popfq
    call .Lsave_scheduled_context
    lock inc qword ptr [rip + BNIX_PIT_TICKS]
    mov al, 0x20
    out 0x20, al
    jmp bnix_resume_user_host

.if {vm_gate}
.global bnix_suspend_syscall
bnix_suspend_syscall:
    /* FMASK cleared IF, DF and AC. Dispatch sanitized the complete frame. */
    call .Lsave_scheduled_context
    jmp bnix_resume_user_host

.endif

.Lsave_scheduled_context:
    /* IRQ and syscall suspension both require an active owner. */
    cmp qword ptr [rip + .Lscheduled_frame], 0
    je .Lpreemption_without_owner
    cmp qword ptr [rip + .Lscheduled_extended], 0
    je .Lpreemption_without_owner
    mov r13, [rip + .Lscheduled_extended]
    fxsave64 [r13]
    mov word ptr [r13 + 528], fs
    mov word ptr [r13 + 530], gs
    save_base 0xc0000100, 512, r13
    save_base 0xc0000101, 520, r13
    mov rdi, [rip + .Lscheduled_frame]
    lea rsi, [rsp + 8]
    mov ecx, 20
    rep movsq
    ret
.Lpreemption_without_owner:
    ud2
