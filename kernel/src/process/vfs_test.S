.section .rodata

.macro file_open
    mov eax, {open}
    lea rdi, [rip + .Lvfs_motd_path]
    mov esi, 9
    xor edx, edx
    syscall
    cmp rax, {fd}
    jne .Lvfs_fail
.endm

.macro file_read address, length, expected
    mov eax, {read}
    mov edi, {fd}
    lea rsi, [rbx + \address]
    mov edx, \length
    syscall
    cmp rax, \expected
    jne .Lvfs_fail
.endm

.macro file_seek offset, whence, expected
    mov eax, {seek}
    mov edi, {fd}
    mov rsi, \offset
    mov edx, \whence
    syscall
    cmp rax, \expected
    jne .Lvfs_fail
.endm

.macro file_close expected
    mov eax, {close}
    mov edi, {fd}
    syscall
    cmp rax, \expected
    jne .Lvfs_fail
.endm

.global bnix_vfs_test_start, bnix_vfs_test_end
bnix_vfs_test_start:
    mov ebx, {data}
    cmp qword ptr [rbx], 1
    je .Lvfs_worker_a
    cmp qword ptr [rbx], 2
    je .Lvfs_worker_b
.Lvfs_init:
    pause
    jmp .Lvfs_init

.Lvfs_worker_a:
    file_open
    mov qword ptr [rbx + 8], 1
1:  cmp qword ptr [rbx + 16], 1
    jne 1b
    mov byte ptr [rbx + 4095], 0x5a
    file_read 4096, 2, {bad_address}
    file_read 4095, 2, {bad_address}
    cmp byte ptr [rbx + 4095], 0x5a
    jne .Lvfs_fail
    file_seek 0, 1, 0
    file_read 64, 5, 5
    cmp dword ptr [rbx + 64], 0x696e2d42
    jne .Lvfs_fail
    cmp byte ptr [rbx + 68], 0x78
    jne .Lvfs_fail
    file_seek 6, 0, 6
    file_read 64, 2, 2
    cmp word ptr [rbx + 64], 0x534f
    jne .Lvfs_fail
    file_close 0
    file_close {bad_handle}
    jmp .Lvfs_success

.Lvfs_worker_b:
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
    jne .Lvfs_fail
    file_seek -1, 2, {final_offset}
    mov byte ptr [rbx + 65], 0x5a
    file_read 64, 2, 1
    cmp word ptr [rbx + 64], 0x5a0a
    jne .Lvfs_fail
    file_read 64, 1, 0
    cmp word ptr [rbx + 64], 0x5a0a
    jne .Lvfs_fail
    file_close 0
    file_close {bad_handle}
.Lvfs_success:
    xor edi, edi
    jmp .Lvfs_exit
.Lvfs_fail:
    mov edi, 1
.Lvfs_exit:
    mov eax, {exit}
    syscall
    ud2

.Lvfs_motd_path:
    .ascii "/etc/motd"
bnix_vfs_test_end:
