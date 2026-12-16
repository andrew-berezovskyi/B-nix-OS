/* Dedicated AP-only native syscall transition. No shared entry scratch. */
.section .text
.global bnix_ap_sys_enter
bnix_ap_sys_enter:
    push rbx
    push rbp
    push r12
    push r13
    push r14
    push r15
    mov [rcx + 16], rsp
    mov rax, cr3
    mov [rcx + 24], rax
    fxrstor64 [rip + .Lsys_clean_fx]
    mov cr3, rdx
    push 0x1b
    push rsi
    push 2
    push 0x23
    push rdi
    xor eax, eax
    xor ebx, ebx
    xor ecx, ecx
    xor edx, edx
    xor esi, esi
    xor edi, edi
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

.global bnix_ap_syscall_entry
bnix_ap_syscall_entry:
    /* FMASK cleared IF, DF and AC. Select the privileged GS base before
       accessing the scratch. Untrusted RSP is stored, never dereferenced. */
    swapgs
    lfence
    mov gs:[0], rsp
    mov rsp, gs:[8]
    push 0x1b
    push qword ptr gs:[0]
    push r11
    push 0x23
    push rcx
    .irp gpr,rax,rbx,rcx,rdx,rsi,rdi,rbp,r8,r9,r10,r11,r12,r13,r14,r15
        push \gpr
    .endr
    mov rdi, rsp
    mov rsi, gs:[32]
    movd r8d, xmm0
    mov ecx, 0xc0000100 /* user FS_BASE */
    rdmsr
    shl rdx, 32
    or rax, rdx
    mov r10, rax
    mov ecx, 0xc0000102 /* user GS_BASE after SWAPGS */
    rdmsr
    shl rdx, 32
    or rax, rdx
    mov rcx, rax
    mov rdx, r10
    call bnix_ap_sys_check
    test eax, eax
    jnz .Lap_sys_terminal
    .irp gpr,r15,r14,r13,r12,r11,r10,r9,r8,rbp,rdi,rsi,rdx,rcx,rbx,rax
        pop \gpr
    .endr
    swapgs
    iretq

.Lap_sys_terminal:
    fxrstor64 [rip + .Lsys_clean_fx]
    mov rdx, gs:[24]
    mov cr3, rdx
    mov rsp, gs:[16]
    swapgs
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx
    ret

.section .rodata
.balign 16
.Lsys_clean_fx:
    .short 0x037f
    .zero 22
    .long 0x1f80
    .zero 484

.global bnix_ap_sys_code
bnix_ap_sys_code:
    mov bx, cs
    cmp bx, 0x23
    jne .Lap_user_fail
    mov eax, fs:[0]
    mov edx, gs:[0]
    lea eax, [rax + rdx + 0x500]
    movd xmm0, eax
    pushfq
    or qword ptr [rsp], 0x40400 /* DF and AC in the user RFLAGS snapshot */
    popfq
    mov eax, {call_one}
    syscall
.global bnix_ap_sys_return
bnix_ap_sys_return:
    pushfq
    pop rcx
    test ecx, 0x40400
    jnz .Lap_user_fail
    cmp eax, {reply}
    jne .Lap_user_fail
    movd edi, xmm0
    mov eax, fs:[0]
    mov edx, gs:[0]
    lea eax, [rax + rdx + 0x500]
    cmp eax, edi
    jne .Lap_user_fail
    mov [rsp - 8], rdi
    mov eax, {call_two}
    syscall
.global bnix_ap_sys_end_call
bnix_ap_sys_end_call:
.Lap_user_fail:
    ud2
.global bnix_ap_sys_code_end
bnix_ap_sys_code_end:
