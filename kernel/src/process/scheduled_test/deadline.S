.section .rodata
.global bnix_deadline_start, bnix_deadline_end
bnix_deadline_start:
    mov ebx, {data}
    mov ecx, {progress}
    mov edx, {release}
.Ldeadline_work:
    inc qword ptr [rcx]
    cmp qword ptr [rdx], 0
    je .Ldeadline_work
    mov rdi, qword ptr [rbx]
    xor eax, eax
    syscall
    ud2
bnix_deadline_end:
