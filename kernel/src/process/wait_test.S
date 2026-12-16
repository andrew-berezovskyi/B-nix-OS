.section .rodata
.global bnix_wait_start, bnix_wait_end
bnix_wait_start:
    mov ebx, {data}
    mov eax, dword ptr [rbx]
    cmp eax, 1
    je .Lwait_parent
    cmp eax, 2
    je .Lwait_first
    cmp eax, 3
    je .Lwait_second
.Lwait_init:
    inc qword ptr [rbx + 32]
    jmp .Lwait_init
.Lwait_first:
    /* A sibling identity exists but belongs to our parent, not to us. */
    mov rdi, [rbx + 16]
    mov eax, {wait}
    syscall
    cmp rax, {nochild}
    jne .Lwait_failure
.Lwait_first_work:
    cmp qword ptr [rbx + 24], 0
    je .Lwait_first_work
    mov edi, 23
    jmp .Lwait_exit
.Lwait_second:
    cmp qword ptr [rbx + 24], 0
    je .Lwait_second
    ud2
.Lwait_parent:
    xor edi, edi
    mov eax, {wait}
    syscall
    cmp rax, {invalid}
    jne .Lwait_failure
    mov r12d, 0x40302010
    movq xmm15, r12
    mov rdi, [rbx + 8]
    mov eax, {wait}
    syscall
    cmp rax, 23
    jne .Lwait_failure
    mov rdi, [rbx + 8]
    mov eax, {wait}
    syscall
    cmp rax, {nochild}
    jne .Lwait_failure
    mov rdi, [rbx + 16]
    mov eax, {wait}
    syscall
    mov rdx, {fault}
    cmp rax, rdx
    jne .Lwait_failure
    movq rax, xmm15
    cmp rax, r12
    jne .Lwait_failure
    cmp r12d, 0x40302010
    jne .Lwait_failure
    xor edi, edi
    jmp .Lwait_exit
.Lwait_failure:
    mov edi, 97
.Lwait_exit:
    xor eax, eax
    syscall
    ud2
bnix_wait_end:

.global bnix_wait_unsupported_start, bnix_wait_unsupported_end
bnix_wait_unsupported_start:
    mov edi, 1
    mov eax, {wait}
    syscall
    cmp rax, {unsupported}
    setne dil
    movzx edi, dil
    xor eax, eax
    syscall
    ud2
bnix_wait_unsupported_end:
