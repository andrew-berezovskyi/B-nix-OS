.section .rodata
.global bnix_sleep_start, bnix_sleep_end
bnix_sleep_start:
    mov ebx, {data}
    mov r12, qword ptr [rbx]
    .irp delay,0,33,-1
        mov eax, {sleep}
        mov rdi, \delay
        syscall
        cmp rax, -22
        jne .Lsleep_failure
    .endr

    mov rax, rbx
    wrfsbase rax
    add rax, 24
    wrgsbase rax
    movq xmm15, r12
    fild qword ptr [rbx]
    mov r10, 0x40302010
    mov r8, 0x60706050
    mov r9, 0x44332211
    mov rbp, 0x11223344
    mov edi, {first}
    cmp r12, 1
    je .Lsleep_call
.Lsleep_progress:
    inc qword ptr [rbx + 8]
    cmp qword ptr [rbx + 16], 0
    je .Lsleep_progress
    mov edi, {second}
.Lsleep_call:
    mov eax, {sleep}
    syscall
    test rax, rax
    jne .Lsleep_failure
    cmp r10, 0x40302010
    jne .Lsleep_failure
    cmp r8, 0x60706050
    jne .Lsleep_failure
    cmp r9, 0x44332211
    jne .Lsleep_failure
    cmp rbp, 0x11223344
    jne .Lsleep_failure
    cmp r12, qword ptr fs:[0]
    jne .Lsleep_failure
    cmp r12, qword ptr gs:[0]
    jne .Lsleep_failure
    movq rax, xmm15
    cmp rax, r12
    jne .Lsleep_failure
    fistp qword ptr [rbx + 32]
    cmp r12, qword ptr [rbx + 32]
    jne .Lsleep_failure
    mov rdi, r12
    xor eax, eax
    syscall
.Lsleep_failure:
    mov edi, 97
    xor eax, eax
    syscall
    ud2
bnix_sleep_end:

.global bnix_sleep_bad_start, bnix_sleep_bad_end
bnix_sleep_bad_start:
    mov eax, {sleep}
    mov edi, 1
    mov rsp, 0x1000000000000000
    syscall
    ud2
bnix_sleep_bad_end:
