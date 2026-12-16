.section .rodata

.macro try_spawn descriptors, count, result
    mov eax, {spawn}
    lea rdi, [rip + .Largs_shell]
    mov esi, 10
    mov rdx, \descriptors
    mov r10d, \count
    syscall
    cmp rax, \result
    jne .Largs_failure
.endm

.global bnix_spawn_args_start, bnix_spawn_args_end
bnix_spawn_args_start:
    mov ebx, {data}
    cmp byte ptr [rbx], 1
    je .Largs_parent
.Largs_supervisor:
    inc qword ptr [rbx + 8]
    jmp .Largs_supervisor
.Largs_parent:
    lea r12, [rbx + 64]
    lea r13, [rip + .Largs_flag]
    mov [r12], r13
    mov qword ptr [r12 + 8], 2
    lea r13, [rip + .Largs_command]
    mov [r12 + 16], r13
    lea rax, [rip + .Largs_command_end]
    sub rax, r13
    mov [r12 + 24], rax

    try_spawn 0x601000, 2, {bad_address}
    try_spawn 0x600ff8, 1, {bad_address}
    try_spawn r12, 5, {bad_argument}
    mov qword ptr [r12 + 16], 0x601000
    try_spawn r12, 2, {bad_address}
    mov [r12 + 16], r13
    mov qword ptr [r12 + 24], 129
    try_spawn r12, 2, {bad_argument}

    lea rdi, [rbx + 256]
    mov ecx, 120
    mov al, 0x51
    rep stosb
    lea rax, [rbx + 256]
    mov [r12], rax
    mov [r12 + 16], rax
    mov qword ptr [r12 + 8], 120
    mov qword ptr [r12 + 24], 120
    try_spawn r12, 2, {bad_argument}

    lea rax, [rip + .Largs_nul]
    mov [r12], rax
    mov qword ptr [r12 + 8], 3
    try_spawn r12, 1, {bad_argument}
    mov byte ptr [rbx + 16], 1
.Largs_released:
    cmp byte ptr [rbx + 24], 0
    je .Largs_released

    lea rax, [rip + .Largs_flag]
    mov [r12], rax
    mov qword ptr [r12 + 8], 2
    mov [r12 + 16], r13
    lea rax, [rip + .Largs_command_end]
    sub rax, r13
    mov [r12 + 24], rax
    try_spawn r12, 2, 3
    mov eax, {wait}
    mov edi, 3
    syscall
    test rax, rax
    jne .Largs_failure
    xor edi, edi
    jmp .Largs_exit
.Largs_failure:
    mov edi, 97
.Largs_exit:
    xor eax, eax
    syscall
    ud2
.Largs_shell: .ascii "/bin/shell"
.Largs_flag: .ascii "-c"
.Largs_command: .ascii "echo bnix: archive spawn argv verified"
.Largs_command_end:
.Largs_nul: .byte 0x78, 0, 0x79
bnix_spawn_args_end:
