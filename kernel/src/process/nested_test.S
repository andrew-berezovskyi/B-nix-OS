.section .rodata
.global bnix_nested_user_start, bnix_nested_user_end
bnix_nested_user_start:
    mov ebp, 0x10203040
    mov r12d, 0x11223344
    mov r14d, 0x50607020
    mov r9d, 0x44332211
    movq xmm15, r12
    /* AC is user-controlled and must be masked by native entry. */
    pushfq
    or qword ptr [rsp], 0x40000
    popfq
    mov eax, {probe}
    syscall
    cmp rax, {reply}
    jne .Lnested_failure
    cmp ebp, 0x10203040
    jne .Lnested_failure
    cmp r12d, 0x11223344
    jne .Lnested_failure
    cmp r14d, 0x50607020
    jne .Lnested_failure
    cmp r9d, 0x44332211
    jne .Lnested_failure
    movq rax, xmm15
    cmp rax, r12
    jne .Lnested_failure
    pushfq
    pop rax
    test eax, 0x40200
    jne .Lnested_failure
    xor edi, edi
    jmp .Lnested_exit
.Lnested_failure:
    mov edi, 97
.Lnested_exit:
    xor eax, eax
    syscall
    ud2
bnix_nested_user_end:
