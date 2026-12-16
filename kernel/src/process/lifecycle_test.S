.section .rodata
.global bnix_lifecycle_start, bnix_lifecycle_end
bnix_lifecycle_start:
    mov ebx, {data}
.Llifecycle_work:
    inc qword ptr [rbx + 8]
    mov eax, dword ptr [rbx + 16]
    test eax, eax
    jz .Llifecycle_work
    cmp eax, 2
    je .Llifecycle_fault
    mov rdi, qword ptr [rbx]
    add edi, 10
    xor eax, eax
    syscall
.Llifecycle_fault:
    ud2
bnix_lifecycle_end:
