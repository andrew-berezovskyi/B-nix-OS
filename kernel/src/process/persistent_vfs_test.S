.section .rodata

.macro open_file expected
    inc r12d
    mov eax, {open}
    lea rdi, [rip + .Lpath]
    mov esi, 14
    xor edx, edx
    syscall
    cmp rax, \expected
    jne .Lfail
.endm

.macro read_file offset, length, expected
    inc r12d
    mov eax, {read}
    mov edi, {fd}
    lea rsi, [rbx + \offset]
    mov edx, \length
    syscall
    cmp rax, \expected
    jne .Lfail
.endm

.macro seek_file offset, kind, expected
    inc r12d
    mov eax, {seek}
    mov edi, {fd}
    mov rsi, \offset
    mov edx, \kind
    syscall
    cmp rax, \expected
    jne .Lfail
.endm

.macro close_file expected
    inc r12d
    mov eax, {close}
    mov edi, {fd}
    syscall
    cmp rax, \expected
    jne .Lfail
.endm

.global bnix_persistent_vfs_start, bnix_persistent_vfs_end
bnix_persistent_vfs_start:
    mov ebx, {data}
    xor r12d, r12d
    cmp qword ptr [rbx], 1
    je .La
    cmp qword ptr [rbx], 2
    je .Lb
    cmp qword ptr [rbx], 3
    je .Ldenied
.Linit:
    pause
    jmp .Linit
.La:
    open_file {fd}
    mov qword ptr [rbx + 8], 1
1:  cmp qword ptr [rbx + 16], 1
    jne 1b
    mov byte ptr [rbx + 4095], 0x5a
    read_file 4096, 2, {bad_address}
    read_file 4095, 2, {bad_address}
    cmp byte ptr [rbx + 4095], 0x5a
    jne .Lfail
    seek_file 0, 1, 0
    mov byte ptr [rbx + 65], 0x5a
    read_file 64, 2, 1
    cmp word ptr [rbx + 64], 0x5aa5
    jne .Lfail
    read_file 64, 1, 0
    cmp word ptr [rbx + 64], 0x5aa5
    jne .Lfail
    close_file 0
    close_file {bad_handle}
    jmp .Lsuccess
.Lb:
1:  cmp qword ptr [rbx + 16], 1
    jne 1b
    read_file 64, 1, {bad_handle}
    open_file {fd}
    seek_file -1, 2, 0
    mov qword ptr [rbx + 8], 1
2:  cmp qword ptr [rbx + 16], 2
    jne 2b
    mov byte ptr [rbx + 65], 0x5a
    read_file 64, 2, 1
    cmp word ptr [rbx + 64], 0x5aa5
    jne .Lfail
    // Leave the descriptor live to exercise scheduler-owned terminal cleanup.
    jmp .Lsuccess
.Ldenied:
    open_file {denied}
.Lsuccess:
    xor edi, edi
    jmp .Lexit
.Lfail:
    mov edi, r12d
.Lexit:
    mov eax, {exit}
    syscall
    ud2
.Lpath:
    .ascii "/dir-00/dir-00"
bnix_persistent_vfs_end:
