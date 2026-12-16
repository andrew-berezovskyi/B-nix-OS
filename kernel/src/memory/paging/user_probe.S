/* Relocation-free instructions copied into the disposable user's RX page. */
.section .rodata
.global bnix_user_blob_start
.global bnix_user_roundtrip
.global bnix_user_read_kernel
.global bnix_user_write_kernel
.global bnix_user_execute_stack
.global bnix_user_cli
.global bnix_user_blob_end
bnix_user_blob_start:
bnix_user_roundtrip:
    push 0x61
    mov rdi, [rsp]
    int 0x80
    cmp rax, 0x5a
    jne .Lunexpected
    add rsp, 8
    mov edi, 0x62
    int 0x80
.Lunexpected:
    ud2
bnix_user_read_kernel:
    mov rax, [rdi]
    ud2
bnix_user_write_kernel:
    mov byte ptr [rdi], 0
    ud2
bnix_user_execute_stack:
    jmp rdi
bnix_user_cli:
    cli
    ud2
bnix_user_blob_end:
