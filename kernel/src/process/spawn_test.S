.section .rodata

.macro spawn_path path, length, status
    mov eax, {spawn}
    lea rdi, [rip + \path]
    mov esi, \length
    syscall
    cmp rax, \status
    jne .Lspawn_failure
.endm

.macro wait_child id, status
    mov eax, {wait}
    mov edi, \id
    syscall
    cmp rax, \status
    jne .Lspawn_failure
.endm

.global bnix_spawn_user_start, bnix_spawn_user_end
bnix_spawn_user_start:
    mov ebx, {data}
    cmp byte ptr [rbx], 1
    je .Lspawn_parent
.Lspawn_supervisor:
    inc qword ptr [rbx + 8]
    jmp .Lspawn_supervisor
.Lspawn_parent:
    spawn_path .Lspawn_missing, 12, -2
    spawn_path .Lspawn_relative, 9, {bad_argument}
    spawn_path .Lspawn_traversal, 17, {bad_argument}
    spawn_path .Lspawn_shell, 129, {bad_argument}
    mov eax, {spawn}
    mov edi, 0x601000
    mov esi, 10
    syscall
    cmp rax, {bad_address}
    jne .Lspawn_failure
    spawn_path .Lspawn_shell, 10, 3
    /* The third slot belongs to a live child or unreaped zombie. */
    spawn_path .Lspawn_init, 10, -11
    wait_child 3, 2
    wait_child 3, -10
    spawn_path .Lspawn_init, 10, 4
    wait_child 4, 0
    xor edi, edi
    jmp .Lspawn_exit
.Lspawn_failure:
    mov edi, 97
.Lspawn_exit:
    xor eax, eax
    syscall
    ud2
.Lspawn_missing: .ascii "/bin/missing"
.Lspawn_relative: .ascii "bin/shell"
.Lspawn_traversal: .ascii "/bin/../sbin/init"
.Lspawn_shell: .ascii "/bin/shell"
.Lspawn_init: .ascii "/sbin/init"
bnix_spawn_user_end:

.global bnix_spawn_unsupported_start, bnix_spawn_unsupported_end
bnix_spawn_unsupported_start:
    mov eax, {spawn}
    mov edi, {data}
    mov esi, 10
    syscall
    cmp rax, {not_implemented}
    setne dil
    movzx edi, dil
    xor eax, eax
    syscall
    ud2
bnix_spawn_unsupported_end:
