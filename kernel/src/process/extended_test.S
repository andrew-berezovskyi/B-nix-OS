.section .rodata
.global bnix_extended_start, bnix_extended_end
bnix_extended_start:
    sub rsp, 512
    fxsave64 [rsp]
    cmp word ptr [rsp], 0x037f
    jne .Lfailed
    cmp word ptr [rsp + 2], 0
    jne .Lfailed
    cmp byte ptr [rsp + 4], 0
    jne .Lfailed
    cmp word ptr [rsp + 6], 0
    jne .Lfailed
    cmp qword ptr [rsp + 8], 0
    jne .Lfailed
    cmp qword ptr [rsp + 16], 0
    jne .Lfailed
    cmp dword ptr [rsp + 24], 0x1f80
    jne .Lfailed
    /* Check the x87 payload and XMM slots, including physically empty slots. */
    lea rdx, [rsp + 32]
    mov ecx, 48
.Lclean:
    cmp qword ptr [rdx], 0
    jne .Lfailed
    add rdx, 8
    loop .Lclean
    mov ax, fs
    mov dx, gs
    or ax, dx
    jnz .Lfailed
    mov ebx, {data}
    movzx r13d, byte ptr [rbx + 3]
    test r13d, r13d
    jz .Lclean_segments
    rdfsbase rax
    rdgsbase rdx
    or rax, rdx
    jnz .Lfailed
.Lclean_segments:
    movzx r12d, byte ptr [rbx]
    cmp r12d, 2
    je .Lexit

    mov ax, 0x1b
    mov fs, ax
    mov gs, ax
    test r13d, r13d
    jz .Lset_fp
    lea rax, [rbx + 1]
    wrfsbase rax
    lea rax, [rbx + 2]
    wrgsbase rax
.Lset_fp:
    fld1
    mov r15, 0xfedcba9876543210
    movq xmm0, r15
    movq xmm15, r15
    mov dword ptr [rsp], 0x3f80
    ldmxcsr [rsp]

    mov eax, 0xffff
    syscall
    cmp rax, -38
    jne .Lfailed
    movq rax, xmm0
    cmp rax, r15
    jne .Lfailed
    movq rax, xmm15
    cmp rax, r15
    jne .Lfailed
    stmxcsr [rsp]
    cmp dword ptr [rsp], 0x3f80
    jne .Lfailed
    fst dword ptr [rsp]
    cmp dword ptr [rsp], 0x3f800000
    jne .Lfailed
    mov ax, fs
    cmp ax, 0x1b
    jne .Lfailed
    mov ax, gs
    cmp ax, 0x1b
    jne .Lfailed
    test r13d, r13d
    jz .Lfinish
    cmp byte ptr fs:[0], 0x56
    jne .Lfailed
    cmp byte ptr gs:[0], 0x78
    jne .Lfailed
    /* A canonical supervisor address in the user GS base must never be
       used as kernel scratch before selecting the protected alternate GS. */
    mov r14, 0xffff800000000000
    wrgsbase r14
    mov eax, 0xffff
    syscall
    cmp rax, -38
    jne .Lfailed
    rdgsbase rdx
    cmp rdx, r14
    jne .Lfailed
    lea rax, [rbx + 2]
    wrgsbase rax
.Lfinish:
    cmp r12d, 1
    je .Lfault
.Lexit:
    xor eax, eax
    mov rdi, r12
    syscall
.Lfault:
    ud2
.Lfailed:
    xor eax, eax
    mov edi, 97
    syscall
    ud2
bnix_extended_end:
