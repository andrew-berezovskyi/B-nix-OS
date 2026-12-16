.section .rodata

.macro expect_read handle, addr, length, status
    mov eax, {read}
    mov edi, \handle
    mov rsi, \addr
    mov edx, \length
    syscall
    cmp rax, \status
    jne .Lread_failure
.endm

.global bnix_read_user_start, bnix_read_user_end
bnix_read_user_start:
    mov ebx, {data}
    cmp qword ptr [rbx], 1
    jne .Lread_sibling
    mov r12d, 0x40302010
    expect_read 1, {first}, 1, 1
    cmp r12d, 0x40302010
    jne .Lread_failure
    cmp byte ptr [rbx + 32], 0x41
    jne .Lread_failure
    expect_read 2, {first}, 1, {bad_handle}
    expect_read 1, {first}, {limit_plus_one}, {bad_argument}
    expect_read 1, {gap}, 1, {bad_address}
    expect_read 1, {code}, 1, {bad_address}
    expect_read 1, {cross_bad}, 2, {bad_address}
    expect_read 1, 0xffff800000000000, 1, {bad_address}
    expect_read 1, {first}, 0, 0
    expect_read 1, {cross_good}, 2, 1
    cmp r12d, 0x40302010
    jne .Lread_failure
    mov ecx, {cross_good}
    cmp byte ptr [rcx], 0x5a
    jne .Lread_failure
    cmp byte ptr [rcx + 1], 0xd5
    jne .Lread_failure
    xor edi, edi
    jmp .Lread_exit
.Lread_sibling:
    inc qword ptr [rbx + 8]
    cmp qword ptr [rbx + 16], 0
    je .Lread_sibling
    mov edi, 2
    jmp .Lread_exit
.Lread_failure:
    mov edi, 97
.Lread_exit:
    xor eax, eax
    syscall
    ud2
bnix_read_user_end:

.global bnix_read_unsupported_start, bnix_read_unsupported_end
bnix_read_unsupported_start:
    mov eax, {read}
    mov edi, 1
    mov esi, {first}
    mov edx, 1
    syscall
    cmp rax, {not_implemented}
    setne dil
    movzx edi, dil
    xor eax, eax
    syscall
    ud2
bnix_read_unsupported_end:
