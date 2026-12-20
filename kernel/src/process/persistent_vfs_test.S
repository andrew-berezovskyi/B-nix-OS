.section .rodata

.macro pvfs_open expected
    inc r12d
    mov eax, {open}
    lea rdi, [rip + .Lpvfs_path]
    mov esi, 14
    xor edx, edx
    syscall
    cmp rax, \expected
    jne .Lpvfs_fail
.endm

.macro pvfs_read offset, length, expected
    inc r12d
    mov eax, {read}
    mov edi, {fd}
    lea rsi, [rbx + \offset]
    mov edx, \length
    syscall
    cmp rax, \expected
    jne .Lpvfs_fail
.endm

.macro pvfs_seek offset, kind, expected
    inc r12d
    mov eax, {seek}
    mov edi, {fd}
    mov rsi, \offset
    mov edx, \kind
    syscall
    cmp rax, \expected
    jne .Lpvfs_fail
.endm

.macro pvfs_close expected
    inc r12d
    mov eax, {close}
    mov edi, {fd}
    syscall
    cmp rax, \expected
    jne .Lpvfs_fail
.endm

.global bnix_persistent_vfs_start, bnix_persistent_vfs_end
bnix_persistent_vfs_start:
    mov ebx, {data}
    xor r12d, r12d
    cmp qword ptr [rbx], 1
    je .Lpvfs_a
    cmp qword ptr [rbx], 2
    je .Lpvfs_b
    cmp qword ptr [rbx], 3
    je .Lpvfs_denied
.Lpvfs_init:
    pause
    jmp .Lpvfs_init
.Lpvfs_a:
    pvfs_open {fd}
    mov qword ptr [rbx + 8], 1
1:  cmp qword ptr [rbx + 16], 1
    jne 1b
    mov byte ptr [rbx + 4095], 0x5a
    pvfs_read 4096, 2, {bad_address}
    pvfs_read 4095, 2, {bad_address}
    cmp byte ptr [rbx + 4095], 0x5a
    jne .Lpvfs_fail
    pvfs_seek 0, 1, 0
    mov byte ptr [rbx + 65], 0x5a
    pvfs_read 64, 2, 1
    cmp word ptr [rbx + 64], 0x5aa5
    jne .Lpvfs_fail
    pvfs_read 64, 1, 0
    cmp word ptr [rbx + 64], 0x5aa5
    jne .Lpvfs_fail
    pvfs_close 0
    pvfs_close {bad_handle}
    jmp .Lpvfs_success
.Lpvfs_b:
1:  cmp qword ptr [rbx + 16], 1
    jne 1b
    pvfs_read 64, 1, {bad_handle}
    pvfs_open {fd}
    pvfs_seek -1, 2, 0
    mov qword ptr [rbx + 8], 1
2:  cmp qword ptr [rbx + 16], 2
    jne 2b
    mov byte ptr [rbx + 65], 0x5a
    pvfs_read 64, 2, 1
    cmp word ptr [rbx + 64], 0x5aa5
    jne .Lpvfs_fail
    // Leave the descriptor live to exercise scheduler-owned terminal cleanup.
    jmp .Lpvfs_success
.Lpvfs_denied:
    pvfs_open {denied}
.Lpvfs_success:
    xor edi, edi
    jmp .Lpvfs_exit
.Lpvfs_fail:
    mov edi, r12d
.Lpvfs_exit:
    mov eax, {exit}
    syscall
    ud2
.Lpvfs_path:
    .ascii "/dir-00/dir-00"
bnix_persistent_vfs_end:
