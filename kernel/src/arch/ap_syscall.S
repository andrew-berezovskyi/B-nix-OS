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
    mov [rcx + {supervisor_sp}], rsp
    mov rax, cr3
    mov [rcx + {supervisor_root}], rax
    fxrstor64 [rip + .Lsys_clean_fx]
    mov cr3, rdx
    push {user_ss}
    push rsi
    push r8
    push {user_cs}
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

.global bnix_ap_sys_resume
bnix_ap_sys_resume:
    /* RDI points to the checked, AP-owned full return frame. RDX
       points to the same AP scratch before the private root is restored. */
    push rbx
    push rbp
    push r12
    push r13
    push r14
    push r15
    mov [rdx + {supervisor_sp}], rsp
    mov rax, cr3
    mov [rdx + {supervisor_root}], rax
    fxrstor64 [rip + BNIX_AP_DETACHED_FX]
    mov cr3, rsi
    mov rsp, rdi
    bnix_syscall_pop_gprs
    iretq

.global bnix_ap_syscall_entry
bnix_ap_syscall_entry:
    /* FMASK cleared IF, DF and AC. Select the privileged GS base before
       accessing the scratch. Untrusted RSP is stored, never dereferenced. */
    swapgs
    lfence
    mov gs:[{user_sp}], rsp
    mov rsp, gs:[{rsp0}]
    bnix_syscall_push_frame 1
    mov rdi, rsp
    mov rsi, gs:[{self_pointer}]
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
    .if {ipc_enabled}
    sub rsp, 512
    fxsave64 [rsp]
    .endif
    call bnix_ap_sys_check
    .if {ipc_enabled}
    fxrstor64 [rsp]
    add rsp, 512
    .endif
    cmp eax, 5
    je .Lap_sys_park
    test eax, eax
    jnz .Lap_sys_terminal
    bnix_syscall_pop_gprs
    swapgs
    iretq

.Lap_sys_park:
    /* An attributed private receive owns the saved frame and FP image. */
    fxsave64 [rip + BNIX_AP_DETACHED_FX]
    jmp .Lap_sys_terminal

.global bnix_ap_elf_timer_gate
bnix_ap_elf_timer_gate:
    cmp qword ptr [rsp + 8], {user_cs}
    jne bnix_mp_stop
    cld
    pushfq
    and qword ptr [rsp], -262145
    popfq
    swapgs
    lfence
    .irp gpr,rax,rbx,rcx,rdx,rsi,rdi,rbp,r8,r9,r10,r11,r12,r13,r14,r15
        push \gpr
    .endr
    /* Save legacy hardware FP state before entering Rust. The 160-byte
       frame starts at aligned RSP0-160, so the full 512-byte save area
       remains aligned and entirely on the guarded stack. */
    sub rsp, 512
    fxsave64 [rsp]
    lea rdi, [rsp + 512]
    mov rsi, gs:[{self_pointer}]
    call bnix_ap_elf_timer_tick
    test eax, eax
    jz bnix_mp_stop
    fxrstor64 [rsp]
    add rsp, 512
    cmp eax, 2
    je .Lap_timer_detach
    bnix_syscall_pop_gprs
    swapgs
    iretq
.Lap_timer_detach:
    /* Only Rust's exact owner check can select this AP-owned save area. */
    fxsave64 [rip + BNIX_AP_DETACHED_FX]
    mov eax, 4
    jmp .Lap_sys_terminal

.global bnix_ap_elf_ud_gate
bnix_ap_elf_ud_gate:
    /* #UD has no hardware error word. Reject a supervisor frame before
       inspecting the rest of the frame or selecting alternate GS. */
    cmp qword ptr [rsp + 8], {user_cs}
    jne bnix_mp_stop
    cld
    pushfq
    and qword ptr [rsp], -262145
    popfq
    swapgs
    lfence
    mov rdi, rsp
    mov rsi, gs:[{self_pointer}]
    sub rsp, 8
    call bnix_ap_elf_fault
    test eax, eax
    jz bnix_mp_stop
.Lap_sys_terminal:
    fxrstor64 [rip + .Lsys_clean_fx]
    mov rdx, gs:[{supervisor_root}]
    mov cr3, rdx
    mov rsp, gs:[{supervisor_sp}]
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

.purgem bnix_syscall_push_frame
.purgem bnix_syscall_pop_gprs
