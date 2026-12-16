.section .rodata

.macro ipc call, address, length, result
    mov eax, \call
    mov rdi, [rbx + 8]
    mov rsi, \address
    mov edx, \length
    syscall
    cmp rax, \result
    jne .Lipc_failure
.endm

.global bnix_ipc_start, bnix_ipc_end
bnix_ipc_start:
    mov ebx, {data}
    mov eax, dword ptr [rbx]
    cmp eax, 1
    je .Lipc_sender
    cmp eax, 2
    je .Lipc_receiver

    lea r13, [rbx + 64]
    ipc {send}, r13, 1, {denied}
.Lipc_supervisor:
    inc qword ptr [rbx + 40]
    jmp .Lipc_supervisor

.Lipc_sender:
    cmp qword ptr [rbx + 16], 0
    je .Lipc_sender
    lea r13, [rbx + 64]
    mov rax, 0x6863726962
    mov [r13], rax
    ipc {send}, r13, 5, 5
.Lipc_sender_two:
    cmp qword ptr [rbx + 24], 0
    je .Lipc_sender_two
    mov rax, 0x7265766c6973
    mov [r13], rax
    ipc {send}, r13, 6, 6
    /* Modify the original userspace buffer after send completion. */
    mov qword ptr [r13], 0
    ipc {send}, 0x601000, 6, {bad_address}
    ipc {send}, r13, 0, {bad_argument}
    ipc {send}, r13, 6, {full}
.Lipc_sender_exit:
    cmp qword ptr [rbx + 32], 0
    je .Lipc_sender_exit
    jmp .Lipc_success

.Lipc_receiver:
    lea r13, [rbx + 64]
    ipc {receive}, r13, 5, 5
    mov rax, 0x6863726962
    cmp [r13], rax
    jne .Lipc_failure
.Lipc_reader_two:
    cmp qword ptr [rbx + 24], 0
    je .Lipc_reader_two
    mov qword ptr [r13], 0
    ipc {receive}, 0x400000, 6, {bad_address}
    ipc {receive}, r13, 33, {bad_argument}
    ipc {receive}, r13, 5, {short}
    cmp qword ptr [r13], 0
    jne .Lipc_failure
    ipc {receive}, r13, 6, 6
    mov rax, 0x7265766c6973
    cmp [r13], rax
    jne .Lipc_failure
    ipc {receive}, r13, 6, {broken}
    /* EPIPE returned in RAX. Recompare the still untouched payload. */
    mov rax, 0x7265766c6973
    cmp [r13], rax
    jne .Lipc_failure

.Lipc_success:
    xor edi, edi
    jmp .Lipc_exit
.Lipc_failure:
    mov edi, 97
.Lipc_exit:
    xor eax, eax
    syscall
    ud2
bnix_ipc_end:

.global bnix_ipc_unsupported_start, bnix_ipc_unsupported_end
bnix_ipc_unsupported_start:
    .irp call,{send},{receive}
        mov eax, \call
        mov edi, 1
        mov esi, {data}
        mov edx, 1
        syscall
        cmp rax, {unsupported}
        jne .Lipc_unsupported_failure
    .endr
    xor edi, edi
    jmp .Lipc_unsupported_exit
.Lipc_unsupported_failure:
    mov edi, 97
.Lipc_unsupported_exit:
    xor eax, eax
    syscall
    ud2
bnix_ipc_unsupported_end:
