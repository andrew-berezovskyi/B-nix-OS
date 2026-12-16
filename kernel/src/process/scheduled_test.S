.section .rodata
.global bnix_scheduled_start, bnix_scheduled_end
bnix_scheduled_start:
    mov ebx, {data}
    mov r12, qword ptr [rbx]
    mov rax, rbx
    wrfsbase rax
    add rax, 8
    wrgsbase rax
    movq xmm15, r12
    fild qword ptr [rbx]
    /* A returning syscall must keep the scheduled task preemptible. */
    mov eax, 0xffff
    syscall
    cmp rax, -38
    jne .Lscheduled_failure

    /* Ring 3 may legitimately set AC. Use only naturally aligned operands. */
    pushfq
    or qword ptr [rsp], 0x40000
    popfq
    mov ecx, 20000000
    cmp r12, 16
    jne .Lscheduled_normal
    mov ecx, 5000000
.Lscheduled_normal:
    mov r10, r12
.Lscheduled_work:
    mov r11, qword ptr fs:[0]
    cmp r11, r12
    jne .Lscheduled_failure
    cmp r12, qword ptr gs:[0]
    jne .Lscheduled_failure
    cmp r10, r12
    jne .Lscheduled_failure
    movq rax, xmm15
    cmp rax, r12
    jne .Lscheduled_failure
    dec ecx
    jnz .Lscheduled_work
    pushfq
    pop rax
    test eax, 0x40000
    jz .Lscheduled_failure
    fistp qword ptr [rbx + 16]
    cmp r12, qword ptr [rbx + 16]
    jne .Lscheduled_failure
    cmp r12, 16
    je .Lscheduled_fault
    mov rdi, r12
    xor eax, eax
    syscall
.Lscheduled_fault:
    ud2
.Lscheduled_failure:
    mov edi, 97
    xor eax, eax
    syscall
    ud2
bnix_scheduled_end:
