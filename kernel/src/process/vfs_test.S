.section .rodata

.macro file_open
    mov eax, {open}
    lea rdi, [rip + .Lmotd_path]
    mov esi, 9
    xor edx, edx
    syscall
    cmp rax, {fd}
    jne .Lfail
.endm

.macro file_read address, length, expected
    mov eax, {read}
    mov edi, {fd}
    lea rsi, [rbx + \address]
    mov edx, \length
    syscall
    cmp rax, \expected
    jne .Lfail
.endm

.macro file_seek offset, whence, expected
    mov eax, {seek}
    mov edi, {fd}
    mov rsi, \offset
    mov edx, \whence
    syscall
    cmp rax, \expected
    jne .Lfail
.endm

.macro file_close expected
    mov eax, {close}
    mov edi, {fd}
    syscall
    cmp rax, \expected
    jne .Lfail
.endm

.global bnix_vfs_test_start, bnix_vfs_test_end
bnix_vfs_test_start:
    mov ebx, {data}
    cmp qword ptr [rbx], 1
    je .Lworker_a
    cmp qword ptr [rbx], 2
    je .Lworker_b
.Linit:
    pause
    jmp .Linit

.Lworker_a:
    file_open
    mov qword ptr [rbx + 8], 1
1:  cmp qword ptr [rbx + 16], 1
    jne 1b
    mov byte ptr [rbx + 4095], 0x5a
    file_read 4096, 2, {bad_address}
    file_read 4095, 2, {bad_address}
    cmp byte ptr [rbx + 4095], 0x5a
    jne .Lfail
    file_seek 0, 1, 0
    file_read 64, 5, 5
    cmp dword ptr [rbx + 64], 0x696e2d42
    jne .Lfail
    cmp byte ptr [rbx + 68], 0x78
    jne .Lfail
    file_seek 6, 0, 6
    file_read 64, 2, 2
    cmp word ptr [rbx + 64], 0x534f
    jne .Lfail
    file_close 0
    file_close {bad_handle}
    jmp .Lsuccess

.Lworker_b:
1:  cmp qword ptr [rbx + 16], 1
    jne 1b
    file_read 64, 1, {bad_handle}
    file_open
    file_seek 8, 0, 8
    mov qword ptr [rbx + 8], 1
2:  cmp qword ptr [rbx + 16], 2
    jne 2b
    file_read 64, 8, 8
    movabs rdx, 0x6576696863726120
    cmp qword ptr [rbx + 64], rdx
    jne .Lfail
    file_seek -1, 2, {final_offset}
    mov byte ptr [rbx + 65], 0x5a
    file_read 64, 2, 1
    cmp word ptr [rbx + 64], 0x5a0a
    jne .Lfail
    file_read 64, 1, 0
    cmp word ptr [rbx + 64], 0x5a0a
    jne .Lfail
    file_close 0
    file_close {bad_handle}
.Lsuccess:
    xor edi, edi
    jmp .Lexit
.Lfail:
    mov edi, 1
.Lexit:
    mov eax, {exit}
    syscall
    ud2

.Lmotd_path:
    .ascii "/etc/motd"
bnix_vfs_test_end:
