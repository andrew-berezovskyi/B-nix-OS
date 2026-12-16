/* Single-BSP IRETQ entry and return to the suspended kernel caller. */
.section .bss
.balign 8
.Luser_host_rsp:
    .quad 0

/* The fresh FXSAVE64 image starts with masked exceptions and empty x87 tags.
   All physical x87 and XMM data slots are zero, including empty x87 entries. */
.section .rodata
.balign 16
.Luser_fx_initial:
    .word 0x037f
    .zero 22
    .long 0x1f80
    .zero 484

.section .text
.macro save_base msr, offset
    mov ecx, \msr
    rdmsr
    mov [rsp + \offset], eax
    mov [rsp + \offset + 4], edx
.endm

.macro load_base msr, offset
    mov ecx, \msr
    mov eax, [rsp + \offset]
    mov edx, [rsp + \offset + 4]
    wrmsr
.endm
.global bnix_enter_user
bnix_enter_user:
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
